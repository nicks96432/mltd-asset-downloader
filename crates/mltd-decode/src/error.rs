//! Error type definitions.

#[cfg(any(feature = "ffmpeg", feature = "text"))]
use std::path::{Path, PathBuf};

use thiserror::Error as ThisError;

#[cfg(feature = "audio")]
use crate::audio::AudioDecodeError;
#[cfg(feature = "text")]
use crate::text::AesError;

/// Error type of this crate.
#[derive(Debug, ThisError)]
#[error(transparent)]
pub struct Error {
    repr: Box<Repr>,
}

#[cfg(any(feature = "audio", feature = "text"))]
pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// Returns the [`ErrorKind`] of the error.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match *self.repr {
            #[cfg(any(feature = "ffmpeg", feature = "text"))]
            Repr::Io { .. } => ErrorKind::Io,
            #[cfg(feature = "text")]
            Repr::Aes(_) => ErrorKind::Aes,
            #[cfg(feature = "audio")]
            Repr::AudioDecode(_) => ErrorKind::AudioDecode,
            #[cfg(feature = "audio")]
            Repr::MissingCompanion(_) => ErrorKind::MissingCompanion,
            #[cfg(feature = "audio")]
            Repr::OutOfRange(..) => ErrorKind::OutOfRange,
            #[cfg(feature = "ffmpeg")]
            Repr::UnsafePath(_) => ErrorKind::UnsafePath,
        }
    }
}

impl From<Repr> for Error {
    fn from(repr: Repr) -> Self {
        Self { repr: Box::new(repr) }
    }
}

/// The category of an [`Error`].
///
/// New kinds may be added, and some of them only exist when the related feature is enabled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// A file system operation failed.
    #[cfg(any(feature = "ffmpeg", feature = "text"))]
    Io,

    /// Text decryption failed.
    #[cfg(feature = "text")]
    Aes,

    /// Audio decoding or encoding failed.
    #[cfg(feature = "audio")]
    AudioDecode,

    /// An audio file has no audio, because the audio is in another file which is not given.
    #[cfg(feature = "audio")]
    MissingCompanion,

    /// The index of a subsong is out of range.
    #[cfg(feature = "audio")]
    OutOfRange,

    /// The output file cannot be named after the path of the input.
    #[cfg(feature = "ffmpeg")]
    UnsafePath,
}

/// What went wrong, and its source.
#[derive(Debug, ThisError)]
pub(crate) enum Repr {
    #[cfg(any(feature = "ffmpeg", feature = "text"))]
    #[error("failed to {op}{}", display(.path.as_deref()))]
    Io {
        /// What was being done, e.g. `"create directory"`.
        op: &'static str,

        /// The path the operation was applied to.
        path: Option<PathBuf>,

        source: std::io::Error,
    },

    #[cfg(feature = "text")]
    #[error(transparent)]
    Aes(#[from] AesError),

    #[cfg(feature = "audio")]
    #[error("failed to decode audio: {0}")]
    AudioDecode(#[from] AudioDecodeError),

    #[cfg(feature = "audio")]
    #[error("`{0}` has no audio, its .awb file is necessary")]
    MissingCompanion(String),

    #[cfg(feature = "audio")]
    #[error("subsong {0} out of range, the file has {1}")]
    OutOfRange(usize, usize),

    #[cfg(feature = "ffmpeg")]
    #[error("unsafe path: {0}")]
    UnsafePath(String),
}

#[cfg(any(feature = "ffmpeg", feature = "text"))]
impl Repr {
    /// Creates an error for the failed file system operation `op` on `path`.
    pub fn io(op: &'static str, path: Option<&Path>, source: std::io::Error) -> Self {
        Self::Io { op, path: path.map(Path::to_path_buf), source }
    }
}

/// Formats ` <path>` if the path is known.
#[cfg(any(feature = "ffmpeg", feature = "text"))]
fn display(path: Option<&Path>) -> String {
    path.map(|path| format!(" `{}`", path.display())).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn assert_send_sync<T>()
    where
        T: Send + Sync,
    {
    }

    #[test]
    const fn test_error() {
        assert_send_sync::<Error>();
    }
}
