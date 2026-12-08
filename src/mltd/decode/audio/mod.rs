//! Decodes the audio files unpacked from the assets.

pub mod encoder;

use std::ffi::OsStr;
use std::path::Path;

use ahash::HashMapExt;
use rayon::iter::{IntoParallelIterator, ParallelIterator};

use self::encoder::{AudioDecodeError, Encoder, EncoderOutputOptions};
use crate::error::{Repr, Result};
use crate::util::HashMap;

/// Options of the audio output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOptions {
    /// `FFmpeg` codec format, i.e. the extension of the output files.
    pub format: String,

    /// `FFmpeg` codec name.
    pub codec: String,

    /// Encoder bit rate in bits per second, or `None` for the codec default.
    pub bit_rate: Option<usize>,

    /// `FFmpeg` codec and format options.
    pub ffmpeg_args: Vec<(String, String)>,
}

impl Default for AudioOptions {
    fn default() -> Self {
        Self {
            format: "wav".to_owned(),
            codec: "pcm_s16le".to_owned(),
            bit_rate: Some(320_000),
            ffmpeg_args: Vec::new(),
        }
    }
}

/// Decodes all the subsongs of the audio file `path` into `output_dir`.
///
/// The decoded files are named after `path`.
///
/// # Errors
///
/// This function fails if the file cannot be opened, or any of the subsongs cannot be decoded.
///
/// # Example
///
/// ```no_run
/// use std::path::Path;
///
/// use mltd::decode::audio::{AudioOptions, decode};
///
/// decode(Path::new("test.acb"), Path::new("output"), &AudioOptions::default()).unwrap();
/// ```
pub fn decode(path: &Path, output_dir: &Path, options: &AudioOptions) -> Result<()> {
    let unsafe_path = || Repr::UnsafePath(path.display().to_string());
    let prefix = path.file_stem().and_then(OsStr::to_str).ok_or_else(unsafe_path)?;
    tracing::info!(output_path = %output_dir.display(), "extracting audio");

    let mut sf = vgmstream::StreamFile::open(path).map_err(AudioDecodeError::from)?;
    let mut vgmstream = vgmstream::VgmStream::new().map_err(AudioDecodeError::from)?;
    vgmstream.open(&mut sf, 0).map_err(AudioDecodeError::from)?;
    let subsongs = vgmstream.format().map_err(AudioDecodeError::from)?.subsong_count;
    let subsongs = usize::try_from(subsongs).unwrap_or_default();
    tracing::debug!(output_path = %output_dir.display(), subsongs);

    let duplicated = duplicated_stream_names(&mut sf, subsongs)?;

    let results: Vec<Result<()>> = (0..subsongs)
        .into_par_iter()
        .map(|i| -> Result<()> {
            let mut ffmpeg_options = ffmpeg_next::Dictionary::new();
            for (key, value) in &options.ffmpeg_args {
                ffmpeg_options.set(key, value);
            }

            let output_options = EncoderOutputOptions {
                prefix,
                codec: &options.codec,
                format: &options.format,
                append_index: duplicated[i],
                bit_rate: options.bit_rate,
                ffmpeg_options: Some(ffmpeg_options),
            };

            Encoder::open(path, i, output_dir, &output_options)?.encode()
        })
        .collect();

    let mut first_error = None;
    for result in results {
        if let Err(e) = result {
            tracing::warn!(input_path = %path.display(), error = ?e, "failed to extract audio");
            first_error.get_or_insert(e);
        }
    }

    if let Some(e) = first_error {
        return Err(e);
    }

    Ok(())
}

/// Finds the subsongs whose stream name is not empty and is also used by another subsong.
///
/// Returns one flag for each subsong.
fn duplicated_stream_names(sf: &mut vgmstream::StreamFile, subsongs: usize) -> Result<Vec<bool>> {
    let mut names = Vec::with_capacity(subsongs);
    for i in 0..subsongs {
        let mut vgmstream = vgmstream::VgmStream::new().map_err(AudioDecodeError::from)?;
        vgmstream.open(sf, i).map_err(AudioDecodeError::from)?;
        names.push(vgmstream.format().map_err(AudioDecodeError::from)?.stream_name);
    }

    let duplicated = find_duplicated(&names);
    if duplicated.contains(&true) {
        tracing::warn!(?names, "some subsongs have the same stream name, adding subsong index");
    }

    Ok(duplicated)
}

/// Returns `true` for each name that is not empty and appears more than once.
fn find_duplicated(names: &[String]) -> Vec<bool> {
    let mut counts = HashMap::<&str, usize>::new();
    for name in names {
        *counts.entry(name.as_str()).or_default() += 1;
    }

    names.iter().map(|name| !name.is_empty() && counts[name.as_str()] > 1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_find_duplicated() {
        let names = ["bgm", "se", "bgm", "", ""].map(String::from);
        assert_eq!(find_duplicated(&names), [true, false, true, false, false]);
        assert_eq!(find_duplicated(&[]), Vec::<bool>::new());
    }
}
