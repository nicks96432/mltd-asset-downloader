//! Decodes the text and audio assets of MLTD.
//!
//! - with the `text` feature, [`text`] encrypts and decrypts text assets
//! - with the `audio` feature, [`audio`] decodes audio assets to PCM samples with vgmstream
//! - with the `ffmpeg` feature, [`audio`] also transcodes audio assets to files with `FFmpeg`
//!
//! The `text` and `audio` features are enabled by default.

#[cfg(feature = "audio")]
pub mod audio;
mod error;
#[cfg(feature = "text")]
pub mod text;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub use self::error::{Error, ErrorKind};

/// File extensions for audio assets in MLTD, which are decoded after all the files are unpacked.
pub const AUDIO_EXTENSIONS: &[&str; 2] = &["acb", "awb"];

/// File extensions for encrypted text assets in MLTD.
pub const ENCRYPTED_TEXT_EXTENSIONS: &[&str; 2] = &["gtx", "mld"];

/// Kinds of assets that can be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    /// An audio file, see [`AUDIO_EXTENSIONS`].
    Audio,

    /// An encrypted text file, see [`ENCRYPTED_TEXT_EXTENSIONS`].
    EncryptedText,
}

/// Removes the `.bytes` extension that Unity adds to text assets.
///
/// # Example
///
/// ```
/// use std::path::Path;
///
/// use mltd_decode::strip_bytes;
///
/// assert_eq!(strip_bytes(Path::new("a/song.acb.bytes")), Path::new("a/song.acb"));
/// assert_eq!(strip_bytes(Path::new("a/new_1.txt")), Path::new("a/new_1.txt"));
/// assert_eq!(strip_bytes(Path::new("a/name")), Path::new("a/name"));
/// ```
#[must_use]
pub fn strip_bytes(path: &Path) -> PathBuf {
    if path.extension() == Some(OsStr::new("bytes")) {
        path.with_extension("")
    } else {
        path.to_owned()
    }
}

/// Returns the extension of `path` if it is valid UTF-8.
fn extension(path: &Path) -> &str {
    path.extension().and_then(OsStr::to_str).unwrap_or_default()
}

/// Tells the kind of the asset at `path` from its extension.
///
/// The `.bytes` extension that Unity adds to text assets is ignored, so `x.gtx.bytes` is
/// encrypted text and `x.acb.bytes` is audio.
///
/// # Example
///
/// ```
/// use std::path::Path;
///
/// use mltd_decode::{AssetKind, asset_kind};
///
/// assert_eq!(asset_kind(Path::new("bgm.acb")), Some(AssetKind::Audio));
/// assert_eq!(asset_kind(Path::new("bgm.awb.bytes")), Some(AssetKind::Audio));
/// assert_eq!(asset_kind(Path::new("commu.gtx.bytes")), Some(AssetKind::EncryptedText));
/// assert_eq!(asset_kind(Path::new("card.png")), None);
/// ```
#[must_use]
pub fn asset_kind(path: &Path) -> Option<AssetKind> {
    let path = strip_bytes(path);
    let ext = extension(&path);

    if AUDIO_EXTENSIONS.contains(&ext) {
        Some(AssetKind::Audio)
    } else if ENCRYPTED_TEXT_EXTENSIONS.contains(&ext) {
        Some(AssetKind::EncryptedText)
    } else {
        None
    }
}

/// Shows the logs of this crate in the tests.
#[cfg(all(test, feature = "ffmpeg"))]
pub(crate) fn init_test_logger() {
    // fails if another test did this
    let _ = tracing_subscriber::fmt()
        .compact()
        .with_max_level(tracing::Level::DEBUG)
        .with_test_writer()
        .try_init();
}
