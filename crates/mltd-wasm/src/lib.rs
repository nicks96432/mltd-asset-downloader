//! WebAssembly component of the MLTD tools, made with [`wit_bindgen`].

// the code made by `wit_bindgen::generate!` and `export!` is unsafe
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::LazyLock;

use mltd_assets::manifest::ManifestEntry;
use mltd_unity::rabex::RabexBundle;
use mltd_unity::{Bundle as _, Object, RabexExtractor};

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
        mltd_decode::text::decrypt_text(&cipher).map_err(to_string)
    }

    fn encrypt(plaintext: Vec<u8>) -> Vec<u8> {
        mltd_decode::text::encrypt_text(&plaintext)
    }
}

/// A parsed manifest, the `manifest` resource.
pub struct Manifest(mltd_assets::manifest::Manifest);

fn entry(name: &str, entry: &ManifestEntry) -> manifest::Entry {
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
        let inner = mltd_assets::manifest::Manifest::from_slice(&data).map_err(to_string)?;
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
        let list = |map: &HashMap<&String, &ManifestEntry, _>| {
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

/// A Unity asset bundle loaded in memory.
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

impl audio::Guest for Component {
    fn streams(name: String, data: Vec<u8>) -> Result<Vec<audio::StreamInfo>, String> {
        let streams = mltd_decode::audio::streams(&name, data).map_err(to_string)?;

        streams
            .into_iter()
            .map(|stream| {
                Ok(audio::StreamInfo {
                    subsong: u32::try_from(stream.subsong).map_err(to_string)?,
                    name: stream.name,
                    channels: stream.channels,
                    sample_rate: stream.sample_rate,
                    samples: stream.samples,
                })
            })
            .collect()
    }

    fn decode(name: String, data: Vec<u8>, subsong: u32) -> Result<audio::Pcm, String> {
        let pcm =
            mltd_decode::audio::decode_pcm(&name, data, subsong as usize).map_err(to_string)?;

        Ok(audio::Pcm {
            channels: pcm.channels,
            sample_rate: pcm.sample_rate,
            samples: pcm.samples,
        })
    }
}
