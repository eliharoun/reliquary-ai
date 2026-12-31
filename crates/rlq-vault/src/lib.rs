#![forbid(unsafe_code)]
pub mod fsx;
pub mod paths;
pub mod records;

#[cfg(any(unix, windows))]
mod asset_seal;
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
pub use proof::{
    space::{RestoreSpace, estimate_restore},
    verify_export,
};

#[cfg(any(unix, windows))]
mod reader;
#[cfg(any(unix, windows))]
pub use proof::verify_model;
#[cfg(any(unix, windows))]
pub use reader::Check;
#[cfg(any(unix, windows))]
pub use reader::inventory::{
    Connected, EngineSnapshot, HeaderView, KitContents, ListedRecord, RecoveryInventory,
    StagingReport, engine_folders, inventory_unconfirmed,
};
#[cfg(any(unix, windows))]
pub use reader::{
    donors::{RecoveryTest, test_recovery, verify_with_donors},
    inspect_model,
};

pub fn protection(lengths: &[u64]) -> Result<(u64, u64), fsx::Failure> {
    let layout = rlq_repair::Layout::new(lengths)
        .map_err(|_| fsx::Failure::io(std::io::ErrorKind::InvalidData))?;
    Ok((layout.recovery_bytes(), layout.index_bytes() * 2))
}
