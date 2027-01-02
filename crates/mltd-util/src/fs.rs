//! Writes files through temporary files, so that a file is complete when it appears at its path.

use std::io::Result;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

pub use tempfile::TempPath;

/// Creates an empty temporary file in the directory of `path` with a `suffix`.
///
/// The temporary file is removed when it is dropped. Use [`persist`] to keep it.
///
/// # Errors
///
/// This function fails if the file cannot be created.
pub fn temp_file_for(path: &Path, suffix: &str) -> Result<TempPath> {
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
/// # Errors
///
/// This function fails if the file cannot be moved. The temporary file stays, so the caller can
/// try another path.
pub fn persist(temp_path: &mut TempPath, path: &Path) -> Result<()> {
    // Windows denies access if two threads replace the same file at the same time
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);

    // `TempPath::persist` fails on Windows if the path has 260 characters or more
    std::fs::rename(&*temp_path, path)?;
    temp_path.disable_cleanup(true);

    Ok(())
}

/// Writes `data` to `path`, and replaces the existing file.
///
/// If this function fails, the existing file does not change.
///
/// # Errors
///
/// This function fails if the file cannot be written, or if its directory does not exist.
pub fn write(path: &Path, data: impl AsRef<[u8]>) -> Result<()> {
    let mut temp_path = temp_file_for(path, ".part")?;
    std::fs::write(&temp_path, data)?;

    persist(&mut temp_path, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        for data in ["old", "new"] {
            write(&path, data).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), data);
        }

        // a directory cannot be replaced, and the temporary file is removed
        let occupied = dir.path().join("dir");
        std::fs::create_dir(&occupied).unwrap();
        std::fs::write(occupied.join("b.txt"), "b").unwrap();
        write(&occupied, "data").unwrap_err();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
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
}
