//! Tap to Yap: one binary, one process, one config file. See "How the code fits" in `AGENTS.md` for the
//! module layout and each seam's contract.

pub mod capture;
pub mod config;
pub mod control;
pub mod core;
pub mod endpoint;
pub mod error;
pub mod event;
#[cfg(target_os = "macos")]
mod macos;
pub mod persona;
pub mod phrase;
mod tap;
pub mod tidy;
pub mod transcribe;
#[cfg(target_os = "linux")]
pub mod trigger;
pub mod typing;
pub mod ui;
#[cfg(target_os = "linux")]
pub mod wl;
pub mod words;

pub use error::{Error, Result};
#[cfg(target_os = "macos")]
pub use macos::{bundled, signed_as_app, start_failed, trigger};

/// Whether this process is the Mac app, which holds permissions of its own.
#[cfg(not(target_os = "macos"))]
pub fn bundled() -> bool {
    false
}

/// Whether this process may hold the Mac app's permissions, however it was started.
#[cfg(not(target_os = "macos"))]
pub fn signed_as_app() -> bool {
    false
}

/// A variable that changes what the app does, for tests and development. The Mac app has none: any
/// program can start it with what it likes, and would borrow its permissions through one.
pub(crate) fn debug_var(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(name).filter(|_| !signed_as_app())
}
