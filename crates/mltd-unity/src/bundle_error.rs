//! Errors of reading Unity asset bundles.

use thiserror::Error as ThisError;

use crate::error::{Error, Repr};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// A Unity asset bundle is invalid, or an object in it cannot be read.
#[derive(Debug, ThisError)]
pub(crate) enum BundleError {
    /// The file does not start with the `UnityFS` signature.
    #[error("not a UnityFS bundle")]
    NotUnityFs,

    /// The object does not exist in the bundle.
    #[error("object {0} does not exist")]
    ObjectNotFound(i64),

    /// The class of the object cannot be read by the requested method.
    #[error("cannot read object of class {0} as {1}")]
    UnsupportedClass(String, &'static str),

    /// The format of the texture cannot be decoded.
    #[error("unsupported texture format {0}")]
    UnsupportedTextureFormat(i32),

    /// The bundle ends unexpectedly.
    #[error("{0} is truncated")]
    Truncated(&'static str),

    /// The streaming resource of an object cannot be found.
    #[error("streaming resource `{0}` does not exist")]
    ResourceNotFound(String),

    /// The file entry in the bundle is not a resource file.
    #[error("`{0}` is a serialized file, not a resource")]
    NotAResource(String),

    /// The streaming data exceeds the resource file.
    #[error("streaming data is out of range")]
    ResourceOutOfRange,

    /// Parsing or decoding the content failed.
    #[error("failed to {what}")]
    Corrupted {
        what: &'static str,

        #[source]
        source: BoxError,
    },
}

impl BundleError {
    /// Creates an error for the content that cannot be parsed or decoded while doing `what`.
    pub fn corrupted(what: &'static str, source: impl Into<BoxError>) -> Self {
        Self::Corrupted { what, source: source.into() }
    }
}

impl From<BundleError> for Error {
    fn from(value: BundleError) -> Self {
        Repr::from(value).into()
    }
}
