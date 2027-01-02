//! Decodes audio in memory to PCM samples.

use std::sync::Arc;

use vgmstream::{Format, SampleFormat, StreamFile};

use super::{AudioDecodeError, open_subsong_as, subsong_count};
use crate::error::{Repr, Result};

/// A stream (subsong) of an audio file.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StreamInfo {
    /// Index of the subsong, which counts from 1.
    pub subsong: usize,

    /// Name of the stream, which may be empty.
    pub name: String,

    /// Number of channels.
    pub channels: u32,

    /// Sample rate in Hz.
    pub sample_rate: u32,

    /// Number of samples per channel that [`decode_pcm`] returns.
    pub samples: u64,
}

/// Decoded audio.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Pcm {
    /// Number of channels.
    pub channels: u32,

    /// Sample rate in Hz.
    pub sample_rate: u32,

    /// Interleaved samples in [-1, 1].
    pub samples: Vec<f32>,
}

/// Converts a number of vgmstream, which is never negative in the format of an open stream.
fn to_unsigned<T: TryFrom<U> + Default, U>(value: U) -> T {
    T::try_from(value).unwrap_or_default()
}

/// Lists the streams of the audio file with the content `data`.
///
/// `name` is the file name. vgmstream detects the format from its extension.
///
/// # Errors
///
/// This function fails if vgmstream cannot open the file.
///
/// # Example
///
/// ```no_run
/// use mltd_decode::audio::streams;
///
/// let data = std::fs::read("bgm.acb").unwrap();
/// for stream in streams("bgm.acb", data).unwrap() {
///     println!("{}: {}", stream.subsong, stream.name);
/// }
/// ```
pub fn streams(name: &str, data: impl Into<Arc<[u8]>>) -> Result<Vec<StreamInfo>> {
    let mut sf = StreamFile::from_bytes(name, data).map_err(AudioDecodeError::from)?;
    let (_, format) = open_subsong_as(&mut sf, 0, Some(SampleFormat::Float))?;

    (1..=subsong_count(&format))
        .map(|subsong| {
            let (_, format) = open_subsong_as(&mut sf, subsong, Some(SampleFormat::Float))?;
            let Format { stream_name, channels, sample_rate, play_samples, .. } = format;

            Ok(StreamInfo {
                subsong,
                name: stream_name,
                channels: to_unsigned(channels),
                sample_rate: to_unsigned(sample_rate),
                samples: to_unsigned(play_samples),
            })
        })
        .collect()
}

/// Decodes `subsong`, which counts from 1, of the audio file with the content `data`.
///
/// `name` is the file name. vgmstream detects the format from its extension.
///
/// # Errors
///
/// This function fails if vgmstream cannot decode the file, or if there is no such subsong.
///
/// # Example
///
/// ```no_run
/// use mltd_decode::audio::decode_pcm;
///
/// let data = std::fs::read("bgm.acb").unwrap();
/// let pcm = decode_pcm("bgm.acb", data, 1).unwrap();
/// println!("{} samples at {} Hz", pcm.samples.len(), pcm.sample_rate);
/// ```
pub fn decode_pcm(name: &str, data: impl Into<Arc<[u8]>>, subsong: usize) -> Result<Pcm> {
    let mut sf = StreamFile::from_bytes(name, data).map_err(AudioDecodeError::from)?;
    let (mut vgmstream, format) = open_subsong_as(&mut sf, subsong, Some(SampleFormat::Float))?;
    if subsong == 0 {
        return Err(Repr::OutOfRange(subsong, subsong_count(&format)).into());
    }
    if format.sample_format != SampleFormat::Float {
        return Err(AudioDecodeError::UnexpectedSampleFormat(format.sample_format).into());
    }

    let mut samples = Vec::new();
    while !vgmstream.done() {
        let bytes = vgmstream.render().map_err(AudioDecodeError::from)?;
        let (chunks, _) = bytes.as_chunks::<4>();
        samples.extend(chunks.iter().map(|b| f32::from_ne_bytes(*b)));
    }

    Ok(Pcm {
        channels: to_unsigned(format.channels),
        sample_rate: to_unsigned(format.sample_rate),
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::super::fixtures::{acb, awb, tone, wav};
    use super::*;
    use crate::ErrorKind;

    #[test]
    fn test_streams_and_decode() {
        let data = acb(&awb(&[tone(220), tone(440)]));

        let streams = streams("test.acb", data.clone()).unwrap();
        assert_eq!(streams.iter().map(|s| s.subsong).collect::<Vec<_>>(), [1, 2]);

        for stream in streams {
            assert_eq!((stream.channels, stream.sample_rate, stream.samples), (2, 44100, 44100));
            let pcm = decode_pcm("test.acb", data.clone(), stream.subsong).unwrap();
            assert_eq!((pcm.channels, pcm.sample_rate, pcm.samples.len()), (2, 44100, 88200));
            assert!(pcm.samples.iter().all(|s| (s.abs() - 8000.0 / 32768.0).abs() < 1e-3));
        }
    }

    #[test]
    fn test_decode_subsong_out_of_range() {
        for subsong in [0, 2] {
            let error = decode_pcm("test.wav", wav(1, 8000, 16, &[0; 2000]), subsong).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::OutOfRange);
        }
    }

    #[test]
    fn test_invalid_audio() {
        let error = streams("test.acb", vec![0; 64]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AudioDecode);
    }
}
