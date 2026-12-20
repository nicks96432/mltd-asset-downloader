//! Errors of network requests.

use thiserror::Error as ThisError;

use crate::error::Repr;

#[derive(Debug, ThisError)]
#[error("cannot access {url}: {kind}")]
pub(crate) struct Error {
    pub kind: ErrorKind,
    pub url: reqwest::Url,
    pub source: Option<reqwest::Error>,
}

#[derive(Debug, ThisError)]
pub(crate) enum ErrorKind {
    #[error("failed to send request")]
    Request,

    #[error("failed to decode response body")]
    Decode,

    #[cfg_attr(not(feature = "download"), allow(dead_code))]
    #[error("server responded with status {0}")]
    Status(u16),
}

impl Error {
    #[cfg_attr(not(feature = "download"), allow(dead_code))]
    pub const fn status(url: reqwest::Url, status: u16) -> Self {
        Self { kind: ErrorKind::Status(status), url, source: None }
    }

    pub const fn request(url: reqwest::Url, source: Option<reqwest::Error>) -> Self {
        Self { kind: ErrorKind::Request, url, source }
    }

    pub const fn decode(url: reqwest::Url, source: Option<reqwest::Error>) -> Self {
        Self { kind: ErrorKind::Decode, url, source }
    }
}

impl From<Error> for crate::Error {
    fn from(err: Error) -> Self {
        Repr::from(err).into()
    }
}
