#![forbid(unsafe_code)]
pub mod fsx;
pub mod paths;
pub mod records;

#[cfg(unix)]
pub mod disk;
pub mod inspect;
#[cfg(unix)]
pub mod layout;

#[cfg(any(unix, windows))]
pub mod kit;
