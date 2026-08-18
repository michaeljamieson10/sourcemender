//! Bounded subprocess transport for the Bright Data CLI.
//!
//! This parent owns the serialized process-wide signal-handler boundary, spawn
//! order, and final result assembly. [`capture`] owns the two pipe-reader
//! threads and their shared byte budget; [`supervision`] owns deadlines,
//! signal forwarding, and whole-process-tree termination.

use std::fmt;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Mutex;
use std::time::Duration;

static PROCESS_LOCK: Mutex<()> = Mutex::new(());

mod capture;
mod supervision;

use capture::StreamCapture;
#[cfg(test)]
use capture::{spawn_pipe_reader, CaptureBudget};
use supervision::{prepare_signal_forwarding, supervise_child, ActiveProcessGroup};

#[derive(Debug)]
pub(super) enum WorkerProcessError {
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
pub(super) struct CapturedOutput {
    pub(super) status: ExitStatus,
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
}

pub(super) fn run_bounded_capture(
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

    let supervised_status = supervise_child(&mut child, timeout, &capture);

    // Join and validate both pipe readers before propagating the supervision
    // result. A capture failure means the worker's output is incomplete, so it
    // is the more truthful outcome even if the child also reached a deadline.
    let captured_streams = capture.finish()?;
    let status = supervised_status?;

    Ok(CapturedOutput {
        status,
        stdout: captured_streams.stdout,
        stderr: captured_streams.stderr,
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

#[cfg(all(test, unix))]
mod tests;
