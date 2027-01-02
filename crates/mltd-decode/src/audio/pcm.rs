//! Decodes audio in memory to PCM samples.

use std::fmt::{Debug, Formatter};
use std::sync::Arc;

use vgmstream::{Format, SampleFormat, StreamFile};

use super::{AudioDecodeError, acb, open_subsong_as, subsong_count};
use crate::error::{Repr, Result};

/// Endings that the name of an `.awb` file can have after the name of its `.acb` file.
///
/// vgmstream uses the same ones to find the `.acb` file of an `.awb` file.
const AWB_SUFFIXES: [&str; 3] = ["", "_streamfiles", "_STR"];

/// An audio file in memory.
///
/// Clones share the data.
#[derive(Clone, PartialEq, Eq)]
pub struct AudioFile {
    name: String,
    data: Arc<[u8]>,
}

impl Debug for AudioFile {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioFile")
            .field("name", &self.name)
            .field("size", &self.data.len())
            .finish_non_exhaustive()
    }
}

impl AudioFile {
    /// Creates a file with the content `data`.
    ///
    /// vgmstream detects the format from the extension of `name`.
    #[must_use]
    pub fn new(name: impl Into<String>, data: impl Into<Arc<[u8]>>) -> Self {
        Self { name: name.into(), data: data.into() }
    }
}

/// A stream (subsong) of an audio file.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StreamInfo {
    /// Index of the subsong, which counts from 1.
    pub subsong: usize,

    /// Name of the file that has the audio of the stream.
    pub file: String,

    /// Name of the stream, which may be empty.
    pub name: String,

    /// Number of channels.
    pub channels: u32,

    /// Sample rate in Hz.
    pub sample_rate: u32,

    /// Number of samples per channel in the decoded audio.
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

/// Finds the files that have the audio of `files[0]`, and returns their indices.
///
/// An `.acb` file can have audio, and can also refer to the audio in `.awb` files.
fn audio_files(files: &[AudioFile]) -> Result<Vec<usize>> {
    let main = &files[0];
    let stem = match main.name.rsplit_once('.') {
        Some((stem, extension)) if extension.eq_ignore_ascii_case("acb") => stem,
        _ => return Ok(vec![0]),
    };

    // vgmstream reports the error of a damaged file
    let has_audio = acb::audio_size(&main.data) != Some(0);
    let awb_files = AWB_SUFFIXES.iter().filter_map(|suffix| {
        let name = format!("{stem}{suffix}.awb");
        files.iter().position(|file| file.name.eq_ignore_ascii_case(&name))
    });
    let indices: Vec<_> = has_audio.then_some(0).into_iter().chain(awb_files).collect();

    if indices.is_empty() {
        return Err(Repr::MissingCompanion(main.name.clone()).into());
    }

    Ok(indices)
}

/// A file whose streams are read by a [`Decoder`].
#[derive(Debug)]
struct Source {
    /// Index in the files of the decoder.
    file: usize,

    /// Number of subsongs in the file.
    subsongs: usize,
}

/// Decodes an audio file in memory, which can need other files.
///
/// # Example
///
/// ```no_run
/// use mltd_decode::audio::{AudioFile, Decoder};
///
/// let acb = AudioFile::new("bgm.acb", std::fs::read("bgm.acb").unwrap());
/// let awb = AudioFile::new("bgm.awb", std::fs::read("bgm.awb").unwrap());
///
/// let decoder = Decoder::open(acb, [awb]).unwrap();
/// for stream in decoder.streams().unwrap() {
///     let pcm = decoder.decode(stream.subsong).unwrap();
///     println!("{}: {} samples", stream.name, pcm.samples.len());
/// }
/// ```
#[derive(Debug)]
pub struct Decoder {
    /// The main file, and then its companions.
    files: Vec<AudioFile>,

    sources: Vec<Source>,
}

impl Decoder {
    /// Opens the audio file `file`, which can use the files `companions`.
    ///
    /// The names show how the files are related:
    ///
    /// - For `x.acb`, the decoder has the streams in `x.acb`, and then the streams in `x.awb`,
    ///   `x_streamfiles.awb` and `x_STR.awb`.
    /// - For each of these `.awb` files, the decoder has only the streams in that file. Their names
    ///   are in `x.acb`, so they have no names if `x.acb` is not a companion.
    /// - For other formats, vgmstream opens the companions that it needs.
    ///
    /// If `file` has a directory in its name, the companions must have the same one. Companions
    /// that are not related to `file` are ignored.
    ///
    /// # Errors
    ///
    /// This function fails with [`MissingCompanion`](crate::ErrorKind::MissingCompanion) if `file`
    /// is an `.acb` file without audio and its `.awb` file is not a companion. It also fails if
    /// vgmstream cannot open `file` or one of the `.awb` files.
    pub fn open(file: AudioFile, companions: impl IntoIterator<Item = AudioFile>) -> Result<Self> {
        let files: Vec<_> = std::iter::once(file).chain(companions).collect();
        let indices = audio_files(&files)?;

        let mut decoder = Self { files, sources: Vec::with_capacity(indices.len()) };
        for file in indices {
            let mut sf = decoder.stream_file(file)?;
            let (_, format) = open_subsong_as(&mut sf, 0, Some(SampleFormat::Float))?;
            decoder.sources.push(Source { file, subsongs: subsong_count(&format) });
        }

        Ok(decoder)
    }

    /// Makes the input of vgmstream that reads the file at `index`.
    fn stream_file(&self, index: usize) -> Result<StreamFile> {
        let AudioFile { name, data } = &self.files[index];
        let companions = self.files.iter().map(|file| (&file.name, Arc::clone(&file.data)));

        Ok(StreamFile::from_bytes_with_companions(name, Arc::clone(data), companions)
            .map_err(AudioDecodeError::from)?)
    }

    /// Lists the streams.
    ///
    /// # Errors
    ///
    /// This function fails if vgmstream cannot open any of the streams.
    pub fn streams(&self) -> Result<Vec<StreamInfo>> {
        let mut streams = Vec::new();
        for source in &self.sources {
            let mut sf = self.stream_file(source.file)?;
            for subsong in 1..=source.subsongs {
                let (_, format) = open_subsong_as(&mut sf, subsong, Some(SampleFormat::Float))?;
                let Format { stream_name, channels, sample_rate, play_samples, .. } = format;

                streams.push(StreamInfo {
                    subsong: streams.len() + 1,
                    file: self.files[source.file].name.clone(),
                    name: stream_name,
                    channels: to_unsigned(channels),
                    sample_rate: to_unsigned(sample_rate),
                    samples: to_unsigned(play_samples),
                });
            }
        }

        Ok(streams)
    }

    /// Finds the file that has `subsong`, and the index of the subsong in that file.
    fn find(&self, subsong: usize) -> Option<(usize, usize)> {
        let mut index = subsong;
        for source in &self.sources {
            if (1..=source.subsongs).contains(&index) {
                return Some((source.file, index));
            }
            index = index.checked_sub(source.subsongs)?;
        }

        None
    }

    /// Decodes `subsong`, which counts from 1 as in [`StreamInfo::subsong`].
    ///
    /// # Errors
    ///
    /// This function fails if vgmstream cannot decode the audio, or if there is no such subsong.
    pub fn decode(&self, subsong: usize) -> Result<Pcm> {
        let (file, index) = self.find(subsong).ok_or_else(|| {
            Repr::OutOfRange(subsong, self.sources.iter().map(|source| source.subsongs).sum())
        })?;
        let mut sf = self.stream_file(file)?;
        let (mut vgmstream, format) = open_subsong_as(&mut sf, index, Some(SampleFormat::Float))?;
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
}

/// Lists the streams of the audio file with the content `data`.
///
/// `name` is the file name. vgmstream detects the format from its extension. If the file needs
/// other files, use [`Decoder`].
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
    Decoder::open(AudioFile::new(name, data), [])?.streams()
}

/// Decodes `subsong`, which counts from 1, of the audio file with the content `data`.
///
/// `name` is the file name. vgmstream detects the format from its extension. If the file needs
/// other files, use [`Decoder`].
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
    Decoder::open(AudioFile::new(name, data), [])?.decode(subsong)
}

#[cfg(test)]
mod tests {
    use mltd_unity::{Bundle, RabexExtractor};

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

    /// Gets the file and the name of each stream.
    fn names(file: &AudioFile, companions: &[&AudioFile]) -> Vec<(String, String)> {
        let companions = companions.iter().copied().cloned();
        let streams = Decoder::open(file.clone(), companions).unwrap().streams().unwrap();
        assert!(streams.iter().map(|s| s.subsong).eq(1..=streams.len()));

        streams.into_iter().map(|s| (s.file, s.name)).collect()
    }

    #[test]
    fn test_acb_with_companions() {
        let cue_sheet = AudioFile::new("dir/a.acb", acb(&awb(&[tone(220)])));
        let waves = AudioFile::new("dir/a.awb", awb(&[tone(330), tone(440)]));
        let other = AudioFile::new("dir/b.awb", awb(&[tone(550)]));

        // the streams in the .acb file come first
        let decoder = Decoder::open(cue_sheet.clone(), [other.clone(), waves.clone()]).unwrap();
        let files: Vec<_> = decoder.streams().unwrap().into_iter().map(|s| s.file).collect();
        assert_eq!(files, ["dir/a.acb", "dir/a.awb", "dir/a.awb"]);
        for (subsong, file, index) in [(1, &cue_sheet, 1), (2, &waves, 1), (3, &waves, 2)] {
            let expected = decode_pcm(&file.name, Arc::clone(&file.data), index).unwrap();
            let is_same = decoder.decode(subsong).unwrap() == expected;
            assert!(is_same, "subsong {subsong} is not subsong {index} of {}", file.name);
        }
        for subsong in [0, 4] {
            let error = decoder.decode(subsong).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::OutOfRange);
        }

        // vgmstream closes all the files that it opens
        drop(decoder);
        for file in [&cue_sheet, &waves, &other] {
            assert_eq!(Arc::strong_count(&file.data), 1);
        }

        // an .awb file has only its own streams
        assert_eq!(names(&waves, &[&cue_sheet]).len(), 2);
    }

    #[test]
    fn test_acb_without_audio() {
        let cue_sheet = AudioFile::new("a.acb", acb(&[]));
        let other = AudioFile::new("b.awb", awb(&[tone(220)]));
        let error = Decoder::open(cue_sheet.clone(), [other]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::MissingCompanion);

        for name in ["a.awb", "A.AWB", "a_streamfiles.awb", "a_STR.awb"] {
            let waves = AudioFile::new(name, awb(&[tone(220)]));
            assert_eq!(names(&cue_sheet, &[&waves]), [(name.to_owned(), String::new())]);
        }

        // a damaged .awb file is not hidden
        let damaged = AudioFile::new("a.awb", vec![0; 64]);
        let error = Decoder::open(cue_sheet, [damaged]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AudioDecode);
    }

    #[test]
    fn test_stream_names_of_companions() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/test_acb_awb.unity3d");
        let extractor = RabexExtractor::new();
        let bundle = extractor.load_bytes(std::fs::read(path).unwrap()).unwrap();
        let read = |extension: &str| {
            let object = bundle.objects().iter().find(|o| o.name.ends_with(extension)).unwrap();
            bundle.text(object).unwrap()
        };
        let (acb, awb) = (read(".acb"), read(".awb"));

        // the name is only in the .acb file
        let cue_sheet = AudioFile::new("a.acb", acb);
        for name in ["a.awb", "a_streamfiles.awb", "a_STR.awb"] {
            let waves = AudioFile::new(name, awb.clone());
            let expected = [(name.to_owned(), "drama_mtg06_01".to_owned())];

            assert_eq!(names(&cue_sheet, &[&waves]), expected);
            assert_eq!(names(&waves, &[&cue_sheet]), expected);
            assert_eq!(names(&waves, &[]), [(name.to_owned(), String::new())]);

            drop(waves);
            assert_eq!(Arc::strong_count(&cue_sheet.data), 1);
        }
    }

    #[test]
    fn test_invalid_audio() {
        let error = streams("test.acb", vec![0; 64]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AudioDecode);
    }
}
