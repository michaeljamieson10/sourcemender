use super::*;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct FailingReader;

impl Read for FailingReader {
    fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("synthetic read failure"))
    }
}

fn shell(script: &str) -> Command {
    let mut command = Command::new("sh");
    command.arg("-c").arg(script);
    command
}

#[test]
fn worker_errors_preserve_io_sources_and_stable_operator_text() {
    let io_error = || std::io::Error::other("synthetic transport failure");
    for error in [
        WorkerProcessError::Capture(io_error()),
        WorkerProcessError::Spawn(io_error()),
        WorkerProcessError::Wait(io_error()),
    ] {
        let source = std::error::Error::source(&error).expect("I/O source must be retained");
        assert_eq!(source.to_string(), "synthetic transport failure");
    }

    let bounded = WorkerProcessError::OutputTooLarge(4_096);
    assert_eq!(
        bounded.to_string(),
        "process output exceeded the bounded 4096 byte envelope"
    );
    assert!(std::error::Error::source(&bounded).is_none());

    let timeout = WorkerProcessError::TimedOut(Duration::from_secs(90));
    assert_eq!(
        timeout.to_string(),
        "process exceeded its finite 90 second deadline"
    );
    assert!(std::error::Error::source(&timeout).is_none());

    let signal = WorkerProcessError::SignalHandler("handler unavailable".to_owned());
    assert_eq!(
        signal.to_string(),
        "could not install signal forwarding: handler unavailable"
    );
    assert!(std::error::Error::source(&signal).is_none());
}

#[test]
fn captures_both_streams_and_preserves_the_exit_status() {
    let captured = run_bounded_capture(
        &mut shell("printf 'worker output'; printf 'worker warning' >&2; exit 7"),
        Duration::from_secs(1),
        1_024,
    )
    .unwrap();

    assert_eq!(captured.status.code(), Some(7));
    assert_eq!(captured.stdout, b"worker output");
    assert_eq!(captured.stderr, b"worker warning");
}

#[test]
fn refuses_combined_output_beyond_the_shared_ceiling() {
    let error = run_bounded_capture(
        &mut shell("printf '12345'; printf '67890' >&2"),
        Duration::from_secs(1),
        9,
    )
    .unwrap_err();

    assert!(matches!(error, WorkerProcessError::OutputTooLarge(9)));
}

#[test]
fn terminates_a_live_worker_as_soon_as_the_shared_output_ceiling_is_crossed() {
    let error = run_bounded_capture(
        &mut shell("printf '12345'; printf '67890' >&2; exec sleep 5"),
        Duration::from_secs(1),
        9,
    )
    .unwrap_err();

    assert!(matches!(error, WorkerProcessError::OutputTooLarge(9)));
}

#[test]
fn preserves_both_streams_at_the_exact_shared_ceiling() {
    let captured = run_bounded_capture(
        &mut shell("printf '12345'; printf '67890' >&2"),
        Duration::from_secs(1),
        10,
    )
    .unwrap();

    assert_eq!(captured.stdout, b"12345");
    assert_eq!(captured.stderr, b"67890");
}

#[test]
fn terminates_a_worker_that_outlives_its_deadline() {
    let error = run_bounded_capture(&mut shell("exec sleep 5"), Duration::from_millis(10), 1_024)
        .unwrap_err();

    assert!(
        matches!(error, WorkerProcessError::TimedOut(timeout) if timeout == Duration::from_millis(10))
    );
}

#[test]
fn a_pipe_read_failure_is_not_mistaken_for_end_of_stream() {
    let capture_failed = Arc::new(AtomicBool::new(false));
    let reader = spawn_pipe_reader(
        FailingReader,
        Arc::clone(&capture_failed),
        Arc::new(CaptureBudget::new(1_024)),
    );

    let error = reader.join().unwrap().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Other);
    assert!(capture_failed.load(Ordering::Acquire));
}

#[test]
fn a_broken_wait_handle_fails_closed_instead_of_leaving_pipe_readers_blocked() {
    let mut command = shell("exit 0");
    configure_child(&mut command);
    let mut child = command.spawn().unwrap();
    let pid = nix::unistd::Pid::from_raw(i32::try_from(child.id()).unwrap());
    nix::sys::wait::waitpid(pid, None).unwrap();
    let capture = StreamCapture::start(&mut child, 1_024);

    let error = supervise_child(&mut child, Duration::from_secs(1), &capture).unwrap_err();

    assert!(matches!(error, WorkerProcessError::Wait(_)));
    capture.finish().unwrap();
}

#[test]
fn supervision_reports_the_most_specific_concurrent_stop_reason() {
    use super::supervision::{select_stop_reason, StopObservations, StopReason};

    assert_eq!(
        select_stop_reason(StopObservations {
            capture_failed: true,
            output_limit: Some(9),
            timed_out: Some(Duration::from_secs(1)),
            termination_requested: true,
        }),
        Some(StopReason::CaptureFailed)
    );
    assert_eq!(
        select_stop_reason(StopObservations {
            output_limit: Some(9),
            timed_out: Some(Duration::from_secs(1)),
            termination_requested: true,
            ..StopObservations::default()
        }),
        Some(StopReason::OutputTooLarge(9))
    );
    assert_eq!(
        select_stop_reason(StopObservations {
            timed_out: Some(Duration::from_secs(1)),
            termination_requested: true,
            ..StopObservations::default()
        }),
        Some(StopReason::TimedOut(Duration::from_secs(1)))
    );
    assert_eq!(
        select_stop_reason(StopObservations {
            termination_requested: true,
            ..StopObservations::default()
        }),
        Some(StopReason::TerminationRequested)
    );
    assert_eq!(select_stop_reason(StopObservations::default()), None);
}
