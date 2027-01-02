//! Library of the `mltd` command line tool.
//!
//! [![github]](https://github.com/nicks96432/mltd-asset-downloader)
//!
//! [github]: https://img.shields.io/badge/github-333333?style=for-the-badge&labelColor=555555&logo=github
//!
//! [`pipeline`] unpacks, decodes and writes the assets in asset bundles. It is made with these
//! crates, which can also be used directly:
//!
//! - [`assets`]: manifests and asset downloading
//! - [`unity`]: Unity asset bundles
//! - [`decode`]: text and audio decoding

mod error;
pub mod pipeline;

pub use mltd_assets as assets;
pub use mltd_decode as decode;
pub use mltd_unity as unity;

pub use self::error::{Error, ErrorKind};

/// Shows the logs of this crate in the tests.
#[cfg(test)]
pub(crate) fn init_test_logger() {
    // fails if another test did this
    let _ = tracing_subscriber::fmt()
        .compact()
        .with_max_level(tracing::Level::DEBUG)
        .with_test_writer()
        .try_init();
}
