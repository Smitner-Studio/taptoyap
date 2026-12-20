//! Tap to Yap: one binary, one process, one config file. See "How the code fits" in `AGENTS.md` for the
//! module layout and each seam's contract.

pub mod capture;
pub mod config;
pub mod control;
pub mod core;
pub mod endpoint;
pub mod error;
pub mod event;
pub mod persona;
pub mod phrase;
mod tap;
pub mod tidy;
pub mod transcribe;
pub mod trigger;
pub mod typing;
pub mod ui;
pub mod words;

pub use error::{Error, Result};
