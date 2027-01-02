//! Helpers that the crates of the MLTD tools share.
//!
//! - [`sanitize_file_name`] and [`sanitize_path`] make names from the assets safe for file systems
//! - [`safe_join`] joins a relative path to a base directory without escaping it
//! - with the `fs` feature, [`fs`] writes files through temporary files

#[cfg(feature = "fs")]
pub mod fs;

use std::borrow::Cow;
use std::path::{Component, Path, PathBuf};

/// Replaces the characters and reserved names of `name` that are not allowed in a file name.
///
/// Windows rules are always applied so output names stay safe across platforms.
///
/// # Example
///
/// ```
/// use mltd_util::sanitize_file_name;
///
/// assert_eq!(sanitize_file_name("song_bgm"), "song_bgm");
/// assert_eq!(sanitize_file_name("../..\\C:x\0"), ".._.._C_x_");
/// assert_eq!(sanitize_file_name("CON.png"), "_");
/// ```
#[must_use]
pub fn sanitize_file_name(name: &str) -> Cow<'_, str> {
    sanitize_filename::sanitize_with_options(
        name,
        sanitize_filename::Options { windows: true, truncate: true, replacement: "_" },
    )
}

/// Makes a path read from an asset safe to join with the output directory.
///
/// # Example
///
/// ```
/// use mltd_util::sanitize_path;
///
/// assert_eq!(sanitize_path("assets/a/b.png"), "assets/a/b.png");
/// assert_eq!(sanitize_path("assets/../../x"), "assets/x");
/// assert_eq!(sanitize_path("C:\\x/./y?z"), "C_/x/y_z");
/// ```
#[must_use]
pub fn sanitize_path(path: &str) -> String {
    path.split(['/', '\\'])
        .filter(|part| !matches!(*part, "" | "." | ".."))
        .map(sanitize_file_name)
        .collect::<Vec<_>>()
        .join("/")
}

/// Joins a relative `path` read from a manifest or an asset bundle to `base`, returning `None` if
/// it would escape `base` (absolute path, `..`, or `:` in a component on Windows).
///
/// # Example
///
/// ```
/// use std::path::Path;
///
/// use mltd_util::safe_join;
///
/// assert_eq!(
///     safe_join(Path::new("out"), "assets/imas/a.png"),
///     Some("out/assets/imas/a.png".into())
/// );
/// assert_eq!(safe_join(Path::new("out"), "../a.png"), None);
/// ```
#[must_use]
pub fn safe_join(base: &Path, path: &str) -> Option<PathBuf> {
    let mut joined = base.to_path_buf();
    for component in Path::new(path).components() {
        match component {
            Component::Normal(part)
                if !(cfg!(windows) && part.as_encoded_bytes().contains(&b':')) =>
            {
                joined.push(part);
            }
            Component::CurDir => (),
            _ => return None,
        }
    }

    Some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_file_name() {
        assert_eq!(sanitize_file_name("song_bgm"), "song_bgm");
        assert_eq!(sanitize_file_name("../..\\C:x\0"), ".._.._C_x_");
        assert_eq!(sanitize_file_name("CON"), "_");
        assert_eq!(sanitize_file_name("nul.png"), "_");
        assert_eq!(sanitize_file_name("COM\u{00b9}.txt"), "_");
        assert_eq!(sanitize_file_name("foo. "), "foo_");
        assert_eq!(sanitize_file_name("."), "_");
        assert_eq!(sanitize_file_name(".."), "_");
        assert_eq!(sanitize_file_name("..."), "_");
        assert_eq!(sanitize_file_name(""), "");

        let long = "a".repeat(300);
        let sanitized = sanitize_file_name(&long);
        assert_eq!(sanitized.len(), 255);
        assert!(sanitized.chars().all(|c| c == 'a'));
    }

    #[test]
    fn test_sanitize_path() {
        assert_eq!(sanitize_path("assets/a/b.png"), "assets/a/b.png");
        assert_eq!(sanitize_path("assets/../../x"), "assets/x");
        assert_eq!(sanitize_path("C:\\x/./y?z"), "C_/x/y_z");
        assert_eq!(sanitize_path("assets/CON/a.png"), "assets/_/a.png");
        assert_eq!(sanitize_path("assets/dir./file. "), "assets/dir_/file_");
    }

    #[test]
    fn test_safe_join() {
        let base = Path::new("out");

        assert_eq!(safe_join(base, "a/./b.png"), Some(PathBuf::from("out/a/b.png")));
        assert_eq!(safe_join(base, "../x"), None);
        assert_eq!(safe_join(base, "a/../../x"), None);
        assert_eq!(safe_join(base, "/etc/passwd"), None);
    }

    #[test]
    #[cfg(windows)]
    fn test_safe_join_drive() {
        for path in ["C:/a", "x/C:/a", "x/D:a", "./C:/a", "x/a:b", "x/file:stream"] {
            assert_eq!(safe_join(Path::new("out"), path), None, "{path}");
        }
    }
}
