//! Concurrent stdout/stderr capture under one shared byte budget.

use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use super::WorkerProcessError;

/// Fixed read size per pipe without charging 16 KiB to each reader's stack.
const READ_CHUNK_BYTES: usize = 16 * 1024;

/// Owns both pipe readers and their shared output budget.
pub(super) struct StreamCapture {
    stdout: Arc<Mutex<Vec<u8>>>,
    stderr: Arc<Mutex<Vec<u8>>>,
    capture_failed: Arc<AtomicBool>,
    budget: Arc<CaptureBudget>,
    readers: Vec<thread::JoinHandle<std::io::Result<()>>>,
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
    pub(super) fn new(limit: usize) -> Self {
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

pub(super) fn spawn_collector(
    mut reader: impl Read + Send + 'static,
    output: Arc<Mutex<Vec<u8>>>,
    capture_failed: Arc<AtomicBool>,
    budget: Arc<CaptureBudget>,
) -> thread::JoinHandle<std::io::Result<()>> {
    thread::spawn(move || {
        let mut buffer = vec![0_u8; READ_CHUNK_BYTES].into_boxed_slice();
        loop {
            let read = match reader.read(buffer.as_mut()) {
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
