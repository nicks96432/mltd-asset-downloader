//! Utilities used in this crate.

use std::path::{Path, PathBuf};

use ahash::RandomState;
#[cfg(feature = "download")]
use {
    pin_project_lite::pin_project,
    std::io::Result,
    std::pin::Pin,
    std::task::{Context, Poll},
    tokio::io::{AsyncRead, ReadBuf},
};

use crate::error::Repr;

pub(crate) type HashMap<K, V> = std::collections::HashMap<K, V, RandomState>;

/// Receiver of the progress of a transfer, e.g. a progress bar.
pub trait Progress: Send {
    /// Sets the total length of the transfer.
    fn set_length(&mut self, len: u64);

    /// Advances the progress by `delta` units.
    fn advance(&mut self, delta: u64);
}

#[cfg(feature = "download")]
pin_project! {
    /// Adapter for [`tokio::io::AsyncRead`] to report progress.
    ///
    /// From [this stackoverflow answer].
    ///
    /// [this stackoverflow answer]: https://stackoverflow.com/a/73809326
    pub struct ProgressReadAdapter<'p, R: AsyncRead> {
        #[pin]
        inner: R,
        progress: Option<&'p mut dyn Progress>,
    }
}

#[cfg(feature = "download")]
impl<'p, R: AsyncRead> ProgressReadAdapter<'p, R> {
    /// Create a new [`ProgressReadAdapter`] from a [`tokio::io::AsyncRead`]
    /// reader and an optional [`Progress`] receiver.
    ///
    /// # Example
    ///
    /// ```
    /// use mltd_assets::util::{Progress, ProgressReadAdapter};
    /// use tokio::io::AsyncReadExt;
    ///
    /// #[derive(Default)]
    /// struct Counter(u64);
    ///
    /// impl Progress for Counter {
    ///     fn set_length(&mut self, _len: u64) {}
    ///
    ///     fn advance(&mut self, delta: u64) {
    ///         self.0 += delta;
    ///     }
    /// }
    ///
    /// #[tokio::main]
    /// async fn main() {
    ///     let mut counter = Counter::default();
    ///     let mut reader = ProgressReadAdapter::new(&b"Hello, world!"[..], Some(&mut counter));
    ///
    ///     let mut buf = Vec::new();
    ///     reader.read_to_end(&mut buf).await.unwrap();
    ///     drop(reader);
    ///
    ///     assert_eq!(counter.0, 13);
    /// }
    /// ```
    pub fn new(inner: R, progress: Option<&'p mut dyn Progress>) -> Self {
        Self { inner, progress }
    }
}

#[cfg(feature = "download")]
impl<R: AsyncRead> AsyncRead for ProgressReadAdapter<'_, R> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<Result<()>> {
        let this = self.project();

        let before = buf.filled().len();
        let result = this.inner.poll_read(cx, buf);
        let after = buf.filled().len();

        if result.is_ready()
            && let Some(progress) = this.progress
        {
            progress.advance((after - before) as u64);
        }

        result
    }
}

/// Joins path that is read from a manifest or an asset bundle to `base`, and makes
/// sure that the result stays inside `base`.
///
/// # Errors
///
/// Returns [`crate::Error`] with [`crate::ErrorKind::UnsafePath`] if `path` is absolute or
/// contains `..`, or if it contains `:` on Windows.
///
/// # Example
///
/// ```
/// use std::path::Path;
///
/// use mltd_assets::util::safe_join;
///
/// let path = safe_join(Path::new("out"), "assets/imas/a.png").unwrap();
/// assert_eq!(path, Path::new("out/assets/imas/a.png"));
///
/// assert!(safe_join(Path::new("out"), "../a.png").is_err());
/// ```
pub fn safe_join(base: &Path, path: &str) -> crate::error::Result<PathBuf> {
    mltd_util::safe_join(base, path).ok_or_else(|| Repr::UnsafePath(path.to_owned()).into())
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_safe_join() {
        let base = Path::new("out");

        assert_eq!(safe_join(base, "a/./b.png").unwrap(), Path::new("out/a/b.png"));
        assert!(safe_join(base, "../x").is_err());
        assert!(safe_join(base, "a/../../x").is_err());
        assert!(safe_join(base, "/etc/passwd").is_err());
    }

    #[test]
    #[cfg(windows)]
    fn test_safe_join_drive() {
        for path in ["C:/a", "x/C:/a", "x/D:a", "./C:/a", "x/a:b", "x/file:stream"] {
            assert!(safe_join(Path::new("out"), path).is_err(), "{path}");
        }
    }
}
