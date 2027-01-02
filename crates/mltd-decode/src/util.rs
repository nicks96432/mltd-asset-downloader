//! Writing the output files.

use std::path::Path;

/// Creates an empty temporary file in the directory of `path` with a `suffix`.
///
/// The temporary file is removed when it is dropped.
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
