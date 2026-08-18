//! Worker deadlines, signal forwarding, and whole-process-tree termination.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use super::capture::StreamCapture;
use super::WorkerProcessError;

const POLL_INTERVAL: Duration = Duration::from_millis(25);
const TERMINATION_GRACE: Duration = Duration::from_secs(5);

#[cfg(unix)]
static ACTIVE_PROCESS_GROUP: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static TERMINATION_REQUESTED: AtomicBool = AtomicBool::new(false);
static SIGNAL_HANDLER: OnceLock<Result<(), String>> = OnceLock::new();

/// Why a live worker must stop, in supervision-priority order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StopReason {
    CaptureFailed,
    OutputTooLarge(usize),
    TimedOut(Duration),
    TerminationRequested,
}

/// Concurrent stop observations collected during one supervision poll.
///
/// Named fields keep the priority function auditable when several conditions
/// become visible together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct StopObservations {
    pub(super) capture_failed: bool,
    pub(super) output_limit: Option<usize>,
    pub(super) timed_out: Option<Duration>,
    pub(super) termination_requested: bool,
}

pub(super) fn prepare_signal_forwarding() -> Result<(), WorkerProcessError> {
    TERMINATION_REQUESTED.store(false, Ordering::Release);
    SIGNAL_HANDLER
        .get_or_init(|| ctrlc::set_handler(request_termination).map_err(|error| error.to_string()))
        .as_ref()
        .map_err(|error| WorkerProcessError::SignalHandler(error.clone()))?;
    Ok(())
}

/// Wait for exactly one terminal condition: exit, overflow, timeout, or signal.
pub(super) fn supervise_child(
    child: &mut std::process::Child,
    timeout: Duration,
    capture: &StreamCapture,
) -> Result<std::process::ExitStatus, WorkerProcessError> {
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
        if let Some(status) = polled {
            return Ok(status);
        }

        let observations = StopObservations {
            capture_failed: capture.failed(),
            output_limit: capture.exceeded_limit().then_some(capture.output_limit()),
            timed_out: (started.elapsed() >= timeout).then_some(timeout),
            termination_requested: TERMINATION_REQUESTED.load(Ordering::Acquire),
        };
        if let Some(reason) = select_stop_reason(observations) {
            return stop_child(child, reason);
        }

        thread::sleep(POLL_INTERVAL);
    }
}

/// Select one failure even if concurrent observations become visible together.
///
/// Capture integrity wins over size, size wins over time, and all three win
/// over an operator signal. This keeps the most specific primary failure while
/// still guaranteeing that every stop path terminates the complete tree.
pub(super) const fn select_stop_reason(observations: StopObservations) -> Option<StopReason> {
    if observations.capture_failed {
        Some(StopReason::CaptureFailed)
    } else if let Some(limit) = observations.output_limit {
        Some(StopReason::OutputTooLarge(limit))
    } else if let Some(timeout) = observations.timed_out {
        Some(StopReason::TimedOut(timeout))
    } else if observations.termination_requested {
        Some(StopReason::TerminationRequested)
    } else {
        None
    }
}

fn stop_child(
    child: &mut std::process::Child,
    reason: StopReason,
) -> Result<std::process::ExitStatus, WorkerProcessError> {
    terminate_tree(child, TERMINATION_GRACE);
    // Reap exactly once after every supervised stop. Error-producing paths
    // intentionally keep their more specific primary diagnosis; an operator
    // termination still reports the wait result as its process outcome.
    let status = child.wait();
    match reason {
        StopReason::CaptureFailed => Err(WorkerProcessError::Capture(std::io::Error::other(
            "output capture stopped before the process exited",
        ))),
        StopReason::OutputTooLarge(limit) => Err(WorkerProcessError::OutputTooLarge(limit)),
        StopReason::TimedOut(timeout) => Err(WorkerProcessError::TimedOut(timeout)),
        StopReason::TerminationRequested => status.map_err(WorkerProcessError::Wait),
    }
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

pub(super) struct ActiveProcessGroup;

impl ActiveProcessGroup {
    pub(super) fn new(child: &std::process::Child) -> Self {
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
