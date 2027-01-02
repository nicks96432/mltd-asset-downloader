//! Error type definitions.

use std::path::{Path, PathBuf};

use thiserror::Error as ThisError;

use crate::bundle_error::BundleError;
use crate::puzzle::Error as PuzzleError;
use crate::typetree::TypeTreeError;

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
            Repr::Io { .. } => ErrorKind::Io,
            Repr::Bundle(BundleError::UnsupportedTextureFormat(_)) => ErrorKind::Unsupported,
            Repr::Bundle(_) => ErrorKind::Bundle,
            Repr::Puzzle(_) => ErrorKind::Puzzle,
            Repr::TypeTree(_) => ErrorKind::TypeTree,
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
/// New kinds may be added.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// A file system operation failed.
    Io,

    /// A Unity asset bundle is invalid, or an object in it cannot be read.
    Bundle,

    /// Puzzle solving failed.
    Puzzle,

    /// A type tree does not exist, is invalid, or does not match the object.
    TypeTree,

    /// This version of the crate cannot decode the format of a texture.
    Unsupported,
}

/// What went wrong, and its source.
#[derive(Debug, ThisError)]
pub(crate) enum Repr {
    #[error("failed to {op}{}", display(.path.as_deref()))]
    Io {
        /// What was being done, e.g. `"create directory"`.
        op: &'static str,

        /// The path the operation was applied to.
        path: Option<PathBuf>,

        source: std::io::Error,
    },

    #[error(transparent)]
    Bundle(#[from] BundleError),

    #[error("failed to solve puzzle: {0}")]
    Puzzle(#[from] PuzzleError),

    #[error(transparent)]
    TypeTree(#[from] TypeTreeError),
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
