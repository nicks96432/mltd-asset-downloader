//! Utilities used in this crate.

use std::path::{Component, Path, PathBuf};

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
    /// use mltd::util::{Progress, ProgressReadAdapter};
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
    /// tokio_test::block_on(async {
    ///     let mut counter = Counter::default();
    ///     let mut reader = ProgressReadAdapter::new(&b"Hello, world!"[..], Some(&mut counter));
    ///
    ///     let mut buf = Vec::new();
    ///     reader.read_to_end(&mut buf).await.unwrap();
    ///     drop(reader);
    ///
    ///     assert_eq!(counter.0, 13);
    /// });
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
/// use mltd::util::safe_join;
///
/// let path = safe_join(Path::new("out"), "assets/imas/a.png").unwrap();
/// assert_eq!(path, Path::new("out/assets/imas/a.png"));
///
/// assert!(safe_join(Path::new("out"), "../a.png").is_err());
/// ```
pub fn safe_join(base: &Path, path: &str) -> crate::error::Result<PathBuf> {
    let mut joined = base.to_path_buf();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(part)
                if !(cfg!(windows) && part.as_encoded_bytes().contains(&b':')) =>
            {
                joined.push(part);
            }
            Component::CurDir => (),
            _ => return Err(Repr::UnsafePath(path.to_owned()).into()),
        }
    }

    Ok(joined)
}

#[cfg(any(feature = "decode-audio", feature = "rabex"))]
pub(crate) fn sanitize_file_name(name: &str) -> String {
    name.replace(|c: char| c.is_control() || "<>:\"/\\|?*".contains(c), "_")
}

/// Creates an empty temporary file in the directory of `path` with a `suffix`.
///
/// The temporary file is removed when it is dropped.
#[cfg(any(
    feature = "decode-audio",
    feature = "decrypt-text",
    feature = "download",
    feature = "unpack",
))]
pub(crate) fn temp_file_for(path: &Path, suffix: &str) -> std::io::Result<tempfile::TempPath> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));

    // this file becomes the output, so it is created with the usual permissions and attributes
    // instead of the ones for temporary files
    let file = tempfile::Builder::new()
        .prefix(".tmp-")
        .suffix(suffix)
        .make_in(dir, |path| std::fs::File::create_new(path))?;

    Ok(file.into_temp_path())
}

/// Moves the temporary file to `path`, and replaces the existing file.
///
/// The temporary file stays if this fails, so the caller can try another path.
#[cfg(any(
    feature = "decode-audio",
    feature = "decrypt-text",
    feature = "download",
    feature = "unpack",
))]
pub(crate) fn persist(temp_path: &mut tempfile::TempPath, path: &Path) -> std::io::Result<()> {
    use std::sync::{Mutex, PoisonError};

    // Windows denies access if two threads replace the same file at the same time
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);

    // `TempPath::persist` fails on Windows if the path has 260 characters or more
    std::fs::rename(&*temp_path, path)?;
    temp_path.disable_cleanup(true);

    Ok(())
}

#[cfg(test)]
static TEST_LOGGER_INIT: std::sync::Once = std::sync::Once::new();

#[cfg(test)]
pub(crate) fn init_test_logger() {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;

    TEST_LOGGER_INIT.call_once(|| {
        tracing_subscriber::registry()
            .with(tracing_subscriber::fmt::layer().compact().with_file(true).with_line_number(true))
            .with(
                tracing_subscriber::filter::Targets::new()
                    .with_target("mltd", tracing::Level::DEBUG)
                    .with_default(tracing::Level::INFO),
            )
            .init();
    });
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

    #[test]
    #[cfg(any(feature = "decode-audio", feature = "decrypt-text", feature = "unpack"))]
    fn test_persist_long_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a".repeat(250));
        for data in ["old", "new"] {
            let mut temp_path = temp_file_for(&path, ".part").unwrap();
            std::fs::write(&temp_path, data).unwrap();
            persist(&mut temp_path, &path).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), data);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    #[cfg(any(feature = "decode-audio", feature = "rabex"))]
    fn test_sanitize_file_name() {
        assert_eq!(sanitize_file_name("song_bgm"), "song_bgm");
        assert_eq!(sanitize_file_name("../..\\C:x\0"), ".._.._C_x_");
    }
}
