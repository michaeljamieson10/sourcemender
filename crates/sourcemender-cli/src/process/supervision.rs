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

pub(super) fn prepare_signal_forwarding() -> Result<(), WorkerProcessError> {
    TERMINATION_REQUESTED.store(false, Ordering::Release);
    SIGNAL_HANDLER
        .get_or_init(|| ctrlc::set_handler(request_termination).map_err(|error| error.to_string()))
        .as_ref()
        .map(|_| ())
        .map_err(|error| WorkerProcessError::SignalHandler(error.clone()))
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
