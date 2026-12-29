//! Private, line-framed stdio worker. No listener, command interpreter or file API.
#[cfg(unix)]
mod worker;
#[cfg(unix)]
fn main() -> std::io::Result<()> {
    worker::run()
}
#[cfg(not(unix))]
fn main() {}
