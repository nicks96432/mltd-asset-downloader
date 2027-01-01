//! Writes the unpacked files.

use std::collections::hash_map::Entry;
use std::io::Result;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ahash::RandomState;

use super::lock;
use super::text::strip_bytes;
use crate::util::{HashMap, persist, temp_file_for};

/// Maximum length of a file name in bytes.
///
/// Most file systems accept 255 bytes or characters in a file name.
const MAX_FILE_NAME_LEN: usize = 255;

/// Maximum length in bytes of the bundle name that is added to a file name.
const MAX_BUNDLE_NAME_LEN: usize = 100;

/// Maximum number of file names to try if the files cannot be written.
const MAX_ATTEMPTS: usize = 3;

/// The files that were written in one run.
///
/// The original path of an asset is not always unique. For example, two bundles can have different
/// textures with the same name for the same directory. If that occurs, the name of the bundle is
/// added to the names of all these files, so that no file is lost.
///
/// The names depend on the order in which the bundles are unpacked only if a name with the name of
/// the bundle is also in use, for example because two bundles have the same name.
#[derive(Default)]
pub(super) struct Outputs {
    hasher: RandomState,
    files: Mutex<Files>,
}

/// The outputs by the [`key`] of their paths.
///
/// Paths are compared without case, because some file systems ignore it.
type Files = HashMap<String, Output>;

/// The output for one path.
enum Output {
    /// All the assets for the path have the same content.
    Written {
        /// Path of the file. This is a different path if the file could not be written to the
        /// path of the assets.
        path: PathBuf,

        /// Hash of the content.
        hash: u64,

        /// Bundle names that have this content.
        bundles: Vec<String>,
    },

    /// The assets for the path have different contents, and their files have other names.
    Conflict,
}

fn key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

fn truncate(name: &str, max_len: usize) -> &str {
    &name[..name.floor_char_boundary(max_len)]
}

/// Adds the name of the bundle to the file name of `path`, before the extensions.
///
/// `index` is also added if it is not 1. Long names are cut.
fn with_bundle_name(path: &Path, bundle: &str, index: usize) -> PathBuf {
    let base = strip_bytes(path);
    let bytes = if base == path { "" } else { ".bytes" };

    let stem = base.file_stem().unwrap_or_default().to_string_lossy();
    let extension =
        base.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let index = if index == 1 { String::new() } else { format!("_{index}") };

    let suffix = format!("_{}{index}{extension}{bytes}", truncate(bundle, MAX_BUNDLE_NAME_LEN));
    let stem = truncate(&stem, MAX_FILE_NAME_LEN.saturating_sub(suffix.len()));

    path.with_file_name(format!("{stem}{suffix}"))
}

/// Writes the content with `hash` to `path` with the name of the bundle, and returns the new path.
///
/// `write` writes the content to the given path. It is not called if a file already has the
/// content. If it fails, for example because another program keeps the file open, the next name is
/// tried.
fn write_with_bundle_name(
    files: &mut Files,
    path: &Path,
    bundle: &str,
    hash: u64,
    mut write: impl FnMut(&Path) -> Result<()>,
) -> Result<PathBuf> {
    let mut attempts = 0;
    let mut index = 0;
    loop {
        index += 1;
        let new_path = with_bundle_name(path, bundle, index);

        match files.entry(key(&new_path)) {
            Entry::Occupied(mut entry) => {
                if let Output::Written { path, hash: written_hash, bundles } = entry.get_mut()
                    && *written_hash == hash
                {
                    bundles.push(bundle.to_owned());
                    return Ok(path.clone());
                }
            }
            Entry::Vacant(entry) => match write(&new_path) {
                Ok(()) => {
                    let bundles = vec![bundle.to_owned()];
                    entry.insert(Output::Written { path: new_path.clone(), hash, bundles });
                    return Ok(new_path);
                }
                Err(e) => {
                    attempts += 1;
                    if attempts == MAX_ATTEMPTS {
                        return Err(e);
                    }
                    tracing::warn!(path = %new_path.display(), error = ?e, "cannot write the file, trying another name");
                }
            },
        }
    }
}

/// Copies a file. The new file is complete when it appears at its path.
fn copy(from: &Path, to: &Path) -> Result<()> {
    let mut temp_path = temp_file_for(to, ".part")?;
    std::fs::copy(from, &temp_path)?;

    persist(&mut temp_path, to)
}

impl Outputs {
    /// Gets the writer for the files of `bundle`.
    pub(super) const fn for_bundle<'a>(&'a self, bundle: &'a str) -> BundleOutputs<'a> {
        BundleOutputs { outputs: self, bundle }
    }
}

/// Writes the files of one bundle.
#[derive(Clone, Copy)]
pub(super) struct BundleOutputs<'a> {
    outputs: &'a Outputs,

    /// Name of the bundle.
    bundle: &'a str,
}

impl BundleOutputs<'_> {
    /// Writes `data` to `path`, or to `path` with the name of the bundle if another asset has
    /// different data for `path`.
    ///
    /// The file is complete when it appears at its path, and it replaces the file from an earlier
    /// run. If that file cannot be replaced, the name of the bundle is also added.
    pub(super) fn write(self, path: &Path, data: &[u8]) -> Result<()> {
        let Self { outputs, bundle } = self;

        let hash = outputs.hasher.hash_one(data);
        let mut temp_path = temp_file_for(path, ".part")?;
        std::fs::write(&temp_path, data)?;

        let mut files = lock(&outputs.files);
        let old_output = match files.get_mut(&key(path)) {
            None => {
                let written_path = match persist(&mut temp_path, path) {
                    Ok(()) => path.to_owned(),
                    Err(e) => {
                        tracing::warn!(path = %path.display(), error = ?e, "cannot write the file, adding the name of the bundle");
                        write_with_bundle_name(&mut files, path, bundle, hash, |new_path| {
                            persist(&mut temp_path, new_path)
                        })?
                    }
                };
                let bundles = vec![bundle.to_owned()];
                files.insert(key(path), Output::Written { path: written_path, hash, bundles });

                return Ok(());
            }
            Some(Output::Written { hash: written_hash, bundles, .. }) if *written_hash == hash => {
                bundles.push(bundle.to_owned());
                return Ok(());
            }
            Some(output) => std::mem::replace(output, Output::Conflict),
        };

        // adds the names of the bundles to the file that was written first
        let mut replaced_file = None;
        if let Output::Written { path: old_path, hash: old_hash, bundles } = old_output {
            let mut copied = true;
            for old_bundle in bundles {
                let result =
                    write_with_bundle_name(&mut files, path, &old_bundle, old_hash, |new_path| {
                        copy(&old_path, new_path)
                    });
                if let Err(e) = result {
                    tracing::warn!(path = %old_path.display(), error = ?e, "cannot copy the file, keeping its name");
                    copied = false;
                }
            }
            // the file already has the name of a bundle if it could not be written to `path`
            if copied && key(&old_path) == key(path) {
                replaced_file = Some(old_path);
            }
        }

        let new_path = write_with_bundle_name(&mut files, path, bundle, hash, |new_path| {
            persist(&mut temp_path, new_path)
        })?;
        tracing::warn!(
            path = %path.display(),
            output_path = %new_path.display(),
            "different assets have the same path, adding the name of the bundle"
        );

        // this file has copies now, so nothing is lost if another program keeps it open
        if let Some(replaced_file) = replaced_file
            && let Err(e) = std::fs::remove_file(&replaced_file)
        {
            tracing::warn!(path = %replaced_file.display(), error = ?e, "cannot remove the file");
        }

        Ok(())
    }

    /// Writes `data` to `path`, and replaces the file of another asset with the same path.
    ///
    /// Use this only if other files refer to the file by its name.
    pub(super) fn write_with_fixed_name(self, path: &Path, data: &[u8]) -> Result<()> {
        let Self { outputs, bundle } = self;

        let hash = outputs.hasher.hash_one(data);
        let bundles = vec![bundle.to_owned()];
        let output = Output::Written { path: path.to_owned(), hash, bundles };
        let old_output = lock(&outputs.files).insert(key(path), output);

        let replaces_other = old_output.is_some_and(
            |old| !matches!(old, Output::Written { hash: old_hash, .. } if old_hash == hash),
        );
        if replaces_other {
            tracing::warn!(path = %path.display(), "different assets have the same path, replacing the file");
        }

        std::fs::write(path, data)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// Names and contents of the files in `dir`.
    fn read_all(dir: &Path) -> BTreeMap<String, String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap())
            .map(|entry| {
                let data = std::fs::read_to_string(entry.path()).unwrap();
                (entry.file_name().into_string().unwrap(), data)
            })
            .collect()
    }

    /// Writes `files`, which are `(bundle, data)`, to the same path, and returns the results.
    fn write_all(files: &[(&str, &str)]) -> BTreeMap<String, String> {
        let dir = tempfile::tempdir().unwrap();
        let outputs = Outputs::default();
        for (bundle, data) in files {
            let path = dir.path().join("a.png");
            outputs.for_bundle(bundle).write(&path, data.as_bytes()).unwrap();
        }

        read_all(dir.path())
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
    fn test_different_content_in_one_bundle() {
        let expected = expected(&[("a_x.png", "1"), ("a_x_2.png", "2"), ("a_y.png", "3")]);

        assert_eq!(write_all(&[("x", "1"), ("x", "2"), ("y", "3")]), expected);
        assert_eq!(write_all(&[("x", "1"), ("y", "3"), ("x", "2")]), expected);
        assert_eq!(write_all(&[("y", "3"), ("x", "1"), ("x", "2")]), expected);
    }

    #[test]
    fn test_different_case() {
        let dir = tempfile::tempdir().unwrap();
        let outputs = Outputs::default();
        outputs.for_bundle("x").write(&dir.path().join("A.png"), b"1").unwrap();
        outputs.for_bundle("y").write(&dir.path().join("a.png"), b"2").unwrap();

        assert_eq!(read_all(dir.path()), expected(&[("a_x.png", "1"), ("a_y.png", "2")]));
    }

    #[test]
    fn test_added_name_is_path_of_other_asset() {
        // the content of each asset is unique, so no content can be lost
        let files = [("x", "a.png", "1"), ("y", "a.png", "2"), ("w", "a_x.png", "3")];

        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let dir = tempfile::tempdir().unwrap();
            let outputs = Outputs::default();
            for (bundle, name, data) in order.map(|i| files[i]) {
                outputs.for_bundle(bundle).write(&dir.path().join(name), data.as_bytes()).unwrap();
            }

            let mut contents: Vec<_> = read_all(dir.path()).into_values().collect();
            contents.sort();
            assert_eq!(contents, ["1", "2", "3"], "{order:?}");
        }
    }

    #[test]
    fn test_long_file_names() {
        let dir = tempfile::tempdir().unwrap();
        let outputs = Outputs::default();
        let path = dir.path().join(format!("{}.png", "a".repeat(251)));
        let bundle = "b".repeat(240);
        for (bundle, data) in [(bundle.as_str(), "1"), (&bundle, "2"), ("y", "3")] {
            outputs.for_bundle(bundle).write(&path, data.as_bytes()).unwrap();
        }

        let files = read_all(dir.path());
        assert!(files.keys().all(|name| name.len() == MAX_FILE_NAME_LEN), "{files:?}");
        assert_eq!(files.len(), 3);
    }

    #[test]
    fn test_replaces_file_of_earlier_run() {
        let dir = tempfile::tempdir().unwrap();
        for data in ["1", "2"] {
            let outputs = Outputs::default();
            let path = dir.path().join("a.png");
            outputs.for_bundle("x").write(&path, data.as_bytes()).unwrap();
            assert_eq!(read_all(dir.path()), expected(&[("a.png", data)]));
        }
    }

    #[test]
    fn test_fixed_name() {
        let dir = tempfile::tempdir().unwrap();
        let outputs = Outputs::default();
        for (bundle, data) in [("x", "1"), ("y", "2")] {
            let path = dir.path().join("a.acb");
            outputs.for_bundle(bundle).write_with_fixed_name(&path, data.as_bytes()).unwrap();
            assert_eq!(read_all(dir.path()), expected(&[("a.acb", data)]));
        }
    }

    /// Writes to `a.png` from the bundles `x`, `y` and `z` while another program keeps the file
    /// `name` of an earlier run open.
    #[cfg(windows)]
    fn write_all_with_open_file(name: &str) -> BTreeMap<String, String> {
        use std::os::windows::fs::OpenOptionsExt;

        const FILE_SHARE_READ: u32 = 1;

        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(name), "old").unwrap();
        let _file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(dir.path().join(name))
            .unwrap();

        let outputs = Outputs::default();
        for (bundle, data) in [("x", "1"), ("y", "2"), ("z", "1")] {
            let path = dir.path().join("a.png");
            outputs.for_bundle(bundle).write(&path, data.as_bytes()).unwrap();
        }

        read_all(dir.path())
    }

    #[test]
    #[cfg(windows)]
    fn test_open_files() {
        for (name, files) in [
            (
                "a.png",
                [("a.png", "old"), ("a_x.png", "1"), ("a_y.png", "2"), ("a_z.png", "1")],
            ),
            (
                "a_x.png",
                [("a_x.png", "old"), ("a_x_2.png", "1"), ("a_y.png", "2"), ("a_z.png", "1")],
            ),
            (
                "a_y.png",
                [("a_x.png", "1"), ("a_y.png", "old"), ("a_y_2.png", "2"), ("a_z.png", "1")],
            ),
        ] {
            assert_eq!(write_all_with_open_file(name), expected(&files), "{name}");
        }
    }

    #[test]
    fn test_with_bundle_name() {
        for (path, index, expected) in [
            ("a/b_0.png", 1, "a/b_0_x.png"),
            ("a/b_0.png", 2, "a/b_0_x_2.png"),
            ("a/b.gtx.bytes", 1, "a/b_x.gtx.bytes"),
            ("a/b.c.json", 1, "a/b.c_x.json"),
            ("a/b", 1, "a/b_x"),
        ] {
            assert_eq!(with_bundle_name(Path::new(path), "x", index), Path::new(expected));
        }
    }
}
