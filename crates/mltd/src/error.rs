//! Error type definitions.

use std::path::{Path, PathBuf};

use thiserror::Error as ThisError;

/// Error type of this crate.
#[derive(Debug, ThisError)]
#[error(transparent)]
pub struct Error {
    repr: Box<Repr>,
}

pub(crate) type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// Returns the [`ErrorKind`] of the error.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self.repr.as_ref() {
            Repr::Assets(e) => ErrorKind::Assets(e.kind()),
            Repr::Decode(e) => ErrorKind::Decode(e.kind()),
            Repr::Unity(e) => ErrorKind::Unity(e.kind()),
            Repr::Io { .. } => ErrorKind::Io,
            Repr::Image(_) => ErrorKind::Image,
            Repr::Panicked(_) => ErrorKind::Panicked,
            Repr::UnsafePath(_) => ErrorKind::UnsafePath,
        }
    }
}

impl From<mltd_assets::Error> for Error {
    fn from(error: mltd_assets::Error) -> Self {
        Repr::from(error).into()
    }
}

impl From<mltd_decode::Error> for Error {
    fn from(error: mltd_decode::Error) -> Self {
        Repr::from(error).into()
    }
}

impl From<mltd_unity::Error> for Error {
    fn from(error: mltd_unity::Error) -> Self {
        Repr::from(error).into()
    }
}

impl From<Repr> for Error {
    fn from(repr: Repr) -> Self {
        Self { repr: Box::new(repr) }
    }
}

/// The category of an [`Error`].
///
/// New kinds may be added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// An error of [`mltd_assets`].
    Assets(mltd_assets::ErrorKind),

    /// An error of [`mltd_decode`].
    Decode(mltd_decode::ErrorKind),

    /// An error of [`mltd_unity`].
    Unity(mltd_unity::ErrorKind),

    /// A file system operation failed.
    Io,

    /// An image cannot be encoded.
    Image,

    /// The code that unpacks a bundle panicked, which malformed data can cause.
    Panicked,

    /// An output path has no parent directory.
    UnsafePath,
}

/// What went wrong, and its source.
#[derive(Debug, ThisError)]
pub(crate) enum Repr {
    #[error(transparent)]
    Assets(#[from] mltd_assets::Error),

    #[error(transparent)]
    Decode(#[from] mltd_decode::Error),

    #[error(transparent)]
    Unity(#[from] mltd_unity::Error),

    #[error("failed to {op}{}", display(.path.as_deref()))]
    Io {
        /// What was being done, e.g. `"create directory"`.
        op: &'static str,

        /// The path the operation was applied to.
        path: Option<PathBuf>,

        source: std::io::Error,
    },

    #[error("image error: {0}")]
    Image(#[from] image::ImageError),

    #[error("panicked while unpacking: {0}")]
    Panicked(String),

    #[error("unsafe path: {0}")]
    UnsafePath(String),
}

impl Repr {
    /// Creates an error for the failed file system operation `op` on `path`.
    pub fn io(op: &'static str, path: Option<&Path>, source: std::io::Error) -> Self {
        Self::Io { op, path: path.map(Path::to_path_buf), source }
    }
}

/// Formats ` <path>` if the path is known.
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
