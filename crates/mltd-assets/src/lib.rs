//! Manifests and asset downloading of MLTD.
//!
//! - [`manifest`] parses and compares the manifests, which list all the assets of a version
//! - [`asset`] identifies assets, and downloads them from the asset server
//! - [`net`] gets the asset versions from `api.matsurihi.me`
//!
//! Everything that needs a network connection is behind the `download` feature, which is enabled
//! by default. Without it, this crate has no network or async dependency.

pub mod asset;
mod error;
pub mod manifest;
pub mod net;
pub mod util;

pub use self::error::{Error, ErrorKind};
