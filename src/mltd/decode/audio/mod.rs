//! Decodes the audio files unpacked from the assets.

mod acb;
pub mod encoder;
#[cfg(test)]
mod fixtures;

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::Path;

use ahash::HashMapExt;
use rayon::iter::{IndexedParallelIterator, IntoParallelIterator, ParallelIterator};
use vgmstream::{Config, Format, SampleFormat, StreamFile, VgmStream};

use self::encoder::{AudioDecodeError, Encoder, EncoderOutputOptions, output_name};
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

    let mut sf = StreamFile::open(path).map_err(AudioDecodeError::from)?;
    let format = match open_subsong(&mut sf, 0) {
        Ok((_, format)) => format,
        Err(_) if data_is_in_awb(path) => {
            tracing::debug!(
                input_path = %path.display(),
                "skipped, the audio is in the .awb file of the same name"
            );
            return Ok(());
        }
        Err(e) => return Err(e),
    };
    let subsongs = subsong_count(&format);
    tracing::debug!(output_path = %output_dir.display(), subsongs);

    let names = output_names(path, prefix, &format)?;
    let suffixes = output_suffixes(&names, &embedded_output_names(path, prefix));

    let results: Vec<Result<()>> = suffixes
        .into_par_iter()
        .enumerate()
        .map(|(i, suffix)| -> Result<()> {
            let mut ffmpeg_options = ffmpeg_next::Dictionary::new();
            for (key, value) in &options.ffmpeg_args {
                ffmpeg_options.set(key, value);
            }

            let output_options = EncoderOutputOptions {
                prefix,
                codec: &options.codec,
                format: &options.format,
                suffix: &suffix,
                bit_rate: options.bit_rate,
                ffmpeg_options: Some(ffmpeg_options),
            };

            // subsongs count from 1
            Encoder::open(path, i + 1, output_dir, &output_options)?.encode()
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

/// Checks if `path` is an `.acb` file without audio, and the `.awb` file of the same name is next
/// to it.
///
/// Returns `false` if the `.acb` file is damaged.
fn data_is_in_awb(path: &Path) -> bool {
    path.extension() == Some(OsStr::new("acb"))
        && path.with_extension("awb").is_file()
        && std::fs::read(path).is_ok_and(|data| acb::audio_size(&data) == Some(0))
}

/// Number of subsongs in the file of `format`.
///
/// Formats without subsongs report 0, and have one stream.
fn subsong_count(format: &Format) -> usize {
    usize::try_from(format.subsong_count).unwrap_or_default().max(1)
}

/// Opens `subsong` of `sf`, which counts from 1, or 0 for the first one.
fn open_subsong(sf: &mut StreamFile, subsong: usize) -> Result<(VgmStream, Format)> {
    let mut vgmstream = VgmStream::new().map_err(AudioDecodeError::from)?;

    // The format is only correct if there is a config when the stream is opened.
    let mut config = Config::default();
    vgmstream.setup(Some(&config));
    vgmstream.open(sf, subsong).map_err(AudioDecodeError::from)?;
    let mut format = vgmstream.format().map_err(AudioDecodeError::from)?;

    // FFmpeg has no packed 24-bit sample format
    if format.sample_format == SampleFormat::Pcm24 {
        config.force_sfmt = Some(SampleFormat::Pcm32);
        // vgmstream ignores a new config while a stream with a config is open
        vgmstream.close();
        vgmstream.setup(Some(&config));
        vgmstream.open(sf, subsong).map_err(AudioDecodeError::from)?;
        format = vgmstream.format().map_err(AudioDecodeError::from)?;
    }

    // vgmstream ignores the index if the format has no subsongs
    let count = subsong_count(&format);
    if subsong > count {
        return Err(Repr::OutOfRange(subsong, count).into());
    }

    Ok((vgmstream, format))
}

/// Gets the output names of the subsongs in the file `path`, whose first subsong has `format`.
fn output_names(path: &Path, prefix: &str, format: &Format) -> Result<Vec<String>> {
    let subsongs = subsong_count(format);
    if subsongs == 1 {
        return Ok(vec![output_name(prefix, &format.stream_name, 1)]);
    }

    (1..=subsongs)
        .into_par_iter()
        .map(|subsong| {
            let mut sf = StreamFile::open(path).map_err(AudioDecodeError::from)?;
            let (_, format) = open_subsong(&mut sf, subsong)?;

            Ok(output_name(prefix, &format.stream_name, subsong))
        })
        .collect()
}

/// Gets the output names of the subsongs in the `.acb` file next to the `.awb` file `path`.
///
/// Returns nothing if there is no such file, or if it cannot be decoded.
fn embedded_output_names(path: &Path, prefix: &str) -> Vec<String> {
    let acb_path = path.with_extension("acb");
    if path.extension() != Some(OsStr::new("awb")) || !acb_path.is_file() {
        return Vec::new();
    }

    let names = StreamFile::open(&acb_path)
        .map_err(|e| AudioDecodeError::from(e).into())
        .and_then(|mut sf| open_subsong(&mut sf, 0))
        .and_then(|(_, format)| output_names(&acb_path, prefix, &format));

    names.unwrap_or_default()
}

/// Gets the suffixes that make the output names of the subsongs unique.
///
/// `embedded_names` are the names from the `.acb` file, if `names` are from its `.awb` file.
fn output_suffixes(names: &[String], embedded_names: &[String]) -> Vec<String> {
    let mut suffixes = index_suffixes(names);

    let full_key = |name: &str, suffix: &str| format!("{name}{suffix}").to_lowercase();
    let embedded: HashSet<String> = std::iter::zip(embedded_names, index_suffixes(embedded_names))
        .map(|(n, s)| full_key(n, &s))
        .collect();
    let mut taken: HashSet<String> =
        std::iter::zip(names, &suffixes).map(|(n, s)| full_key(n, s)).collect();

    for (name, suffix) in std::iter::zip(names, &mut suffixes) {
        let key = full_key(name, suffix);
        if embedded.contains(&key) {
            taken.remove(&key);
            let mut n = 1;
            let candidate = loop {
                let cand =
                    if n == 1 { format!("{suffix}_awb") } else { format!("{suffix}_awb_{n}") };
                let cand_key = full_key(name, &cand);
                if !taken.contains(&cand_key) && !embedded.contains(&cand_key) {
                    taken.insert(cand_key);
                    break cand;
                }
                n += 1;
            };
            *suffix = candidate;
        }
    }

    if suffixes.iter().any(|suffix| !suffix.is_empty()) {
        tracing::warn!(?names, ?suffixes, "some subsongs have the same name, adding suffixes");
    }

    suffixes
}

/// Returns the subsong index as the suffix for each name that appears more than once, avoiding
/// collisions with other names in the same file.
fn index_suffixes(names: &[String]) -> Vec<String> {
    let mut counts = HashMap::<String, usize>::new();
    for name in names {
        *counts.entry(name.to_lowercase()).or_default() += 1;
    }

    let mut taken: HashSet<String> =
        counts.iter().filter(|(_, count)| **count == 1).map(|(name, _)| name.clone()).collect();

    names
        .iter()
        .zip(1..)
        .map(|(name, i)| {
            if counts[&name.to_lowercase()] <= 1 {
                return String::new();
            }

            let mut n = 1;
            loop {
                let suffix = if n == 1 { format!("_{i}") } else { format!("_{i}_{n}") };
                let key = format!("{name}{suffix}").to_lowercase();
                if taken.insert(key) {
                    return suffix;
                }
                n += 1;
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::fixtures::{TestDir, acb, awb, tone, wav};
    use super::*;

    #[test]
    fn test_decode_all_subsongs() {
        let dir = TestDir::new("test.awb");
        std::fs::write(&dir.input, awb(&[tone(220), tone(330), tone(440)])).unwrap();

        decode(&dir.input, &dir.output, &AudioOptions::default()).unwrap();
        assert_eq!(dir.output_names(), ["test_1.wav", "test_2.wav", "test_3.wav"]);
    }

    #[test]
    fn test_decode_acb_and_awb() {
        let dir = TestDir::new("test.acb");
        let awb_path = dir.input.with_extension("awb");
        std::fs::write(&dir.input, acb(&awb(&[tone(220)]))).unwrap();
        std::fs::write(&awb_path, awb(&[tone(330), tone(440)])).unwrap();

        // the first subsongs of the two files have the same name
        for path in [&dir.input, &awb_path] {
            decode(path, &dir.output, &AudioOptions::default()).unwrap();
        }
        assert_eq!(dir.output_names(), ["test_1.wav", "test_1_awb.wav", "test_2.wav"]);
    }

    #[test]
    fn test_decode_long_path() {
        let dir = TestDir::new(&format!("{0}/{0}/test.acb", "a".repeat(150)));
        std::fs::create_dir_all(dir.input.parent().unwrap()).unwrap();
        let awb_path = dir.input.with_extension("awb");
        std::fs::write(&dir.input, acb(&awb(&[tone(220)]))).unwrap();
        std::fs::write(&awb_path, awb(&[tone(330)])).unwrap();

        for path in [&dir.input, &awb_path] {
            decode(path, &dir.output, &AudioOptions::default()).unwrap();
        }
        assert_eq!(dir.output_names(), ["test_1.wav", "test_1_awb.wav"]);
    }

    #[test]
    fn test_decode_acb_without_audio() {
        let dir = TestDir::new("test.acb");
        std::fs::write(&dir.input, acb(&[])).unwrap();
        assert!(decode(&dir.input, &dir.output, &AudioOptions::default()).is_err());

        let awb_path = dir.input.with_extension("awb");
        std::fs::write(&awb_path, awb(&[tone(440)])).unwrap();
        decode(&dir.input, &dir.output, &AudioOptions::default()).unwrap();
        assert_eq!(dir.output_names(), Vec::<String>::new());

        decode(&awb_path, &dir.output, &AudioOptions::default()).unwrap();
        assert_eq!(dir.output_names(), ["test_1.wav"]);
    }

    #[test]
    fn test_decode_acb_with_damaged_audio() {
        let dir = TestDir::new("test.acb");
        std::fs::write(dir.input.with_extension("awb"), awb(&[tone(440)])).unwrap();

        // the .awb file does not hide the failure
        for data in [acb(&[0; 1234]), b"@UTF".to_vec()] {
            std::fs::write(&dir.input, data).unwrap();
            assert!(decode(&dir.input, &dir.output, &AudioOptions::default()).is_err());
        }
    }

    #[test]
    fn test_decode_pcm24_without_subsongs() {
        let dir = TestDir::new("test.wav");
        let samples = [0x12_3456_i32, -0x12_3456, 0x7f_ffff, -0x80_0000].repeat(1000);
        let data: Vec<_> = samples.iter().flat_map(|s| s.to_le_bytes()[..3].to_vec()).collect();
        std::fs::write(&dir.input, wav(1, 8000, 24, &data)).unwrap();

        let options = AudioOptions { codec: "pcm_s24le".to_owned(), ..Default::default() };
        decode(&dir.input, &dir.output, &options).unwrap();

        let result = std::fs::read(dir.output.join("test_1.wav")).unwrap();
        let result = &result[result.len() - data.len()..];
        // vgmstream converts the samples through f32, which has a small rounding error
        let sample = |b: &[u8; 3]| i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8;
        let max_diff = std::iter::zip(result.as_chunks().0, data.as_chunks().0)
            .map(|(a, b)| sample(a).abs_diff(sample(b)))
            .max();
        assert!(max_diff <= Some(1), "max difference {max_diff:?}");
    }

    #[test]
    fn test_open_subsong_out_of_range() {
        let mut sf = StreamFile::from_bytes("test.wav", wav(1, 8000, 16, &[0; 2000])).unwrap();
        assert!(open_subsong(&mut sf, 0).is_ok());
        assert!(open_subsong(&mut sf, 1).is_ok());
        assert!(open_subsong(&mut sf, 2).is_err());
    }

    #[test]
    fn test_output_suffixes() {
        let suffixes = |names: &[&str], embedded: &[&str]| {
            let to_strings =
                |names: &[&str]| -> Vec<_> { names.iter().map(|&name| name.to_owned()).collect() };
            output_suffixes(&to_strings(names), &to_strings(embedded))
        };

        assert_eq!(suffixes(&["bgm", "se"], &["voice"]), ["", ""]);
        assert_eq!(suffixes(&["bgm", "se", "BGM"], &[]), ["_1", "", "_3"]);
        assert_eq!(suffixes(&["bgm", "se"], &["Bgm"]), ["_awb", ""]);
        assert_eq!(suffixes(&["bgm", "bgm"], &["bgm", "bgm"]), ["_1_awb", "_2_awb"]);
        assert_eq!(suffixes(&["bgm"], &["bgm", "bgm"]), [""]);
        assert_eq!(suffixes(&["bgm", "bgm", "bgm_1"], &[]), ["_1_2", "_2", ""]);
        assert_eq!(suffixes(&["bgm", "bgm_awb"], &["bgm"]), ["_awb_2", ""]);
    }
}
