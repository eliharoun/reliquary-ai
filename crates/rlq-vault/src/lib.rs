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

#[cfg(any(unix, windows))]
mod proof;
#[cfg(any(unix, windows))]
pub use proof::verify_export;

#[cfg(any(unix, windows))]
mod reader;
#[cfg(any(unix, windows))]
pub use proof::verify_model;
#[cfg(any(unix, windows))]
pub use reader::Check;
#[cfg(any(unix, windows))]
pub use reader::inspect_model;
#[cfg(any(unix, windows))]
pub use reader::inventory::{Connected, HeaderView, ListedRecord, inventory_unconfirmed};
