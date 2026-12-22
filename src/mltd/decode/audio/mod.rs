//! Decodes the audio files unpacked from the assets.

pub mod encoder;

use std::ffi::OsStr;
use std::path::Path;

use ahash::HashMapExt;
use rayon::iter::{IndexedParallelIterator, IntoParallelIterator, ParallelIterator};
use vgmstream::{Config, Format, SampleFormat, StreamFile, VgmStream};

use self::encoder::{AudioDecodeError, Encoder, EncoderOutputOptions};
use crate::error::{Repr, Result};
use crate::util::{HashMap, sanitize_file_name};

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

    let mut sf = StreamFile::open(path).map_err(AudioDecodeError::from)?;
    let (_, format) = open_subsong(&mut sf, 0)?;
    let subsongs = subsong_count(&format);
    tracing::debug!(output_path = %output_dir.display(), subsongs);

    let duplicated = duplicated_stream_names(path, subsongs)?;

    let results: Vec<Result<()>> = duplicated
        .into_par_iter()
        .enumerate()
        .map(|(i, append_index)| -> Result<()> {
            let mut ffmpeg_options = ffmpeg_next::Dictionary::new();
            for (key, value) in &options.ffmpeg_args {
                ffmpeg_options.set(key, value);
            }

            let output_options = EncoderOutputOptions {
                prefix,
                codec: &options.codec,
                format: &options.format,
                append_index,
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

/// Finds the subsongs whose file name from the stream name is also used by another subsong.
///
/// Returns one flag for each subsong. The flag is `false` if the stream name is empty.
fn duplicated_stream_names(path: &Path, subsongs: usize) -> Result<Vec<bool>> {
    if subsongs == 1 {
        return Ok(vec![false]);
    }

    let names = (1..=subsongs)
        .into_par_iter()
        .map(|subsong| {
            let mut sf = StreamFile::open(path).map_err(AudioDecodeError::from)?;
            let (_, format) = open_subsong(&mut sf, subsong)?;

            Ok(sanitize_file_name(&format.stream_name))
        })
        .collect::<Result<Vec<_>>>()?;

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
    use assert_fs::TempDir;

    use super::*;

    fn wav(bits: u16, data: &[u8]) -> Vec<u8> {
        let block = bits / 8;
        let data_len = u32::try_from(data.len()).unwrap();

        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + data_len).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16_u32.to_le_bytes());
        wav.extend([1_u16, 1].map(u16::to_le_bytes).as_flattened());
        wav.extend([8000, 8000 * u32::from(block)].map(u32::to_le_bytes).as_flattened());
        wav.extend([block, bits].map(u16::to_le_bytes).as_flattened());
        wav.extend(b"data");
        wav.extend(data_len.to_le_bytes());
        wav.extend(data);
        wav
    }

    fn awb(subsongs: u16) -> Vec<u8> {
        const ALIGN: usize = 0x20;

        let acb =
            std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/test_acb.acb")).unwrap();
        let start = acb.windows(4).position(|w| w == b"AFS2").unwrap();
        // the header has one 2-byte ID and two offsets
        let offset_size = usize::from(acb[start + 5]);
        let offset = |i: usize| {
            let at = start + 0x12 + i * offset_size;
            let mut bytes = [0; 4];
            bytes[..offset_size].copy_from_slice(&acb[at..at + offset_size]);
            u32::from_le_bytes(bytes) as usize
        };
        let hca = &acb[start + offset(0).next_multiple_of(ALIGN)..start + offset(1)];

        let count = usize::from(subsongs);
        let mut awb = b"AFS2\x01\x04\x02\x00".to_vec();
        awb.extend(u32::from(subsongs).to_le_bytes());
        awb.extend([0x20, 0, 0, 0]);
        awb.extend((0..subsongs).flat_map(u16::to_le_bytes));
        let first = (awb.len() + (count + 1) * 4).next_multiple_of(ALIGN);
        let size = hca.len().next_multiple_of(ALIGN);
        for i in 0..=count {
            awb.extend(u32::try_from(first + i * size).unwrap().to_le_bytes());
        }
        for i in 0..count {
            awb.resize(first + i * size, 0);
            awb.extend(hca);
        }
        awb.resize(first + count * size, 0);
        awb
    }

    fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn test_decode_all_subsongs() {
        let dir = TempDir::new().unwrap();
        let input = dir.path().join("test.awb");
        std::fs::write(&input, awb(3)).unwrap();
        let output = dir.path().join("output");
        std::fs::create_dir(&output).unwrap();

        decode(&input, &output, &AudioOptions::default()).unwrap();
        assert_eq!(file_names(&output), ["test_1.wav", "test_2.wav", "test_3.wav"]);
    }

    #[test]
    fn test_decode_pcm24_without_subsongs() {
        let dir = TempDir::new().unwrap();
        let input = dir.path().join("test.wav");
        let samples = [0x12_3456_i32, -0x12_3456, 0x7f_ffff, -0x80_0000].repeat(1000);
        let data: Vec<_> = samples.iter().flat_map(|s| s.to_le_bytes()[..3].to_vec()).collect();
        std::fs::write(&input, wav(24, &data)).unwrap();
        let output = dir.path().join("output");
        std::fs::create_dir(&output).unwrap();

        let options = AudioOptions { codec: "pcm_s24le".to_owned(), ..Default::default() };
        decode(&input, &output, &options).unwrap();

        let result = std::fs::read(output.join("test_1.wav")).unwrap();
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
        let mut sf = StreamFile::from_bytes("test.wav", wav(16, &[0; 2000])).unwrap();
        assert!(open_subsong(&mut sf, 0).is_ok());
        assert!(open_subsong(&mut sf, 1).is_ok());
        assert!(open_subsong(&mut sf, 2).is_err());
    }

    #[test]
    fn test_find_duplicated() {
        let names = ["bgm", "se", "bgm", "", ""].map(String::from);
        assert_eq!(find_duplicated(&names), [true, false, true, false, false]);
        assert_eq!(find_duplicated(&[]), Vec::<bool>::new());
    }
}
