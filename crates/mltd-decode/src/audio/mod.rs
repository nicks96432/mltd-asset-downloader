//! Decodes the audio files unpacked from the assets.
//!
//! [`Decoder`] reads audio in memory to PCM samples, and [`streams`] and [`decode_pcm`] do the same
//! for a single file. With the `ffmpeg` feature, `decode` transcodes an audio file to files of
//! other formats.

mod acb;
#[cfg(feature = "ffmpeg")]
pub mod encoder;
#[cfg(test)]
mod fixtures;
mod pcm;
#[cfg(feature = "ffmpeg")]
mod transcode;

use thiserror::Error as ThisError;
use vgmstream::{Config, Format, SampleFormat, StreamFile, VgmStream};

pub use self::pcm::{AudioFile, Decoder, Pcm, StreamInfo, decode_pcm, streams};
#[cfg(feature = "ffmpeg")]
pub use self::transcode::{AudioOptions, decode};
use crate::error::{Error, Repr, Result};

#[derive(Debug, ThisError)]
pub(crate) enum AudioDecodeError {
    #[error("vgmstream error: {0}")]
    VgmStream(#[from] vgmstream::Error),

    #[error("unexpected sample format: {0:?}")]
    UnexpectedSampleFormat(SampleFormat),

    #[cfg(feature = "ffmpeg")]
    #[error("ffmpeg error: {reason}")]
    FFmpeg { reason: &'static str, source: Option<ffmpeg_next::Error> },

    #[cfg(feature = "ffmpeg")]
    #[error("AAC bit rate is {0} bit/s but at least {min} bit/s is required", min = encoder::MIN_AAC_BIT_RATE)]
    BitRateTooLow(i64),

    #[cfg(feature = "ffmpeg")]
    #[error("unsupported channel layout: {0:?}")]
    UnsupportedChannelLayout(vgmstream::ChannelMapping),
}

#[cfg(feature = "ffmpeg")]
impl AudioDecodeError {
    pub const fn ffmpeg(reason: &'static str, source: Option<ffmpeg_next::Error>) -> Self {
        Self::FFmpeg { reason, source }
    }
}

impl From<AudioDecodeError> for Error {
    fn from(value: AudioDecodeError) -> Self {
        Repr::from(value).into()
    }
}

/// Number of subsongs in the file of `format`.
///
/// Formats without subsongs report 0, and have one stream.
fn subsong_count(format: &Format) -> usize {
    usize::try_from(format.subsong_count).unwrap_or_default().max(1)
}

/// Opens `subsong` of `sf`, which counts from 1, or 0 for the first one.
///
/// The samples are converted to `sample_format` if it is given.
fn open_subsong_as(
    sf: &mut StreamFile,
    subsong: usize,
    sample_format: Option<SampleFormat>,
) -> Result<(VgmStream, Format)> {
    let mut vgmstream = VgmStream::new().map_err(AudioDecodeError::from)?;

    // The format is only correct if there is a config when the stream is opened.
    vgmstream.setup(Some(&Config { force_sfmt: sample_format, ..Config::default() }));
    vgmstream.open(sf, subsong).map_err(AudioDecodeError::from)?;
    let format = vgmstream.format().map_err(AudioDecodeError::from)?;

    // vgmstream ignores the index if the format has no subsongs
    let count = subsong_count(&format);
    if subsong > count {
        return Err(Repr::OutOfRange(subsong, count).into());
    }

    Ok((vgmstream, format))
}

/// Opens `subsong` of `sf` like [`open_subsong_as`], in a sample format that `FFmpeg` supports.
#[cfg(feature = "ffmpeg")]
fn open_subsong(sf: &mut StreamFile, subsong: usize) -> Result<(VgmStream, Format)> {
    let (vgmstream, format) = open_subsong_as(sf, subsong, None)?;

    // FFmpeg has no packed 24-bit sample format
    if format.sample_format == SampleFormat::Pcm24 {
        return open_subsong_as(sf, subsong, Some(SampleFormat::Pcm32));
    }

    Ok((vgmstream, format))
}

#[cfg(test)]
mod tests {
    use super::fixtures::wav;
    use super::*;
    use crate::ErrorKind;

    #[test]
    fn test_open_subsong_out_of_range() {
        let mut sf = StreamFile::from_bytes("test.wav", wav(1, 8000, 16, &[0; 2000])).unwrap();
        assert!(open_subsong_as(&mut sf, 0, None).is_ok());
        assert!(open_subsong_as(&mut sf, 1, None).is_ok());
        let error = open_subsong_as(&mut sf, 2, None).err().unwrap();
        assert_eq!(error.kind(), ErrorKind::OutOfRange);
    }
}
