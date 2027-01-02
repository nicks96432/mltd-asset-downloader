//! The `manifest` interface.

use std::collections::HashMap;

use mltd_assets::ErrorKind as AssetsErrorKind;
use mltd_assets::manifest::ManifestEntry;

use crate::Component;
use crate::bindings::exports::mltd::tools::manifest::{
    Diff, Entry, Error, ErrorKind, Guest, GuestManifest, Manifest as ManifestResource,
    ManifestBorrow,
};

impl From<mltd_assets::Error> for Error {
    fn from(error: mltd_assets::Error) -> Self {
        let kind = match error.kind() {
            AssetsErrorKind::Manifest => ErrorKind::InvalidData,
            _ => ErrorKind::Other,
        };

        Self { kind, message: error.to_string() }
    }
}

/// A parsed manifest, the `manifest` resource.
pub struct Manifest(mltd_assets::manifest::Manifest);

fn entry(name: &str, entry: &ManifestEntry) -> Entry {
    Entry {
        name: name.to_owned(),
        sha1: entry.0.clone(),
        filename: entry.1.clone(),
        size: entry.2 as u64,
    }
}

impl Guest for Component {
    type Manifest = Manifest;
}

impl GuestManifest for Manifest {
    fn parse(data: Vec<u8>) -> Result<ManifestResource, Error> {
        let inner = mltd_assets::manifest::Manifest::from_slice(&data)?;
        Ok(ManifestResource::new(Self(inner)))
    }

    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn asset_size(&self) -> u64 {
        self.0.asset_size()
    }

    fn entries(&self) -> Vec<Entry> {
        self.0.iter().map(|(name, e)| entry(name, e)).collect()
    }

    fn diff(&self, other: ManifestBorrow<'_>) -> Diff {
        let other = &other.get::<Self>().0;
        let diff = other.diff(&self.0);
        let list = |map: &HashMap<&String, &ManifestEntry, _>| {
            let mut list: Vec<_> = map.iter().map(|(name, e)| entry(name, e)).collect();
            list.sort_by(|a, b| a.name.cmp(&b.name));
            list
        };

        Diff {
            added: list(&diff.added),
            updated: list(&diff.updated),
            removed: list(&diff.removed),
        }
    }
}
