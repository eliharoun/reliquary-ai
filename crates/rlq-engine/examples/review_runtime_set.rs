//! Offline review for distribution maintainers. No installation or launch.
#![forbid(unsafe_code)]

#[cfg(unix)]
fn review() -> Option<()> {
    use std::io::{Read, Write};
    let mut args = std::env::args_os().skip(1);
    let directory = args.next()?;
    if args.next().is_some() {
        return None;
    }
    let mut request = Vec::new();
    std::io::stdin()
        .lock()
        .take(4097)
        .read_to_end(&mut request)
        .ok()?;
    let report =
        rlq_engine::archive::stored::review_runtime_set(std::path::Path::new(&directory), &request)
            .ok()?;
    let mut out = std::io::stdout().lock();
    out.write_all(&report).ok()?;
    out.flush().ok()
}

fn main() -> std::process::ExitCode {
    #[cfg(unix)]
    if review().is_some() {
        return std::process::ExitCode::SUCCESS;
    }
    std::process::ExitCode::from(2)
}
