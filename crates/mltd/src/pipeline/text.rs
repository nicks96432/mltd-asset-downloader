//! Unpacks `TextAssets`.

use std::path::{Path, PathBuf};

use mltd_decode::text::decrypt_text;
use mltd_decode::{AssetKind, asset_kind, strip_bytes};
use mltd_unity::{Bundle, Object};

use super::output::BundleOutputs;
use crate::error::{Repr, Result};

/// Writes a [`Class::TextAsset`](mltd_unity::Class::TextAsset) to `output_path` in `outputs`,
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
            tracing::info!(output = %stripped_path.display(), "decrypting text");
            (stripped_path, decrypt_data(&data)?)
        }
        Some(AssetKind::EncryptedText) => {
            tracing::info!(output = %output_path.display(), "unpacking encrypted text");
            (output_path.to_path_buf(), data)
        }
        Some(AssetKind::Audio) | None => {
            tracing::info!(output = %stripped_path.display(), "unpacking text");
            (stripped_path, data)
        }
    };

    let io_error = |e| Repr::io("write text", Some(&output_path), e);
    if kind == Some(AssetKind::Audio) {
        // the name must not change, because an `.acb` file and its `.awb` file have the same name
        outputs.write_with_fixed_name(&output_path, &data).map_err(io_error)?;
        tracing::debug!(output = %output_path.display(), "found audio file to decode later");

        return Ok(Some(output_path));
    }
    outputs.write(&output_path, &data).map_err(io_error)?;

    Ok(None)
}

fn decrypt_data(data: &[u8]) -> Result<Vec<u8>> {
    let decrypted = decrypt_text(data)?;
    tracing::trace!(decrypted = %String::from_utf8_lossy(&decrypted));

    Ok(decrypted)
}
