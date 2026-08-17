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
    OutputTooLarge(usize),
    Spawn(std::io::Error),
    Wait(std::io::Error),
    SignalHandler(String),
    TimedOut(Duration),
}

impl fmt::Display for WorkerProcessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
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

impl std::error::Error for WorkerProcessError {}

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
    let _lock = PROCESS_LOCK
        .lock()
        .map_err(|_| WorkerProcessError::Wait(std::io::Error::other("process lock poisoned")))?;
    prepare_signal_forwarding()?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(WorkerProcessError::Spawn)?;
    let _active = ActiveProcessGroup::new(&child);
    let output_bytes = Arc::new(AtomicUsize::new(0));
    let output_exceeded = Arc::new(AtomicBool::new(false));
    let stdout = Arc::new(Mutex::new(Vec::new()));
    let stderr = Arc::new(Mutex::new(Vec::new()));
    let stdout_thread = child.stdout.take().map(|reader| {
        spawn_collector(
            reader,
            Arc::clone(&stdout),
            Arc::clone(&output_bytes),
            Arc::clone(&output_exceeded),
            output_limit,
        )
    });
    let stderr_thread = child.stderr.take().map(|reader| {
        spawn_collector(
            reader,
            Arc::clone(&stderr),
            Arc::clone(&output_bytes),
            Arc::clone(&output_exceeded),
            output_limit,
        )
    });

    let started = Instant::now();
    let result = loop {
        match child.try_wait().map_err(WorkerProcessError::Wait)? {
            Some(status) => break Ok(status),
            None if output_exceeded.load(Ordering::Acquire) => {
                terminate_tree(&mut child, TERMINATION_GRACE);
                let _ = child.wait();
                break Err(WorkerProcessError::OutputTooLarge(output_limit));
            }
            None if started.elapsed() >= timeout => {
                terminate_tree(&mut child, TERMINATION_GRACE);
                let _ = child.wait();
                break Err(WorkerProcessError::TimedOut(timeout));
            }
            None if TERMINATION_REQUESTED.load(Ordering::Acquire) => {
                terminate_tree(&mut child, TERMINATION_GRACE);
                break child.wait().map_err(WorkerProcessError::Wait);
            }
            None => thread::sleep(POLL_INTERVAL),
        }
    };
    if let Some(handle) = stdout_thread {
        let _ = handle.join();
    }
    if let Some(handle) = stderr_thread {
        let _ = handle.join();
    }
    if output_exceeded.load(Ordering::Acquire) {
        return Err(WorkerProcessError::OutputTooLarge(output_limit));
    }
    let status = result?;
    let stdout = take_output(stdout, "stdout")?;
    let stderr = take_output(stderr, "stderr")?;
    Ok(CapturedOutput {
        status,
        stdout,
        stderr,
    })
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
    output_bytes: Arc<AtomicUsize>,
    output_exceeded: Arc<AtomicBool>,
    output_limit: usize,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buffer = [0_u8; 16 * 1024];
        loop {
            let Ok(read) = reader.read(&mut buffer) else {
                return;
            };
            if read == 0 {
                return;
            }
            let previous = output_bytes.fetch_add(read, Ordering::AcqRel);
            if previous.saturating_add(read) > output_limit {
                output_exceeded.store(true, Ordering::Release);
                return;
            }
            let Ok(mut output) = output.lock() else {
                output_exceeded.store(true, Ordering::Release);
                return;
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
