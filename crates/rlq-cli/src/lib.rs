#![forbid(unsafe_code)]
use rlq_actions::{Message, english};
use std::{
    io::{self, Write},
    process::ExitCode,
};
pub fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (key, status) = match (args.next(), args.next()) {
        (None, None) => (Message::Help, 0),
        (Some(a), None) if a == "--help" || a == "-h" => (Message::Help, 0),
        (Some(a), None) if a == "--version" => (Message::Version, 0),
        _ => (Message::Invalid, 2),
    };
    let Some(text) = english(key) else {
        return ExitCode::FAILURE;
    };
    let result = if status == 0 {
        writeln!(io::stdout().lock(), "{text}")
    } else {
        writeln!(io::stderr().lock(), "{text}")
    };
    if result.is_err() {
        ExitCode::FAILURE
    } else {
        ExitCode::from(status)
    }
}
