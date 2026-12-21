//! WebAssembly component of the [`mltd`] library, made with [`wit_bindgen`].

#![warn(clippy::all, clippy::pedantic)]

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::LazyLock;

use mltd::decode::audio::encoder::{Encoder, EncoderOutputOptions};
use mltd::unity::rabex::RabexBundle;
use mltd::unity::{Bundle as _, Object, RabexExtractor};
use vgmstream::{SampleFormat, StreamFile, VgmStream};

use crate::bindings::exports::mltd::mltd::{audio, manifest, text, unity};

/// Code made by [`wit_bindgen`] from `wit/mltd.wit`.
#[allow(clippy::all, clippy::pedantic)]
mod bindings {
    wit_bindgen::generate!({ world: "mltd", path: "wit", pub_export_macro: true });
}

#[allow(clippy::needless_pass_by_value)] // used as `map_err(to_string)`
fn to_string(e: impl std::fmt::Display) -> String {
    e.to_string()
}

struct Component;

bindings::export!(Component with_types_in bindings);

impl text::Guest for Component {
    fn decrypt(cipher: Vec<u8>) -> Result<Vec<u8>, String> {
        mltd::decode::text::decrypt_text(&cipher).map_err(to_string)
    }

    fn encrypt(plaintext: Vec<u8>) -> Vec<u8> {
        mltd::decode::text::encrypt_text(&plaintext)
    }
}

/// A parsed manifest, the `manifest` resource.
pub struct Manifest(mltd::manifest::Manifest);

fn entry(name: &str, entry: &mltd::manifest::ManifestEntry) -> manifest::Entry {
    manifest::Entry {
        name: name.to_owned(),
        sha1: entry.0.clone(),
        filename: entry.1.clone(),
        size: entry.2 as u64,
    }
}

impl manifest::Guest for Component {
    type Manifest = Manifest;
}

impl manifest::GuestManifest for Manifest {
    fn parse(data: Vec<u8>) -> Result<manifest::Manifest, String> {
        let inner = mltd::manifest::Manifest::from_slice(&data).map_err(to_string)?;
        Ok(manifest::Manifest::new(Self(inner)))
    }

    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn asset_size(&self) -> u64 {
        self.0.asset_size()
    }

    fn entries(&self) -> Vec<manifest::Entry> {
        self.0.iter().map(|(name, e)| entry(name, e)).collect()
    }

    fn diff(&self, other: manifest::ManifestBorrow<'_>) -> manifest::Diff {
        let other = &other.get::<Self>().0;
        let diff = other.diff(&self.0);
        let list = |map: &HashMap<&String, &mltd::manifest::ManifestEntry, _>| {
            let mut list: Vec<_> = map.iter().map(|(name, e)| entry(name, e)).collect();
            list.sort_by(|a, b| a.name.cmp(&b.name));
            list
        };

        manifest::Diff {
            added: list(&diff.added),
            updated: list(&diff.updated),
            removed: list(&diff.removed),
        }
    }
}

/// Shared extractor, so that a [`Bundle`] can borrow it for `'static`.
static EXTRACTOR: LazyLock<RabexExtractor> = LazyLock::new(RabexExtractor::new);

/// A Unity asset bundle loaded in memory, the `bundle` resource.
pub struct Bundle(RabexBundle<'static>);

impl Bundle {
    fn object(&self, index: u32) -> Result<&Object, String> {
        let objects = self.0.objects();
        usize::try_from(index)
            .ok()
            .and_then(|i| objects.get(i))
            .ok_or_else(|| format!("object index {index} out of range"))
    }
}

impl unity::Guest for Component {
    type Bundle = Bundle;
}

impl unity::GuestBundle for Bundle {
    fn load(data: Vec<u8>) -> Result<unity::Bundle, String> {
        let inner = EXTRACTOR.load_bytes(data).map_err(to_string)?;
        Ok(unity::Bundle::new(Self(inner)))
    }

    fn objects(&self) -> Vec<unity::Object> {
        self.0
            .objects()
            .iter()
            .enumerate()
            .map(|(index, object)| unity::Object {
                index: u32::try_from(index).unwrap_or(u32::MAX),
                path_id: object.path_id,
                class: object.class.name().to_owned(),
                name: object.name.clone(),
                orig_path: object.orig_path.clone(),
            })
            .collect()
    }

    fn text(&self, index: u32) -> Result<Vec<u8>, String> {
        self.0.text(self.object(index)?).map_err(to_string)
    }

    fn texture_png(&self, index: u32) -> Result<Vec<u8>, String> {
        let image = self.0.texture(self.object(index)?).map_err(to_string)?;
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).map_err(to_string)?;
        Ok(png.into_inner())
    }
}

/// Opens `subsong` (from 1, or 0 for the first) of an audio file in memory.
fn open_audio(sf: &mut StreamFile, subsong: u32) -> Result<VgmStream, String> {
    let mut vgmstream = VgmStream::new().map_err(to_string)?;
    vgmstream.open(sf, subsong as usize).map_err(to_string)?;
    Ok(vgmstream)
}

impl audio::Guest for Component {
    fn streams(name: String, data: Vec<u8>) -> Result<Vec<audio::StreamInfo>, String> {
        let mut sf = StreamFile::from_bytes(&name, data).map_err(to_string)?;
        let count = open_audio(&mut sf, 0)?.format().map_err(to_string)?.subsong_count;

        // formats without subsongs report 0, and have one stream
        (1..=u32::try_from(count).unwrap_or(0).max(1))
            .map(|subsong| {
                let format = open_audio(&mut sf, subsong)?.format().map_err(to_string)?;
                Ok(audio::StreamInfo {
                    subsong,
                    name: format.stream_name,
                    channels: u32::try_from(format.channels).map_err(to_string)?,
                    sample_rate: u32::try_from(format.sample_rate).map_err(to_string)?,
                    samples: u64::try_from(format.stream_samples).map_err(to_string)?,
                })
            })
            .collect()
    }

    fn decode(name: String, data: Vec<u8>, subsong: u32) -> Result<audio::Pcm, String> {
        let mut sf = StreamFile::from_bytes(&name, data).map_err(to_string)?;
        let mut vgmstream = VgmStream::new().map_err(to_string)?;
        // same as no config, except the sample format
        vgmstream.setup(Some(&vgmstream::Config {
            disable_config_override: false,
            allow_play_forever: false,
            play_forever: false,
            ignore_loop: false,
            force_loop: false,
            really_force_loop: false,
            ignore_fade: false,
            loop_count: 0.0,
            fade_time: 0.0,
            fade_delay: 0.0,
            stereo_track: 0,
            auto_downmix_channels: 0,
            force_sfmt: SampleFormat::Float,
        }));
        vgmstream.open(&mut sf, subsong as usize).map_err(to_string)?;

        let format = vgmstream.format().map_err(to_string)?;
        if format.sample_format != SampleFormat::Float {
            return Err(format!("unexpected sample format {:?}", format.sample_format));
        }

        let mut samples = Vec::new();
        while !vgmstream.done() {
            let bytes = vgmstream.render().map_err(to_string)?;
            let (chunks, _) = bytes.as_chunks::<4>();
            samples.extend(chunks.iter().map(|b| f32::from_ne_bytes(*b)));
        }

        Ok(audio::Pcm {
            channels: u32::try_from(format.channels).map_err(to_string)?,
            sample_rate: u32::try_from(format.sample_rate).map_err(to_string)?,
            samples,
        })
    }

    fn encode(
        name: String,
        data: Vec<u8>,
        subsong: u32,
        options: audio::EncodeOptions,
    ) -> Result<Vec<u8>, String> {
        let output_options = EncoderOutputOptions {
            prefix: "output",
            codec: &options.codec,
            format: &options.format,
            append_index: false,
            bit_rate: options.bit_rate.map(usize::try_from).transpose().map_err(to_string)?,
            ffmpeg_options: None,
        };

        Encoder::open_bytes(&name, data, subsong as usize, &output_options)
            .and_then(Encoder::encode_to_vec)
            .map_err(to_string)
    }
}
