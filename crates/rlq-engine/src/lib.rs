#![forbid(unsafe_code)]
//! Runtime inventory is evidence only. No entry grants execution.
pub mod archive;
pub mod chat;
pub mod gateway;
pub mod health;
pub mod inputs;
pub mod isolation;
pub mod pool;
pub mod provider;
pub mod release;

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod supervision;
