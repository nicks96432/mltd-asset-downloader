//! Error type definitions.

#[cfg(feature = "download")]
use std::path::{Path, PathBuf};

use thiserror::Error as ThisError;

use crate::manifest::ManifestError;
#[cfg(feature = "download")]
use crate::net::Error as NetworkError;

/// Error type of this crate.
#[derive(Debug, ThisError)]
#[error(transparent)]
pub struct Error {
    repr: Box<Repr>,
}

pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// Returns the [`ErrorKind`] of the error.
    ///
    /// # Example
    ///
    /// ```
    /// use std::path::Path;
    ///
    /// use mltd_assets::ErrorKind;
    /// use mltd_assets::util::safe_join;
    ///
    /// let error = safe_join(Path::new("out"), "../escape").unwrap_err();
    /// assert_eq!(error.kind(), ErrorKind::UnsafePath);
    /// ```
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self.repr.as_ref() {
            #[cfg(feature = "download")]
            Repr::Io { .. } => ErrorKind::Io,
            Repr::Manifest(_) => ErrorKind::Manifest,
            #[cfg(feature = "download")]
            Repr::Network(_) => ErrorKind::Network,
            Repr::UnknownPlatform(_) => ErrorKind::UnknownPlatform,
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
    #[cfg(feature = "download")]
    Io,

    /// The manifest cannot be (de)serialized.
    Manifest,

    /// A network request failed.
    #[cfg(feature = "download")]
    Network,

    /// The platform name is unknown.
    UnknownPlatform,

    /// The path read from an untrusted source escapes the directory it should stay in.
    UnsafePath,
}

/// What went wrong, and its source.
#[derive(Debug, ThisError)]
pub(crate) enum Repr {
    #[cfg(feature = "download")]
    #[error("failed to {op}{}", display(.path.as_deref()))]
    Io {
        /// What was being done, e.g. `"create directory"`.
        op: &'static str,

        /// The path the operation was applied to.
        path: Option<PathBuf>,

        source: std::io::Error,
    },

    #[error(transparent)]
    Manifest(#[from] ManifestError),

    #[cfg(feature = "download")]
    #[error(transparent)]
    Network(#[from] NetworkError),

    #[error("unknown platform: {0}")]
    UnknownPlatform(String),

    #[error("unsafe path: {0}")]
    UnsafePath(String),
}

#[cfg(feature = "download")]
impl Repr {
    /// Creates an error for the failed file system operation `op` on `path`.
    pub fn io(op: &'static str, path: Option<&Path>, source: std::io::Error) -> Self {
        Self::Io { op, path: path.map(Path::to_path_buf), source }
    }
}

/// Formats ` <path>` if the path is known.
#[cfg(feature = "download")]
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
