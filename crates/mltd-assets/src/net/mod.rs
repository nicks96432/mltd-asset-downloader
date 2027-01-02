//! Functions related to network requests.

#[cfg(feature = "download")]
mod error;
pub mod matsuri_api;

#[cfg(feature = "download")]
pub(crate) use self::error::Error;
pub use self::matsuri_api::*;
