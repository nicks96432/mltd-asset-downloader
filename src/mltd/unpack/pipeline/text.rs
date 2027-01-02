//! Unpacks `TextAssets`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use super::output::BundleOutputs;
use crate::decode::{AssetKind, asset_kind};
use crate::error::{Repr, Result};
use crate::unity::{Bundle, Object};

/// Removes the `.bytes` extension that Unity adds.
pub(super) fn strip_bytes(path: &Path) -> PathBuf {
    if path.extension() == Some(OsStr::new("bytes")) {
        path.with_extension("")
    } else {
        path.to_path_buf()
    }
}

/// Writes a [`Class::TextAsset`](crate::unity::Class::TextAsset) to `output_path` in `outputs`,
/// removes `.bytes` extension, and decrypts it if it's encrypted and `decrypt` is `true`.
///
/// Encrypted text that is not decrypted is written as it is, and keeps the `.bytes` extension.
///
/// Returns the output path if it's an audio file.
pub(super) fn extract(
    bundle: &impl Bundle,
    object: &Object,
    output_path: &Path,
    decrypt: bool,
    outputs: BundleOutputs<'_>,
) -> Result<Option<PathBuf>> {
    let stripped_path = strip_bytes(output_path);
    let kind = asset_kind(&stripped_path);

    let data = bundle.text(object)?;
    let (output_path, data) = match kind {
        Some(AssetKind::EncryptedText) if decrypt => {
            tracing::info!(output_path = %stripped_path.display(), "decrypting text");
            (stripped_path, decrypt_data(&data)?)
        }
        Some(AssetKind::EncryptedText) => {
            tracing::info!(output_path = %output_path.display(), "unpacking encrypted text");
            (output_path.to_path_buf(), data)
        }
        Some(AssetKind::Audio) | None => {
            tracing::info!(output_path = %stripped_path.display(), "unpacking text");
            (stripped_path, data)
        }
    };

    let io_error = |e| Repr::io("write text", Some(&output_path), e);
    if kind == Some(AssetKind::Audio) {
        // the name must not change, because an `.acb` file and its `.awb` file have the same name
        outputs.write_with_fixed_name(&output_path, &data).map_err(io_error)?;
        tracing::debug!(path = %output_path.display(), "found audio file to decode later");

        return Ok(Some(output_path));
    }
    outputs.write(&output_path, &data).map_err(io_error)?;

    Ok(None)
}

#[cfg(feature = "decrypt-text")]
fn decrypt_data(data: &[u8]) -> Result<Vec<u8>> {
    let decrypted = crate::decode::text::decrypt_text(data)?;
    tracing::trace!(decrypted = %String::from_utf8_lossy(&decrypted));

    Ok(decrypted)
}

#[cfg(not(feature = "decrypt-text"))]
#[allow(clippy::unnecessary_wraps)]
fn decrypt_data(data: &[u8]) -> Result<Vec<u8>> {
    Ok(data.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_bytes() {
        for (path, expected) in [
            ("a/song.acb.bytes", "a/song.acb"),
            ("a/text.json", "a/text.json"),
            ("a/new_1.txt", "a/new_1.txt"),
            ("a/toc.asset", "a/toc.asset"),
            ("a/name", "a/name"),
        ] {
            assert_eq!(strip_bytes(Path::new(path)), Path::new(expected));
        }
    }
}
