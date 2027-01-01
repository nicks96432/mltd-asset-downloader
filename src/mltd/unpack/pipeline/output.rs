//! Writes the unpacked files.

use std::ffi::OsStr;
use std::io::Result;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use ahash::RandomState;

use crate::util::{HashMap, persist, temp_file_for};

/// The files that were written in one run.
///
/// The original path of an asset is not always unique. For example, two bundles can have different
/// textures with the same name for the same directory. If that occurs, the name of the source is
/// added to the names of all these files, so that no file is lost. The names do not depend on the
/// order in which the bundles are unpacked, unless two bundles have the same name.
#[derive(Default)]
pub(super) struct Outputs {
    hasher: RandomState,
    files: Mutex<HashMap<String, Output>>,
}

struct Output {
    /// Path of the file, whose case can be different from the other paths with the same key.
    path: PathBuf,

    /// Hash of the content.
    hash: u64,

    /// Names of the sources that have this content.
    sources: Vec<String>,

    /// Whether the sources have different contents. If so, there is no file at this path.
    conflict: bool,
}

/// Paths are compared without case, because some file systems ignore it.
fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// Adds `suffix` to the file name of `path`, before the extensions.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let is_bytes = path.extension() == Some(OsStr::new("bytes"));
    let (base, bytes) =
        if is_bytes { (path.with_extension(""), ".bytes") } else { (path.to_owned(), "") };

    let stem = base.file_stem().unwrap_or_default().to_string_lossy();
    let extension =
        base.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();

    path.with_file_name(format!("{stem}_{suffix}{extension}{bytes}"))
}

/// Gets the path for the content with `hash` from `source`, if other sources have different
/// contents for `path`.
fn source_path(files: &HashMap<String, Output>, path: &Path, source: &str, hash: u64) -> PathBuf {
    // one source can also have different contents for the same path
    let mut source_path = with_suffix(path, source);
    let mut index = 1;
    while files.get(&key(&source_path)).is_some_and(|f| f.conflict || f.hash != hash) {
        index += 1;
        source_path = with_suffix(path, &format!("{source}_{index}"));
    }

    source_path
}

impl Outputs {
    /// Writes `data` from `source` to `path`.
    ///
    /// The file is complete when it appears at its path, and it replaces the file from an earlier
    /// run.
    pub(super) fn write(&self, path: &Path, source: &str, data: &[u8]) -> Result<()> {
        let hash = self.hasher.hash_one(data);
        let temp_path = temp_file_for(path, ".part")?;
        std::fs::write(&temp_path, data)?;

        let new_output = |path: &Path| Output {
            path: path.to_owned(),
            hash,
            sources: vec![source.to_owned()],
            conflict: false,
        };

        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(output) = files.get_mut(&key(path)) else {
            persist(temp_path, path)?;
            files.insert(key(path), new_output(path));

            return Ok(());
        };

        if !output.conflict && output.hash == hash {
            output.sources.push(source.to_owned());
            return Ok(());
        }

        let mut old_file = None;
        if !output.conflict {
            // gives the names of the sources to the file that was written first
            output.conflict = true;
            let old_hash = output.hash;
            let written_path = output.path.clone();
            for old_source in std::mem::take(&mut output.sources) {
                let old_path = source_path(&files, path, &old_source, old_hash);
                std::fs::copy(&written_path, &old_path)?;
                files.insert(
                    key(&old_path),
                    Output {
                        path: old_path,
                        hash: old_hash,
                        sources: vec![old_source],
                        conflict: false,
                    },
                );
            }
            old_file = Some(written_path);
        }

        let new_path = source_path(&files, path, source, hash);
        tracing::warn!(
            path = %path.display(),
            output_path = %new_path.display(),
            "different assets have the same path, adding the name of the bundle"
        );
        persist(temp_path, &new_path)?;
        files.insert(key(&new_path), new_output(&new_path));

        // this file has copies now, so nothing is lost if another program does not let it go
        if let Some(old_file) = old_file
            && let Err(e) = std::fs::remove_file(&old_file)
        {
            tracing::warn!(path = %old_file.display(), error = ?e, "cannot remove the file");
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// Writes `files`, which are `(source, data)`, to the same path, and returns the results.
    fn write_all(files: &[(&str, &str)]) -> BTreeMap<String, String> {
        let dir = tempfile::tempdir().unwrap();
        let outputs = Outputs::default();
        for (source, data) in files {
            outputs.write(&dir.path().join("a.png"), source, data.as_bytes()).unwrap();
        }

        std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap())
            .map(|entry| {
                let data = std::fs::read_to_string(entry.path()).unwrap();
                (entry.file_name().into_string().unwrap(), data)
            })
            .collect()
    }

    fn expected(files: &[(&str, &str)]) -> BTreeMap<String, String> {
        files.iter().map(|&(name, data)| (name.to_owned(), data.to_owned())).collect()
    }

    #[test]
    fn test_same_content() {
        assert_eq!(write_all(&[("x", "1"), ("y", "1")]), expected(&[("a.png", "1")]));
    }

    #[test]
    fn test_different_content_in_any_order() {
        let files = [("x", "1"), ("y", "2"), ("z", "1")];
        let expected = expected(&[("a_x.png", "1"), ("a_y.png", "2"), ("a_z.png", "1")]);

        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            assert_eq!(write_all(&order.map(|i| files[i])), expected);
        }
    }

    #[test]
    fn test_different_content_in_one_source() {
        let expected = expected(&[("a_x.png", "1"), ("a_x_2.png", "2"), ("a_y.png", "3")]);

        assert_eq!(write_all(&[("x", "1"), ("x", "2"), ("y", "3")]), expected);
        assert_eq!(write_all(&[("x", "1"), ("y", "3"), ("x", "2")]), expected);
        assert_eq!(write_all(&[("y", "3"), ("x", "1"), ("x", "2")]), expected);
    }

    #[test]
    fn test_different_case() {
        let dir = tempfile::tempdir().unwrap();
        let outputs = Outputs::default();
        outputs.write(&dir.path().join("A.png"), "x", b"1").unwrap();
        outputs.write(&dir.path().join("a.png"), "y", b"2").unwrap();

        let read = |name: &str| std::fs::read(dir.path().join(name)).unwrap();
        assert_eq!((read("a_x.png"), read("a_y.png")), (b"1".to_vec(), b"2".to_vec()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn test_replaces_file_of_earlier_run() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        for data in ["1", "2"] {
            Outputs::default().write(&path, "x", data.as_bytes()).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), data);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn test_with_suffix() {
        for (path, expected) in [
            ("a/b_0.png", "a/b_0_x.png"),
            ("a/b.gtx.bytes", "a/b_x.gtx.bytes"),
            ("a/b.c.json", "a/b.c_x.json"),
            ("a/b", "a/b_x"),
        ] {
            assert_eq!(with_suffix(Path::new(path), "x"), Path::new(expected));
        }
    }
}
