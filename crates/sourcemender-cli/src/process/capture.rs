//! Concurrent stdout/stderr capture under one shared byte budget.
//!
//! Each pipe reader owns its retained bytes, so the read loop needs no buffer
//! lock. Only the atomic combined-byte budget and early-failure flag are shared.

use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

use super::WorkerProcessError;

/// Fixed read size per pipe without charging 16 KiB to each reader's stack.
const READ_CHUNK_BYTES: usize = 16 * 1024;

type PipeReader = thread::JoinHandle<std::io::Result<Vec<u8>>>;

/// Owns both pipe readers and their shared output budget.
pub(super) struct StreamCapture {
    stdout: Option<PipeReader>,
    stderr: Option<PipeReader>,
    capture_failed: Arc<AtomicBool>,
    budget: Arc<CaptureBudget>,
}

/// Completed output channels kept named so they cannot be swapped by position.
pub(super) struct CapturedStreams {
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
}

/// One atomic byte allowance shared by the stdout and stderr readers.
pub(super) struct CaptureBudget {
    bytes_seen: AtomicUsize,
    exceeded: AtomicBool,
    limit: usize,
}

impl CaptureBudget {
    pub(super) const fn new(limit: usize) -> Self {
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
    pub(super) fn start(child: &mut std::process::Child, output_limit: usize) -> Self {
        let capture_failed = Arc::new(AtomicBool::new(false));
        let budget = Arc::new(CaptureBudget::new(output_limit));
        let stdout = child.stdout.take().map(|reader| {
            spawn_pipe_reader(reader, Arc::clone(&capture_failed), Arc::clone(&budget))
        });
        let stderr = child.stderr.take().map(|reader| {
            spawn_pipe_reader(reader, Arc::clone(&capture_failed), Arc::clone(&budget))
        });

        Self {
            stdout,
            stderr,
            capture_failed,
            budget,
        }
    }

    pub(super) fn exceeded_limit(&self) -> bool {
        self.budget.was_exceeded()
    }

    pub(super) fn output_limit(&self) -> usize {
        self.budget.limit
    }

    pub(super) fn failed(&self) -> bool {
        self.capture_failed.load(Ordering::Acquire)
    }

    pub(super) fn finish(self) -> Result<CapturedStreams, WorkerProcessError> {
        let Self {
            stdout,
            stderr,
            capture_failed: _,
            budget,
        } = self;

        // Join both before returning either error so neither pipe reader is
        // abandoned while it may still own a child-process handle.
        let stdout = join_pipe_reader(stdout);
        let stderr = join_pipe_reader(stderr);
        let stdout = stdout.map_err(WorkerProcessError::Capture)?;
        let stderr = stderr.map_err(WorkerProcessError::Capture)?;
        if budget.was_exceeded() {
            return Err(WorkerProcessError::OutputTooLarge(budget.limit));
        }

        Ok(CapturedStreams { stdout, stderr })
    }
}

fn join_pipe_reader(reader: Option<PipeReader>) -> std::io::Result<Vec<u8>> {
    let Some(reader) = reader else {
        return Ok(Vec::new());
    };
    reader
        .join()
        .unwrap_or_else(|_| Err(std::io::Error::other("output collector thread panicked")))
}

pub(super) fn spawn_pipe_reader(
    mut reader: impl Read + Send + 'static,
    capture_failed: Arc<AtomicBool>,
    budget: Arc<CaptureBudget>,
) -> PipeReader {
    thread::spawn(move || {
        let mut buffer = vec![0_u8; READ_CHUNK_BYTES].into_boxed_slice();
        let mut output = Vec::new();
        loop {
            let read = match reader.read(buffer.as_mut()) {
                Ok(read) => read,
                Err(error) => {
                    capture_failed.store(true, Ordering::Release);
                    return Err(error);
                }
            };
            if read == 0 {
                return Ok(output);
            }
            if !budget.admit(read) {
                return Ok(output);
            }
            output.extend_from_slice(&buffer[..read]);
        }
    })
}
