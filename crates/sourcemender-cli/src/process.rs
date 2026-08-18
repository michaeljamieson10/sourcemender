//! Bounded subprocess transport for the Bright Data CLI.

use std::fmt;
use std::io::Read;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(25);
const TERMINATION_GRACE: Duration = Duration::from_secs(5);

#[cfg(unix)]
static ACTIVE_PROCESS_GROUP: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static TERMINATION_REQUESTED: AtomicBool = AtomicBool::new(false);
static SIGNAL_HANDLER: OnceLock<Result<(), String>> = OnceLock::new();
static PROCESS_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug)]
pub enum WorkerProcessError {
    Capture(std::io::Error),
    OutputTooLarge(usize),
    Spawn(std::io::Error),
    Wait(std::io::Error),
    SignalHandler(String),
    TimedOut(Duration),
}

impl fmt::Display for WorkerProcessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Capture(error) => write!(formatter, "could not capture process output: {error}"),
            Self::OutputTooLarge(limit) => {
                write!(
                    formatter,
                    "process output exceeded the bounded {limit} byte envelope"
                )
            }
            Self::Spawn(error) => write!(formatter, "could not start process: {error}"),
            Self::Wait(error) => write!(formatter, "could not wait for process: {error}"),
            Self::SignalHandler(error) => {
                write!(formatter, "could not install signal forwarding: {error}")
            }
            Self::TimedOut(timeout) => write!(
                formatter,
                "process exceeded its finite {} second deadline",
                timeout.as_secs()
            ),
        }
    }
}

impl std::error::Error for WorkerProcessError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Capture(error) | Self::Spawn(error) | Self::Wait(error) => Some(error),
            Self::OutputTooLarge(_) | Self::SignalHandler(_) | Self::TimedOut(_) => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct CapturedOutput {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub(crate) fn run_bounded_capture(
    command: &mut Command,
    timeout: Duration,
    output_limit: usize,
) -> Result<CapturedOutput, WorkerProcessError> {
    // Only one bounded worker owns the process-wide signal handler at a time.
    let _lock = PROCESS_LOCK
        .lock()
        .map_err(|_| WorkerProcessError::Wait(std::io::Error::other("process lock poisoned")))?;

    prepare_signal_forwarding()?;
    configure_child(command);
    let mut child = command.spawn().map_err(WorkerProcessError::Spawn)?;
    let _active = ActiveProcessGroup::new(&child);
    let capture = StreamCapture::start(&mut child, output_limit);

    let result = supervise_child(&mut child, timeout, &capture);
    let streams = capture.finish()?;
    let status = result?;

    Ok(CapturedOutput {
        status,
        stdout: streams.stdout,
        stderr: streams.stderr,
    })
}

/// Configure the invariants that must hold before untrusted worker code starts.
fn configure_child(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
}

/// Wait for exactly one terminal condition: exit, overflow, timeout, or signal.
fn supervise_child(
    child: &mut std::process::Child,
    timeout: Duration,
    capture: &StreamCapture,
) -> Result<ExitStatus, WorkerProcessError> {
    let started = Instant::now();
    loop {
        let polled = match child.try_wait() {
            Ok(status) => status,
            Err(error) => {
                // A broken wait handle does not transfer ownership of the
                // process tree. Stop it before returning so the pipe readers
                // cannot block forever on a worker nobody supervises.
                // There is no reliable status poll with which to observe a
                // grace period, so terminate immediately on this path.
                terminate_tree(child, Duration::ZERO);
                let _ = child.wait();
                return Err(WorkerProcessError::Wait(error));
            }
        };
        match polled {
            Some(status) => return Ok(status),
            None if capture.failed() => {
                terminate_tree(child, TERMINATION_GRACE);
                let _ = child.wait();
                return Err(WorkerProcessError::Capture(std::io::Error::other(
                    "output capture stopped before the process exited",
                )));
            }
            None if capture.exceeded_limit() => {
                terminate_tree(child, TERMINATION_GRACE);
                let _ = child.wait();
                return Err(WorkerProcessError::OutputTooLarge(capture.output_limit()));
            }
            None if started.elapsed() >= timeout => {
                terminate_tree(child, TERMINATION_GRACE);
                let _ = child.wait();
                return Err(WorkerProcessError::TimedOut(timeout));
            }
            None if TERMINATION_REQUESTED.load(Ordering::Acquire) => {
                terminate_tree(child, TERMINATION_GRACE);
                return child.wait().map_err(WorkerProcessError::Wait);
            }
            None => thread::sleep(POLL_INTERVAL),
        }
    }
}

/// Owns both pipe readers and their shared output budget.
struct StreamCapture {
    stdout: Arc<Mutex<Vec<u8>>>,
    stderr: Arc<Mutex<Vec<u8>>>,
    capture_failed: Arc<AtomicBool>,
    budget: Arc<CaptureBudget>,
    readers: Vec<thread::JoinHandle<std::io::Result<()>>>,
}

/// Completed output channels kept named so they cannot be swapped by position.
struct CapturedStreams {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// One atomic byte allowance shared by the stdout and stderr readers.
struct CaptureBudget {
    bytes_seen: AtomicUsize,
    exceeded: AtomicBool,
    limit: usize,
}

impl CaptureBudget {
    fn new(limit: usize) -> Self {
        Self {
            bytes_seen: AtomicUsize::new(0),
            exceeded: AtomicBool::new(false),
            limit,
        }
    }

    /// Reserve one observed chunk; `false` means the shared ceiling was crossed.
    fn admit(&self, bytes: usize) -> bool {
        let previous = self.bytes_seen.fetch_add(bytes, Ordering::AcqRel);
        if previous.saturating_add(bytes) <= self.limit {
            return true;
        }
        self.exceeded.store(true, Ordering::Release);
        false
    }

    fn was_exceeded(&self) -> bool {
        self.exceeded.load(Ordering::Acquire)
    }
}

impl StreamCapture {
    fn start(child: &mut std::process::Child, output_limit: usize) -> Self {
        let capture_failed = Arc::new(AtomicBool::new(false));
        let budget = Arc::new(CaptureBudget::new(output_limit));
        let stdout = Arc::new(Mutex::new(Vec::new()));
        let stderr = Arc::new(Mutex::new(Vec::new()));
        let mut readers = Vec::with_capacity(2);

        if let Some(reader) = child.stdout.take() {
            readers.push(spawn_collector(
                reader,
                Arc::clone(&stdout),
                Arc::clone(&capture_failed),
                Arc::clone(&budget),
            ));
        }
        if let Some(reader) = child.stderr.take() {
            readers.push(spawn_collector(
                reader,
                Arc::clone(&stderr),
                Arc::clone(&capture_failed),
                Arc::clone(&budget),
            ));
        }

        Self {
            stdout,
            stderr,
            capture_failed,
            budget,
            readers,
        }
    }

    fn exceeded_limit(&self) -> bool {
        self.budget.was_exceeded()
    }

    fn output_limit(&self) -> usize {
        self.budget.limit
    }

    fn failed(&self) -> bool {
        self.capture_failed.load(Ordering::Acquire)
    }

    fn finish(self) -> Result<CapturedStreams, WorkerProcessError> {
        let Self {
            stdout,
            stderr,
            capture_failed: _,
            budget,
            readers,
        } = self;

        let mut capture_error = None;
        for reader in readers {
            let result = reader
                .join()
                .unwrap_or_else(|_| Err(std::io::Error::other("output collector thread panicked")));
            if let Err(error) = result {
                capture_error.get_or_insert(error);
            }
        }
        if let Some(error) = capture_error {
            return Err(WorkerProcessError::Capture(error));
        }
        if budget.was_exceeded() {
            return Err(WorkerProcessError::OutputTooLarge(budget.limit));
        }

        Ok(CapturedStreams {
            stdout: take_output(stdout, "stdout")?,
            stderr: take_output(stderr, "stderr")?,
        })
    }
}

fn take_output(output: Arc<Mutex<Vec<u8>>>, name: &str) -> Result<Vec<u8>, WorkerProcessError> {
    Arc::try_unwrap(output)
        .map_err(|_| {
            WorkerProcessError::Wait(std::io::Error::other(format!("{name} collector leaked")))
        })?
        .into_inner()
        .map_err(|_| {
            WorkerProcessError::Wait(std::io::Error::other(format!("{name} collector poisoned")))
        })
}

fn prepare_signal_forwarding() -> Result<(), WorkerProcessError> {
    TERMINATION_REQUESTED.store(false, Ordering::Release);
    SIGNAL_HANDLER
        .get_or_init(|| ctrlc::set_handler(request_termination).map_err(|error| error.to_string()))
        .as_ref()
        .map(|_| ())
        .map_err(|error| WorkerProcessError::SignalHandler(error.clone()))
}

fn request_termination() {
    TERMINATION_REQUESTED.store(true, Ordering::Release);
    #[cfg(unix)]
    {
        let group = ACTIVE_PROCESS_GROUP.load(Ordering::Acquire);
        if group > 1 {
            let _ = nix::sys::signal::kill(
                nix::unistd::Pid::from_raw(-group),
                nix::sys::signal::Signal::SIGTERM,
            );
            return;
        }
    }
    std::process::exit(130);
}

struct ActiveProcessGroup;

impl ActiveProcessGroup {
    fn new(child: &std::process::Child) -> Self {
        #[cfg(unix)]
        if let Ok(group) = i32::try_from(child.id()) {
            ACTIVE_PROCESS_GROUP.store(group, Ordering::Release);
        }
        Self
    }
}

impl Drop for ActiveProcessGroup {
    fn drop(&mut self) {
        #[cfg(unix)]
        ACTIVE_PROCESS_GROUP.store(0, Ordering::Release);
        TERMINATION_REQUESTED.store(false, Ordering::Release);
    }
}

fn spawn_collector(
    mut reader: impl Read + Send + 'static,
    output: Arc<Mutex<Vec<u8>>>,
    capture_failed: Arc<AtomicBool>,
    budget: Arc<CaptureBudget>,
) -> thread::JoinHandle<std::io::Result<()>> {
    thread::spawn(move || {
        let mut buffer = [0_u8; 16 * 1024];
        loop {
            let read = match reader.read(&mut buffer) {
                Ok(read) => read,
                Err(error) => {
                    capture_failed.store(true, Ordering::Release);
                    return Err(error);
                }
            };
            if read == 0 {
                return Ok(());
            }
            if !budget.admit(read) {
                return Ok(());
            }
            let mut output = match output.lock() {
                Ok(output) => output,
                Err(_) => {
                    capture_failed.store(true, Ordering::Release);
                    return Err(std::io::Error::other("output collector lock poisoned"));
                }
            };
            output.extend_from_slice(&buffer[..read]);
        }
    })
}

#[cfg(unix)]
fn terminate_tree(child: &mut std::process::Child, grace: Duration) {
    if let Ok(group) = i32::try_from(child.id()) {
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(-group),
            nix::sys::signal::Signal::SIGTERM,
        );
        if wait_for_exit(child, grace) {
            return;
        }
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(-group),
            nix::sys::signal::Signal::SIGKILL,
        );
    }
    let _ = child.kill();
}

#[cfg(not(unix))]
fn terminate_tree(child: &mut std::process::Child, _grace: Duration) {
    let _ = child.kill();
}

fn wait_for_exit(child: &mut std::process::Child, grace: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < grace {
        if child.try_wait().ok().flatten().is_some() {
            return true;
        }
        thread::sleep(POLL_INTERVAL.min(grace));
    }
    child.try_wait().ok().flatten().is_some()
}

#[cfg(all(test, unix))]
mod tests;
