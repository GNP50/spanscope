//! Cargo subcommand that turns a spanscope profile into a single-file offline report.

use spanscope_core::report::{command, Name};
use std::io::Write;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1).collect::<Vec<_>>();
    // Cargo passes the name of the subcommand.
    if args.first().is_some_and(|arg| arg == "spanscope") {
        args.remove(0);
    }
    let name = Name {
        command: "cargo spanscope",
        program: "cargo-spanscope",
        version: env!("CARGO_PKG_VERSION"),
    };
    let outcome = command(name, &args);
    // A closed pipe is no reason to fail: the report is written.
    let _ = std::io::stdout().write_all(outcome.output.as_bytes());
    let _ = std::io::stderr().write_all(outcome.errors.as_bytes());
    if outcome.success {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
