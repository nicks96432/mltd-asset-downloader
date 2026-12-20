//! Functions related to network requests.

#[cfg(any(feature = "download", feature = "asset-ripper"))]
mod error;
pub mod matsuri_api;

#[cfg(any(feature = "download", feature = "asset-ripper"))]
pub(crate) use self::error::Error;
pub use self::matsuri_api::*;
