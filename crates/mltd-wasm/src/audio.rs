//! The `audio` interface.

use mltd_decode::ErrorKind as DecodeErrorKind;
use mltd_decode::audio::AudioFile;

use crate::Component;
use crate::bindings::exports::mltd::tools::audio::{
    Decoder as DecoderResource, Error, ErrorKind, File, Guest, GuestDecoder, Pcm, StreamInfo,
};

impl From<mltd_decode::Error> for Error {
    fn from(error: mltd_decode::Error) -> Self {
        let kind = match error.kind() {
            DecodeErrorKind::AudioDecode => ErrorKind::InvalidData,
            DecodeErrorKind::MissingCompanion => ErrorKind::MissingCompanion,
            DecodeErrorKind::OutOfRange => ErrorKind::OutOfRange,
            _ => ErrorKind::Other,
        };

        Self { kind, message: error.to_string() }
    }
}

impl From<File> for AudioFile {
    fn from(file: File) -> Self {
        Self::new(file.name, file.data)
    }
}

/// An open audio file, the `decoder` resource.
pub struct Decoder(mltd_decode::audio::Decoder);

impl Guest for Component {
    type Decoder = Decoder;
}

impl GuestDecoder for Decoder {
    fn open(file: File, companions: Vec<File>) -> Result<DecoderResource, Error> {
        let companions = companions.into_iter().map(AudioFile::from);
        let inner = mltd_decode::audio::Decoder::open(file.into(), companions)?;

        Ok(DecoderResource::new(Self(inner)))
    }

    fn streams(&self) -> Result<Vec<StreamInfo>, Error> {
        let streams = self.0.streams()?.into_iter().map(|stream| StreamInfo {
            subsong: u32::try_from(stream.subsong).unwrap_or(u32::MAX),
            file: stream.file,
            name: stream.name,
            channels: stream.channels,
            sample_rate: stream.sample_rate,
            samples: stream.samples,
        });

        Ok(streams.collect())
    }

    fn decode(&self, subsong: u32) -> Result<Pcm, Error> {
        let pcm = self.0.decode(subsong as usize)?;

        Ok(Pcm { channels: pcm.channels, sample_rate: pcm.sample_rate, samples: pcm.samples })
    }
}
