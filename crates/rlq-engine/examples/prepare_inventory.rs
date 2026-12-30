//! Maintainer-only reviewer. Does not install, sign, extract or run the archive.
#![forbid(unsafe_code)]

#[cfg(unix)]
fn run() -> Option<()> {
    use std::io::{Read, Write};
    let mut args = std::env::args_os().skip(1);
    let path = args.next()?;
    if args.next().is_some() {
        return None;
    }
    let mut request = Vec::new();
    std::io::stdin()
        .lock()
        .take(4097)
        .read_to_end(&mut request)
        .ok()?;
    let bytes =
        rlq_engine::archive::stored::unsigned_inventory(std::path::Path::new(&path), &request)
            .ok()?;
    let mut output = std::io::stdout().lock();
    output.write_all(&bytes).ok()?;
    output.flush().ok()?;
    writeln!(
        std::io::stderr().lock(),
        "{}",
        rlq_vault::records::digest(&bytes)
    )
    .ok()
}

fn main() -> std::process::ExitCode {
    #[cfg(unix)]
    if run().is_some() {
        return std::process::ExitCode::SUCCESS;
    }
    std::process::ExitCode::from(2)
}
