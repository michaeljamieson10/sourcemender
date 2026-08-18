//! Minimal process entry point for `SourceMender`'s effect-owning CLI.
//!
//! Domain decisions remain in the deterministic core; this binary admits
//! operating-system arguments and delegates the selected workflow.

mod policy;
mod process;
mod signal_cli;

use std::env;
use std::process::ExitCode;

use serde_json::json;

fn main() -> ExitCode {
    let args = match env::args_os()
        .skip(1)
        .map(|value| value.into_string())
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(args) => args,
        Err(_) => return fail("SOURCEMENDER_USAGE", "arguments must be valid Unicode", 2),
    };

    if args.is_empty() || matches!(args.first().map(String::as_str), Some("-h" | "--help")) {
        print_root_help();
        return ExitCode::SUCCESS;
    }
    if matches!(args.first().map(String::as_str), Some("-V" | "--version")) {
        println!("sourcemender {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    let cwd = match env::current_dir() {
        Ok(path) => path,
        Err(error) => return fail("SOURCEMENDER_RUNTIME", &error.to_string(), 1),
    };
    match signal_cli::try_run(&args, &cwd, &cwd) {
        Some(Ok(code)) => code,
        Some(Err(error)) => fail(error.code, &error.message, error.exit_code),
        None => fail(
            "SOURCEMENDER_USAGE",
            "unknown command; run `sourcemender --help`",
            2,
        ),
    }
}

fn print_root_help() {
    println!(
        "SourceMender — deterministic self-healing public-web evidence\n\n\
         Usage:\n  sourcemender signal <command> [options]\n\n\
         Start with:\n  sourcemender signal --help"
    );
}

fn fail(code: &'static str, message: &str, exit_code: u8) -> ExitCode {
    eprintln!("{}", json!({"code": code, "message": message}));
    ExitCode::from(exit_code)
}
