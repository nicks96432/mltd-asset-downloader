//! Audio transcoding using vgmstream and ffmpeg.
#![allow(unsafe_code, clippy::cast_possible_wrap, clippy::cast_sign_loss)]

use std::collections::VecDeque;
use std::ffi::{CString, c_uint};
use std::io::{Cursor, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ffmpeg_next::Rescale;
use ffmpeg_next::codec::Capabilities;
use ffmpeg_next::format::Sample;
use tempfile::TempPath;
use thiserror::Error as ThisError;
use vgmstream::{StreamFile, VgmStream};

use super::open_subsong;
use crate::error::{Error, Repr, Result};
use crate::util::{persist, sanitize_file_name, temp_file_for};

#[derive(Debug, ThisError)]
pub(crate) enum AudioDecodeError {
    #[error("vgmstream error: {0}")]
    VgmStream(#[from] vgmstream::Error),

    #[error("ffmpeg error: {reason}")]
    FFmpeg { reason: &'static str, source: Option<ffmpeg_next::Error> },

    #[error("AAC bit rate is {0} bit/s but at least {MIN_AAC_BIT_RATE} bit/s is required")]
    BitRateTooLow(i64),

    #[error("unsupported channel layout: {0:?}")]
    UnsupportedChannelLayout(vgmstream::ChannelMapping),
}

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

/// HCA key used to decrypt MLTD audio asset.
pub const MLTD_HCA_KEY: u64 = 765_765_765_765_765;

/// Maximum length of the output filename in bytes, without the suffix and the extension.
///
/// Most filesystems accept 255 bytes or characters in a filename.
const MAX_OUTPUT_NAME_LEN: usize = 200;

/// Minimum bit rate of the `FFmpeg` AAC encoder in bits per second.
const MIN_AAC_BIT_RATE: i64 = 8000;

/// An encoder that transcodes game audio to the target codec.
pub struct Encoder<'a> {
    /// `VGMStream` stream file.
    pub vgmstream: VgmStream,

    /// Original audio channel layout.
    pub from_channel_layout: ffmpeg_next::ChannelLayout,
    /// Original sample format.
    pub from_sample_format: Sample,
    /// Original sample rate.
    pub from_sample_rate: i32,

    /// `FFmpeg` encoder.
    pub encoder: ffmpeg_next::codec::encoder::audio::Encoder,

    /// `FFmpeg` encoder options.
    pub options: Option<ffmpeg_next::Dictionary<'a>>,

    /// `FFmpeg` output context.
    pub output: ffmpeg_next::format::context::Output,

    /// `FFmpeg` resampler context.
    pub resampler: ffmpeg_next::software::resampling::Context,

    /// Number of samples per channel in each frame sent to the encoder.
    pub frame_size: usize,

    /// Whether the encoder accepts a last frame shorter than [`Self::frame_size`].
    pub small_last_frame: bool,

    /// Number of samples per channel sent to the encoder.
    pub sample_count: i64,

    /// Path of the output file, which is made when the encoding finishes.
    ///
    /// For an encoder from [`Encoder::open_bytes`], this is only the output filename.
    pub output_path: PathBuf,

    /// Resampled audio data that is not encoded yet, one queue for each plane.
    buffer: Vec<VecDeque<u8>>,

    /// Where the output data is written to.
    ///
    /// This is after [`Self::output`], because Windows cannot remove a file that is still open.
    destination: Destination,
}

/// Where the `FFmpeg` output context writes the data to.
enum Destination {
    Memory(MemoryOutput),

    /// A temporary file, which is renamed to the output path when the encoding finishes.
    File(TempPath),
}

/// Output data in memory, shared between the encoder and the `FFmpeg` output context.
#[derive(Debug, Clone, Default)]
struct MemoryOutput(Arc<Mutex<Cursor<Vec<u8>>>>);

impl MemoryOutput {
    fn lock(&self) -> MutexGuard<'_, Cursor<Vec<u8>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Write for MemoryOutput {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.lock().write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Seek for MemoryOutput {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.lock().seek(pos)
    }
}

/// Audio encoder output options.
#[derive(Debug, Clone)]
pub struct EncoderOutputOptions<'a> {
    /// Output filename prefix if stream name is empty.
    pub prefix: &'a str,

    /// `FFmpeg` codec name.
    pub codec: &'a str,

    /// `FFmpeg` codec format.
    pub format: &'a str,

    /// Text to add to the end of the output filename, before the extension.
    ///
    /// Set this if another subsong has the same output filename, so that the output files do not
    /// overwrite each other.
    pub suffix: &'a str,

    /// Encoder bit rate in bits per second, or `None` for the codec default.
    ///
    /// This option is unused in lossless codecs, such as `pcm_s16le` and `flac`.
    pub bit_rate: Option<usize>,

    /// `FFmpeg` codec and format options.
    pub ffmpeg_options: Option<ffmpeg_next::Dictionary<'a>>,
}

/// Output filename of a subsong without the suffix and the extension.
///
/// vgmstream joins the names with `; ` if a subsong has more than one. The last names are removed if
/// the result is too long for a filename.
pub(super) fn output_name(prefix: &str, stream_name: &str, subsong_index: usize) -> String {
    match sanitize_file_name(stream_name) {
        name if name.is_empty() => {
            let suffix = format!("_{subsong_index}");
            let prefix = &prefix
                [..prefix.floor_char_boundary(MAX_OUTPUT_NAME_LEN.saturating_sub(suffix.len()))];
            format!("{prefix}{suffix}")
        }
        name if name.len() <= MAX_OUTPUT_NAME_LEN => name,
        name => {
            let name = &name[..name.floor_char_boundary(MAX_OUTPUT_NAME_LEN)];
            match name.rsplit_once("; ") {
                Some((names, _)) if !names.trim().is_empty() => names.to_owned(),
                _ => name.to_owned(),
            }
        }
    }
}

impl<'a> Encoder<'a> {
    /// Default audio frame size.
    ///
    /// Some codecs accept variable frame sizes, and this is used for those codecs.
    pub const DEFAULT_FRAME_SIZE: u32 = 4096;

    /// Opens the encoder with the given parameters.
    ///
    /// `VGMStream` will decode the input game audio, and `FFmpeg` will encode with the given
    /// codec and options. The output file will be replaced if it exists, but only after the
    /// encoding finishes.
    ///
    /// `subsong_index` counts from 1. 0 for the default (usually first) subsong.
    ///
    /// # Errors
    ///
    /// Returns [`crate::ErrorKind::AudioDecode`] if vgmstream cannot identify the input file
    /// format, or ffmpeg encoder initialization failed.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// use mltd::decode::audio::encoder::{Encoder, EncoderOutputOptions};
    ///
    /// let options = EncoderOutputOptions {
    ///     prefix: "test",
    ///     codec: "pcm_s16le",
    ///     format: "wav",
    ///     suffix: "",
    ///     bit_rate: None,
    ///     ffmpeg_options: None,
    /// };
    ///
    /// // opens the first subsong of the file
    /// let encoder = Encoder::open(Path::new("test.acb"), 1, Path::new("output"), &options).unwrap();
    /// ```
    pub fn open<P>(
        input_file: P,
        subsong_index: usize,
        output_dir: P,
        output_options: &EncoderOutputOptions<'a>,
    ) -> Result<Self>
    where
        P: AsRef<Path>,
    {
        let mut sf = StreamFile::open(input_file.as_ref()).map_err(AudioDecodeError::from)?;
        Self::open_stream(&mut sf, subsong_index, Some(output_dir.as_ref()), output_options)
    }

    /// Opens the encoder for game audio in memory, and writes the output to memory.
    ///
    /// `name` is the filename of the input. vgmstream identifies the format from its
    /// extension. Use [`Encoder::encode_to_vec`] to get the output data.
    ///
    /// `subsong_index` counts from 1. 0 is the same as the first subsong.
    ///
    /// `FFmpeg` options that open the output again, such as `movflags=+faststart`, are not
    /// supported.
    ///
    /// # Errors
    ///
    /// Returns [`crate::ErrorKind::AudioDecode`] if vgmstream cannot identify the input
    /// format, or ffmpeg encoder initialization failed.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use mltd::decode::audio::encoder::{Encoder, EncoderOutputOptions};
    ///
    /// let options = EncoderOutputOptions {
    ///     prefix: "test",
    ///     codec: "flac",
    ///     format: "flac",
    ///     suffix: "",
    ///     bit_rate: None,
    ///     ffmpeg_options: None,
    /// };
    ///
    /// let data = std::fs::read("test.acb").unwrap();
    /// let encoder = Encoder::open_bytes("test.acb", data, 1, &options).unwrap();
    /// let flac = encoder.encode_to_vec().unwrap();
    /// ```
    pub fn open_bytes(
        name: &str,
        data: impl Into<Arc<[u8]>>,
        subsong_index: usize,
        output_options: &EncoderOutputOptions<'a>,
    ) -> Result<Self> {
        let mut sf = StreamFile::from_bytes(name, data).map_err(AudioDecodeError::from)?;
        Self::open_stream(&mut sf, subsong_index, None, output_options)
    }

    /// Opens the encoder for `sf`. The output is a file in `output_dir`, or memory if
    /// `output_dir` is `None`.
    fn open_stream(
        sf: &mut StreamFile,
        subsong_index: usize,
        output_dir: Option<&Path>,
        output_options: &EncoderOutputOptions<'a>,
    ) -> Result<Self> {
        if output_dir.is_none() {
            check_memory_options(output_options.ffmpeg_options.as_ref())?;
        }

        let (vgmstream, fmt) = open_subsong(sf, subsong_index)?;
        tracing::trace!(?fmt);

        let codec = ffmpeg_next::encoder::find_by_name(output_options.codec)
            .ok_or(AudioDecodeError::ffmpeg("codec not found", None))?
            .audio()
            .map_err(|e| AudioDecodeError::ffmpeg("codec is not audio", Some(e)))?;

        let mut encoder = ffmpeg_next::codec::Context::new_with_codec(*codec)
            .encoder()
            .audio()
            .map_err(|e| AudioDecodeError::ffmpeg("failed to create encoder", Some(e)))?;

        let supported_formats: Vec<_> = codec.formats().map_or_else(Vec::new, Iterator::collect);
        tracing::trace!(?supported_formats);

        let from_sample_format = to_ffmpeg_sample(fmt.sample_format);
        let from_channel_layout = to_ffmpeg_channel_layout(fmt.channel_layout, fmt.channels)?;

        let supported_rates: Vec<_> = codec.rates().map_or_else(Vec::new, Iterator::collect);
        tracing::trace!(?supported_rates);

        encoder.set_format(choose_sample_fmt(&supported_formats, from_sample_format));
        if let Some(bit_rate) = output_options.bit_rate {
            encoder.set_bit_rate(bit_rate);
        }
        encoder.set_channel_layout(from_channel_layout);

        // prefer the lowest rate that is not lower than wanted to avoid downsampling
        encoder.set_rate(choose_sample_rate(&supported_rates, fmt.sample_rate));

        let output_filename = format!(
            "{}{}.{}",
            output_name(output_options.prefix, &fmt.stream_name, subsong_index),
            output_options.suffix,
            output_options.format
        );
        let output_path = output_dir
            .map_or_else(|| PathBuf::from(&output_filename), |dir| dir.join(&output_filename));

        let output_format_flags = guess_output_format_flags(&output_filename)?;
        if output_format_flags.contains(ffmpeg_next::format::Flags::GLOBAL_HEADER) {
            let flag = ffmpeg_next::codec::Flags::from_bits(
                unsafe { *encoder.as_mut_ptr() }.flags as c_uint,
            )
            .ok_or_else(|| AudioDecodeError::ffmpeg("invalid encoder flags", None))?;
            encoder.set_flags(flag | ffmpeg_next::codec::Flags::GLOBAL_HEADER);
        }

        let encoder = match output_options.ffmpeg_options {
            Some(ref o) => encoder.open_with(o.clone()),
            None => encoder.open(),
        }
        .map_err(|e| AudioDecodeError::ffmpeg("failed to open encoder", Some(e)))?;

        // FFmpeg's AAC encoder hangs at very low bit rates, so we check
        // the bit rate before encoding.
        check_bit_rate(&encoder)?;

        let (frame_size, small_last_frame) = Self::frame_size_of(&encoder)?;

        let resampler = ffmpeg_next::software::resampler(
            (from_sample_format, from_channel_layout, fmt.sample_rate as u32),
            (encoder.format(), encoder.channel_layout(), encoder.rate()),
        )
        .map_err(|e| AudioDecodeError::ffmpeg("failed to create resampler", Some(e)))?;

        if output_dir.is_some() {
            tracing::info!(output_path = %output_path.display(), "writing audio");
        } else {
            tracing::info!(name = output_filename, "writing audio to memory");
        }
        if fmt.loop_flag {
            tracing::info!(
                output_path = %output_path.display(),
                "this audio has a loop from sample {} to {}",
                fmt.loop_start,
                fmt.loop_end
            );
        }

        let destination = if output_dir.is_some() {
            // FFmpeg selects the output format from the extension
            let temp_path = temp_file_for(&output_path, &format!(".{}", output_options.format))
                .map_err(|e| Repr::io("create audio", Some(&output_path), e))?;
            Destination::File(temp_path)
        } else {
            Destination::Memory(MemoryOutput::default())
        };
        let mut output =
            open_output(&destination, &output_filename, output_options.ffmpeg_options.as_ref())
                .map_err(|e| AudioDecodeError::ffmpeg("failed to open output", Some(e)))?;

        output
            .add_stream_with(encoder.as_ref())
            .map_err(|e| AudioDecodeError::ffmpeg("failed to add stream", Some(e)))?;

        let planes = if encoder.format().is_planar() { encoder.channels() as usize } else { 1 };

        Ok(Self {
            vgmstream,
            from_channel_layout,
            from_sample_format,
            from_sample_rate: fmt.sample_rate,
            encoder,
            options: output_options.ffmpeg_options.clone(),
            output,
            resampler,
            frame_size,
            small_last_frame,
            sample_count: 0,
            output_path,
            buffer: vec![VecDeque::new(); planes],
            destination,
        })
    }

    /// Gets the number of samples per channel in each frame for `encoder`, and whether the last
    /// frame can be shorter.
    fn frame_size_of(
        encoder: &ffmpeg_next::codec::encoder::audio::Encoder,
    ) -> Result<(usize, bool)> {
        let capabilities = encoder
            .codec()
            .ok_or_else(|| AudioDecodeError::ffmpeg("encoder does not have a codec", None))?
            .capabilities();

        let frame_size = if encoder.frame_size() == 0
            || capabilities.contains(Capabilities::VARIABLE_FRAME_SIZE)
        {
            tracing::trace!(
                "variable frame size detected, using default frame size ({})",
                Self::DEFAULT_FRAME_SIZE
            );
            Self::DEFAULT_FRAME_SIZE
        } else {
            encoder.frame_size()
        } as usize;

        let small_last_frame = capabilities
            .intersects(Capabilities::SMALL_LAST_FRAME | Capabilities::VARIABLE_FRAME_SIZE);

        Ok((frame_size, small_last_frame))
    }

    /// Sends a frame to the encoder, or the end of stream if `frame` is `None`, and writes the
    /// encoded packets to the output file.
    fn send_frame(
        &mut self,
        frame: Option<&ffmpeg_next::frame::Audio>,
    ) -> Result<(), ffmpeg_next::Error> {
        match frame {
            Some(frame) => self.encoder.send_frame(frame),
            None => self.encoder.send_eof(),
        }?;

        loop {
            let mut packet = ffmpeg_next::Packet::empty();
            match self.encoder.receive_packet(&mut packet) {
                Err(
                    ffmpeg_next::Error::Eof
                    | ffmpeg_next::Error::Other { errno: ffmpeg_next::ffi::EAGAIN },
                ) => return Ok(()),
                Err(e) => return Err(e),
                Ok(()) => (),
            }

            packet.rescale_ts(
                self.encoder.time_base(),
                self.output.stream_mut(0).unwrap().time_base(),
            );
            packet.set_stream(0);
            packet.write_interleaved(&mut self.output)?;
        }
    }

    /// Gets the next chunk of decoded audio from vgmstream, in the original sample format.
    ///
    /// Returns `None` if there is no more audio data.
    fn read_input_frame(&mut self) -> Result<Option<ffmpeg_next::frame::Audio>, vgmstream::Error> {
        let sample_bytes =
            self.from_sample_format.bytes() * self.from_channel_layout.channels() as usize;

        // vgmstream can return an empty buffer before the end of the stream.
        let buf = loop {
            if self.vgmstream.done() {
                return Ok(None);
            }
            let buf = self.vgmstream.render()?;
            if !buf.is_empty() {
                break buf;
            }
        };
        let samples = buf.len() / sample_bytes;
        let len = samples * sample_bytes;

        let mut frame = ffmpeg_next::frame::Audio::new(
            self.from_sample_format,
            samples,
            self.from_channel_layout,
        );
        frame.data_mut(0)[..len].copy_from_slice(&buf[..len]);
        frame.set_rate(self.from_sample_rate as u32);

        Ok(Some(frame))
    }

    /// Number of bytes for one sample in one plane of the encoder sample format.
    fn plane_sample_bytes(&self) -> usize {
        let format = self.encoder.format();
        if format.is_planar() {
            format.bytes()
        } else {
            format.bytes() * self.encoder.channels() as usize
        }
    }

    /// Number of samples per channel in the buffer.
    fn buffered_samples(&self) -> usize {
        self.buffer[0].len() / self.plane_sample_bytes()
    }

    /// Resamples `input` to the encoder format and adds the result to the buffer.
    ///
    /// If `input` is `None`, the resampler is flushed instead.
    fn resample(
        &mut self,
        input: Option<&ffmpeg_next::frame::Audio>,
    ) -> Result<(), ffmpeg_next::Error> {
        let input_samples = input.map_or(0, |f| unsafe { (*f.as_ptr()).nb_samples });

        loop {
            // Allocate enough capacity so no samples remain buffered inside the resampler.
            let capacity = match unsafe {
                ffmpeg_next::ffi::swr_get_out_samples(self.resampler.as_mut_ptr(), input_samples)
            } {
                e if e < 0 => return Err(ffmpeg_next::Error::from(e)),
                capacity => (capacity as usize).max(1),
            };

            let mut output = ffmpeg_next::frame::Audio::new(
                self.encoder.format(),
                capacity,
                self.encoder.channel_layout(),
            );
            match input {
                Some(input) => self.resampler.run(input, &mut output)?,
                None => self.resampler.flush(&mut output)?,
            };

            let len = output.samples() * self.plane_sample_bytes();
            for (plane, buffer) in self.buffer.iter_mut().enumerate() {
                buffer.extend(&output.data(plane)[..len]);
            }

            if input.is_some() || output.samples() == 0 {
                return Ok(());
            }
        }
    }

    /// Takes at most [`Self::frame_size`] samples from the buffer and puts them into a frame.
    ///
    /// Returns `None` if the buffer is empty.
    fn take_frame(&mut self) -> Option<ffmpeg_next::frame::Audio> {
        let samples = self.buffered_samples().min(self.frame_size);
        if samples == 0 {
            return None;
        }

        let frame_samples = if self.small_last_frame { samples } else { self.frame_size };
        let mut frame = ffmpeg_next::frame::Audio::new(
            self.encoder.format(),
            frame_samples,
            self.encoder.channel_layout(),
        );

        let len = samples * self.plane_sample_bytes();
        let padded_len = frame_samples * self.plane_sample_bytes();

        let silence = if self.encoder.format().packed()
            == Sample::U8(ffmpeg_next::format::sample::Type::Packed)
        {
            0x80
        } else {
            0
        };
        for (plane, buffer) in self.buffer.iter_mut().enumerate() {
            let data = &mut frame.data_mut(plane)[..padded_len];
            let (head, tail) = buffer.as_slices();
            let head_len = head.len().min(len);
            data[..head_len].copy_from_slice(&head[..head_len]);
            data[head_len..len].copy_from_slice(&tail[..len - head_len]);
            data[len..].fill(silence);
            buffer.drain(..len);
        }

        frame.set_rate(self.encoder.rate());
        frame.set_pts(Some(self.sample_count.rescale(
            ffmpeg_next::Rational::new(1, self.encoder.rate() as i32),
            self.encoder.time_base(),
        )));
        self.sample_count += samples as i64;

        Some(frame)
    }

    /// Decodes, resamples and encodes all the audio data.
    fn encode_frames(&mut self) -> Result<(), AudioDecodeError> {
        let ffmpeg_error = |e| AudioDecodeError::ffmpeg("failed to write audio frame", Some(e));
        let mut input_done = false;

        loop {
            while !input_done && self.buffered_samples() < self.frame_size {
                if let Some(input) = self.read_input_frame()? {
                    self.resample(Some(&input)).map_err(ffmpeg_error)?;
                } else {
                    self.resample(None).map_err(ffmpeg_error)?;
                    input_done = true;
                }
            }

            let Some(frame) = self.take_frame() else { break };
            self.send_frame(Some(&frame)).map_err(ffmpeg_error)?;
        }

        self.send_frame(None).map_err(ffmpeg_error)
    }

    /// Encodes the audio streams.
    ///
    /// If encoding fails, no output file is made, and an existing one is not changed.
    ///
    /// # Errors
    ///
    /// Returns [`crate::ErrorKind::AudioDecode`] if encoding failed, or if the encoder writes
    /// to memory. Use [`Encoder::encode_to_vec`] in that case.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use std::path::Path;
    ///
    /// use mltd::decode::audio::encoder::{Encoder, EncoderOutputOptions};
    ///
    /// let options = EncoderOutputOptions {
    ///     prefix: "test",
    ///     codec: "pcm_s16le",
    ///     format: "wav",
    ///     suffix: "",
    ///     bit_rate: None,
    ///     ffmpeg_options: None,
    /// };
    ///
    /// let encoder = Encoder::open(Path::new("test.acb"), 1, Path::new("output"), &options).unwrap();
    /// encoder.encode().unwrap();
    /// ```
    pub fn encode(mut self) -> Result<()> {
        if matches!(self.destination, Destination::Memory(_)) {
            return Err(AudioDecodeError::ffmpeg("the encoder writes to memory", None).into());
        }

        self.write_all()?;

        let Self { output, output_path, destination, .. } = self;
        // close the file before renaming it
        drop(output);
        if let Destination::File(mut temp_path) = destination {
            persist(&mut temp_path, &output_path)
                .map_err(|e| Repr::io("write audio", Some(&output_path), e))?;
        }

        Ok(())
    }

    /// Encodes the audio streams, and returns the output data.
    ///
    /// # Errors
    ///
    /// Returns [`crate::ErrorKind::AudioDecode`] if encoding failed, or if the encoder writes
    /// to a file.
    pub fn encode_to_vec(mut self) -> Result<Vec<u8>> {
        let Destination::Memory(memory) = &self.destination else {
            return Err(AudioDecodeError::ffmpeg("the encoder writes to a file", None).into());
        };
        let memory = memory.clone();

        self.write_all()?;
        // close the output context to flush FFmpeg buffer
        drop(self);

        Ok(std::mem::take(memory.lock().get_mut()))
    }

    fn write_all(&mut self) -> Result<()> {
        match self.options {
            Some(ref o) => self.output.write_header_with(o.clone()).map(|_| ()),
            None => self.output.write_header().map(|_| ()),
        }
        .map_err(|e| AudioDecodeError::ffmpeg("failed to write audio header", Some(e)))?;

        self.encode_frames()?;

        self.output
            .write_trailer()
            .map_err(|e| AudioDecodeError::ffmpeg("failed to write audio trailer", Some(e)))?;

        Ok(())
    }
}

/// Checks that `options` can be used for an output in memory.
fn check_memory_options(options: Option<&ffmpeg_next::Dictionary<'_>>) -> Result<()> {
    // the muxer opens the output file again to move the index to the start
    if options.and_then(|o| o.get("movflags")).is_some_and(|flags| flags.contains("faststart")) {
        return Err(AudioDecodeError::ffmpeg(
            "movflags faststart is not supported for an output in memory",
            None,
        )
        .into());
    }

    Ok(())
}

fn check_bit_rate(encoder: &ffmpeg_next::codec::encoder::audio::Encoder) -> Result<()> {
    let is_aac = encoder.codec().is_some_and(|codec| codec.name() == "aac");
    // SAFETY: the pointer is valid as long as `encoder`.
    let bit_rate = unsafe { (*encoder.as_ptr()).bit_rate };
    if is_aac && bit_rate < MIN_AAC_BIT_RATE {
        return Err(AudioDecodeError::BitRateTooLow(bit_rate).into());
    }

    Ok(())
}

/// Opens the `FFmpeg` output context, which writes to `destination`.
fn open_output(
    destination: &Destination,
    output_filename: &str,
    options: Option<&ffmpeg_next::Dictionary<'_>>,
) -> Result<ffmpeg_next::format::context::Output, ffmpeg_next::Error> {
    match (destination, options) {
        (Destination::Memory(memory), _) => {
            let io = ffmpeg_next::format::context::StreamIo::from_write_seek(memory.clone())?;
            ffmpeg_next::format::output_to_stream(io, Some(output_filename), None)
        }
        (Destination::File(path), Some(options)) => {
            ffmpeg_next::format::output_with(path, options.clone())
        }
        (Destination::File(path), None) => ffmpeg_next::format::output(path),
    }
}

/// Gets the flags of the output format that `FFmpeg` selects for `filename`.
fn guess_output_format_flags(filename: &str) -> Result<ffmpeg_next::format::Flags> {
    let filename = CString::new(filename)
        .map_err(|_| AudioDecodeError::ffmpeg("output filename contains a NUL byte", None))?;

    let format = unsafe {
        ffmpeg_next::ffi::av_guess_format(std::ptr::null(), filename.as_ptr(), std::ptr::null())
    };
    // SAFETY: av_guess_format returns NULL or a pointer to a static output format.
    let format = unsafe { format.as_ref() }
        .ok_or_else(|| AudioDecodeError::ffmpeg("unknown output format", None))?;

    Ok(ffmpeg_next::format::Flags::from_bits_truncate(format.flags))
}

const fn to_ffmpeg_sample(value: vgmstream::SampleFormat) -> Sample {
    match value {
        vgmstream::SampleFormat::Pcm16 => Sample::I16(ffmpeg_next::format::sample::Type::Packed),
        // `open_subsong` converts packed 24-bit samples to 32-bit samples
        vgmstream::SampleFormat::Pcm24 | vgmstream::SampleFormat::Pcm32 => {
            Sample::I32(ffmpeg_next::format::sample::Type::Packed)
        }
        vgmstream::SampleFormat::Float => Sample::F32(ffmpeg_next::format::sample::Type::Packed),
    }
}

/// Converts the channel layout of vgmstream to a `FFmpeg` one.
///
/// If the layout is empty, a default layout is returned based on the number of channels.
fn to_ffmpeg_channel_layout(
    layout: vgmstream::ChannelMapping,
    channels: i32,
) -> Result<ffmpeg_next::ChannelLayout> {
    if !layout.is_empty() && i32::try_from(layout.bits().count_ones()) != Ok(channels) {
        return Err(AudioDecodeError::UnsupportedChannelLayout(layout).into());
    }

    match layout {
        layout if layout.is_empty() && channels > 0 => {
            Ok(ffmpeg_next::ChannelLayout::default(channels))
        }
        vgmstream::ChannelMapping::MONO => Ok(ffmpeg_next::ChannelLayout::MONO),
        vgmstream::ChannelMapping::STEREO => Ok(ffmpeg_next::ChannelLayout::STEREO),
        vgmstream::ChannelMapping::_2POINT1 => Ok(ffmpeg_next::ChannelLayout::_2POINT1),
        vgmstream::ChannelMapping::_2POINT1_XIPH => Ok(ffmpeg_next::ChannelLayout::SURROUND),
        vgmstream::ChannelMapping::QUAD => Ok(ffmpeg_next::ChannelLayout::QUAD),
        vgmstream::ChannelMapping::QUAD_SURROUND => Ok(ffmpeg_next::ChannelLayout::_4POINT0),
        vgmstream::ChannelMapping::QUAD_SIDE => Ok(ffmpeg_next::ChannelLayout::_2_2),
        vgmstream::ChannelMapping::_5POINT0_XIPH => Ok(ffmpeg_next::ChannelLayout::_5POINT0_BACK),
        vgmstream::ChannelMapping::_5POINT0_SURROUND => Ok(ffmpeg_next::ChannelLayout::_5POINT0),
        vgmstream::ChannelMapping::_5POINT1 => Ok(ffmpeg_next::ChannelLayout::_5POINT1_BACK),
        vgmstream::ChannelMapping::_5POINT1_SURROUND => Ok(ffmpeg_next::ChannelLayout::_5POINT1),
        vgmstream::ChannelMapping::_7POINT1 => Ok(ffmpeg_next::ChannelLayout::_7POINT1_WIDE_BACK),
        vgmstream::ChannelMapping::_7POINT1_SURROUND => {
            Ok(ffmpeg_next::ChannelLayout::_7POINT1_WIDE)
        }
        _ => Err(AudioDecodeError::UnsupportedChannelLayout(layout).into()),
    }
}

/// Chooses the supported sample format that is closest to `wanted`.
///
/// An empty `supported` list means the encoder does not say which formats it supports.
fn choose_sample_fmt(supported: &[Sample], wanted: Sample) -> Sample {
    if supported.is_empty() || supported.contains(&wanted) {
        return wanted;
    }

    let is_float = |fmt: Sample| matches!(fmt.packed(), Sample::F32(_) | Sample::F64(_));

    // Order of preference:
    // 1. same sample type (packed or planar)
    // 2. same kind (integer or float)
    // 3. no loss of precision
    // 4. the closest size.
    let closest = *supported
        .iter()
        .min_by_key(|fmt| {
            (
                fmt.packed() != wanted.packed(),
                is_float(**fmt) != is_float(wanted),
                fmt.bytes() < wanted.bytes(),
                fmt.bytes().abs_diff(wanted.bytes()),
            )
        })
        .expect("supported is not empty");

    if closest.packed() == wanted.packed() {
        tracing::debug!(original = ?wanted, ?closest, "using the other sample layout");
    } else {
        tracing::warn!(original = ?wanted, ?supported, ?closest, "original sample format not supported, using closest");
    }

    closest
}

fn choose_sample_rate(supported: &[i32], wanted: i32) -> i32 {
    if supported.is_empty() || supported.contains(&wanted) {
        return wanted;
    }

    let closest = supported
        .iter()
        .copied()
        .filter(|&rate| rate > wanted)
        .min()
        .or_else(|| supported.iter().copied().max())
        .expect("supported is not empty");

    tracing::warn!(
        original = wanted,
        ?supported,
        closest,
        "original sample rate not supported, resampling"
    );

    closest
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::audio::fixtures::{TestDir, acb, awb, tone};
    use crate::util::init_test_logger;

    fn test_acb() -> Vec<u8> {
        acb(&awb(&[tone(440)]))
    }

    fn test_dir() -> TestDir {
        let dir = TestDir::new("test.acb");
        std::fs::write(&dir.input, test_acb()).unwrap();
        dir
    }

    fn open_test_encoder(
        dir: &TestDir,
        codec: &'static str,
        format: &'static str,
        options: Option<ffmpeg_next::Dictionary<'static>>,
    ) -> Result<Encoder<'static>> {
        Encoder::open(
            &dir.input,
            1,
            &dir.output,
            &EncoderOutputOptions {
                prefix: "test",
                codec,
                format,
                suffix: "",
                bit_rate: None,
                ffmpeg_options: options,
            },
        )
    }

    #[test]
    fn test_encoder_encode_resample() {
        init_test_logger();

        let dir = test_dir();
        let mut options = ffmpeg_next::Dictionary::new();
        options.set("ar", "48000");

        let encoder = open_test_encoder(&dir, "pcm_s16le", "wav", Some(options)).unwrap();
        assert_eq!(encoder.encoder.rate(), 48000);
        encoder.encode().unwrap();

        // 1 second of 16-bit stereo audio at 48 kHz, after the 78-byte header
        let len = std::fs::metadata(dir.output.join("test_1.wav")).unwrap().len();
        assert!((len - 78).abs_diff(48000 * 4) < 4 * 64, "unexpected output size {len}");
    }

    #[test]
    fn test_encoder_failure_leaves_no_file() {
        init_test_logger();

        let dir = test_dir();
        // pcm_s16le cannot be stored in an MP3 file
        let result = open_test_encoder(&dir, "pcm_s16le", "mp3", None).and_then(Encoder::encode);
        assert!(result.is_err());

        assert!(open_test_encoder(&dir, "pcm_s16le", "unknown_ext", None).is_err());

        assert_eq!(dir.output_names(), Vec::<String>::new());
    }

    #[test]
    fn test_encoder_same_output() {
        init_test_logger();

        let dir = test_dir();
        let output = dir.output.join("test_1.wav");
        open_test_encoder(&dir, "pcm_s16le", "wav", None).unwrap().encode().unwrap();
        let expected = std::fs::read(&output).unwrap();

        std::fs::write(&output, "old").unwrap();
        let encoders: Vec<_> =
            (0..4).map(|_| open_test_encoder(&dir, "pcm_s16le", "wav", None).unwrap()).collect();
        // an output that is not complete does not change the file
        drop(open_test_encoder(&dir, "pcm_s16le", "wav", None).unwrap());
        assert_eq!(std::fs::read(&output).unwrap(), b"old");

        for encoder in encoders {
            encoder.encode().unwrap();
            assert!(std::fs::read(&output).unwrap() == expected);
        }
        assert_eq!(dir.output_names(), ["test_1.wav"]);
    }

    #[test]
    fn test_encoder_faststart() {
        init_test_logger();

        // the muxer opens the output file again by its path
        let dir = test_dir();
        let mut options = ffmpeg_next::Dictionary::new();
        options.set("movflags", "+faststart");
        open_test_encoder(&dir, "aac", "m4a", Some(options)).unwrap().encode().unwrap();

        let data = std::fs::read(dir.output.join("test_1.m4a")).unwrap();
        let position = |name: &[u8]| data.windows(4).position(|w| w == name).unwrap();
        assert!(position(b"moov") < position(b"mdat"));
    }

    fn open_test_bytes_encoder(
        subsong_index: usize,
        codec: &'static str,
        format: &'static str,
    ) -> Result<Encoder<'static>> {
        Encoder::open_bytes(
            "test.acb",
            test_acb(),
            subsong_index,
            &EncoderOutputOptions {
                prefix: "test",
                codec,
                format,
                suffix: "",
                bit_rate: None,
                ffmpeg_options: None,
            },
        )
    }

    #[test]
    fn test_encoder_encode_to_vec() {
        init_test_logger();

        let dir = test_dir();
        open_test_encoder(&dir, "pcm_s16le", "wav", None).unwrap().encode().unwrap();
        let expected = std::fs::read(dir.output.join("test_1.wav")).unwrap();
        let wav = open_test_bytes_encoder(1, "pcm_s16le", "wav").unwrap().encode_to_vec().unwrap();
        assert!(wav == expected, "output in memory is not the same as the output file");

        let mp4 = open_test_bytes_encoder(1, "aac", "m4a").unwrap().encode_to_vec().unwrap();
        assert_eq!(&mp4[4..8], b"ftyp");
    }

    #[test]
    fn test_encoder_encode_to_vec_errors() {
        init_test_logger();

        assert!(open_test_bytes_encoder(2, "flac", "flac").is_err());

        let dir = test_dir();
        let file_encoder = open_test_encoder(&dir, "flac", "flac", None).unwrap();
        assert!(file_encoder.encode_to_vec().is_err());
        assert_eq!(dir.output_names(), Vec::<String>::new());

        assert!(open_test_bytes_encoder(1, "flac", "flac").unwrap().encode().is_err());
    }

    #[test]
    fn test_encoder_rejects_options() {
        init_test_logger();

        let open = |bit_rate, movflags: Option<&str>| {
            let mut options = ffmpeg_next::Dictionary::new();
            if let Some(movflags) = movflags {
                options.set("movflags", movflags);
            }
            Encoder::open_bytes(
                "test.acb",
                test_acb(),
                1,
                &EncoderOutputOptions {
                    prefix: "test",
                    codec: "aac",
                    format: "m4a",
                    suffix: "",
                    bit_rate,
                    ffmpeg_options: Some(options),
                },
            )
            .and_then(Encoder::encode_to_vec)
        };

        assert!(open(Some(192), None).is_err());
        assert!(open(usize::try_from(MIN_AAC_BIT_RATE).ok(), None).is_ok());
        assert!(open(None, Some("+faststart")).is_err());
        assert!(open(None, Some("+frag_keyframe+empty_moov")).is_ok());
    }

    #[test]
    fn test_output_name() {
        assert_eq!(output_name("test", "", 2), "test_2");
        assert_eq!(output_name("test", "a; b", 2), "a; b");

        let names = |count| vec!["0123456789"; count].join("; ");
        assert_eq!(output_name("test", &names(30), 1), names(16));
        // 3 bytes for each character
        assert_eq!(output_name("test", &"あ".repeat(80), 1), "あ".repeat(66));
        // the first name is empty
        let name = format!("; {}", "a".repeat(300));
        assert_eq!(output_name("test", &name, 1), name[..200]);
        // long prefix with empty stream name
        let fallback = output_name(&"p".repeat(250), "", 12);
        assert_eq!(fallback.len(), MAX_OUTPUT_NAME_LEN);
        assert!(fallback.ends_with("_12"));
    }

    #[test]
    fn test_choose_sample_fmt() {
        use ffmpeg_next::format::sample::Type::{Packed, Planar};

        let mp3 = [Sample::I32(Planar), Sample::F32(Planar), Sample::I16(Planar)];
        assert_eq!(choose_sample_fmt(&mp3, Sample::F32(Packed)), Sample::F32(Planar));
        assert_eq!(choose_sample_fmt(&mp3, Sample::I16(Packed)), Sample::I16(Planar));

        let flac = [Sample::I16(Packed), Sample::I32(Packed)];
        assert_eq!(choose_sample_fmt(&flac, Sample::F32(Packed)), Sample::I32(Packed));

        let aac = [Sample::F32(Planar)];
        assert_eq!(choose_sample_fmt(&aac, Sample::I16(Packed)), Sample::F32(Planar));

        assert_eq!(choose_sample_fmt(&[], Sample::I16(Packed)), Sample::I16(Packed));
    }

    #[test]
    fn test_choose_sample_rate() {
        let opus = [48000, 24000, 16000, 12000, 8000];
        assert_eq!(choose_sample_rate(&opus, 44100), 48000);
        assert_eq!(choose_sample_rate(&opus, 96000), 48000);
        assert_eq!(choose_sample_rate(&opus, 16000), 16000);
        assert_eq!(choose_sample_rate(&[], 44100), 44100);
    }
}
