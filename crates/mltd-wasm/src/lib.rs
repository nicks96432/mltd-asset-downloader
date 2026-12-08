//! WebAssembly bindings of the [`mltd`] library, made with [`wasm_bindgen`].
//!
//! Build it for `wasm32-unknown-unknown`, then run `wasm-bindgen` on the output:
//!
//! ```sh
//! cargo build -p mltd-wasm --release --target wasm32-unknown-unknown
//! wasm-bindgen --target web --out-dir pkg target/wasm32-unknown-unknown/release/mltd_wasm.wasm
//! ```

#![warn(unsafe_code, clippy::all, clippy::pedantic)]

use std::io::Cursor;
use std::sync::LazyLock;

use js_sys::{Array, BigInt, Object as JsObject, Reflect};
use mltd::asset::{Asset, AssetInfo, Platform};
use mltd::net::{AssetVersion, MatsuriApiClient};
use mltd::unity::rabex::RabexBundle;
use mltd::unity::{Bundle as _, Object, RabexExtractor};
use wasm_bindgen::prelude::*;

/// Shared extractor, so that a [`Bundle`] can borrow it for `'static`.
static EXTRACTOR: LazyLock<RabexExtractor> = LazyLock::new(RabexExtractor::new);

#[allow(clippy::needless_pass_by_value)] // used as `map_err(to_js)`
fn to_js(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

fn set(object: &JsObject, key: &str, value: impl Into<JsValue>) {
    Reflect::set(object, &key.into(), &value.into()).expect("object should be extensible");
}

/// Decrypts an encrypted MLTD text asset.
///
/// # Errors
///
/// Throws if the data is not a valid cipher text.
#[wasm_bindgen(js_name = decryptText)]
pub fn decrypt_text(cipher: &[u8]) -> Result<Vec<u8>, JsError> {
    mltd::decode::text::decrypt_text(cipher).map_err(to_js)
}

/// Encrypts a text in the same way as MLTD text assets.
#[wasm_bindgen(js_name = encryptText)]
#[must_use]
pub fn encrypt_text(plaintext: &[u8]) -> Vec<u8> {
    mltd::decode::text::encrypt_text(plaintext)
}

/// Asset version information from the matsurihi.me API.
#[wasm_bindgen]
pub struct AssetVersionInfo(AssetVersion);

#[wasm_bindgen]
impl AssetVersionInfo {
    /// Asset version.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn version(&self) -> u64 {
        self.0.version
    }

    /// Manifest filename on the MLTD asset server.
    #[wasm_bindgen(getter, js_name = manifestFilename)]
    #[must_use]
    pub fn manifest_filename(&self) -> String {
        self.0.manifest_filename.clone()
    }

    /// Delivery date and time.
    #[wasm_bindgen(getter, js_name = updatedAt)]
    #[must_use]
    pub fn updated_at(&self) -> String {
        self.0.updated_at.clone()
    }
}

/// Gets the latest asset version.
///
/// # Errors
///
/// Throws if the request to the matsurihi.me API fails.
#[wasm_bindgen(js_name = latestAssetVersion)]
pub async fn latest_asset_version() -> Result<AssetVersionInfo, JsError> {
    MatsuriApiClient::new().latest_asset_version().await.map(AssetVersionInfo).map_err(to_js)
}

/// Gets the information of the specified asset version.
///
/// # Errors
///
/// Throws if the request to the matsurihi.me API fails.
#[wasm_bindgen(js_name = getAssetVersion)]
pub async fn get_asset_version(version: u64) -> Result<AssetVersionInfo, JsError> {
    MatsuriApiClient::new().get_asset_version(version).await.map(AssetVersionInfo).map_err(to_js)
}

/// Downloads an asset from the MLTD asset server.
///
/// `platform` is `"android"` or `"ios"`.
///
/// # Errors
///
/// Throws if the platform is unknown or the download fails.
#[wasm_bindgen(js_name = downloadAsset)]
pub async fn download_asset(
    filename: String,
    platform: String,
    version: &AssetVersionInfo,
) -> Result<Vec<u8>, JsError> {
    let platform: Platform = platform.parse().map_err(to_js)?;
    let info = AssetInfo { filename, platform, version: version.0.clone() };
    let asset = Asset::download(info, None).await.map_err(to_js)?;
    Ok(asset.data.into_owned())
}

/// An MLTD asset manifest.
#[wasm_bindgen]
pub struct Manifest(mltd::manifest::Manifest);

#[wasm_bindgen]
impl Manifest {
    /// Parses a manifest from its `MessagePack` data.
    ///
    /// # Errors
    ///
    /// Throws if the data is not a valid manifest.
    #[wasm_bindgen(constructor)]
    pub fn new(data: &[u8]) -> Result<Manifest, JsError> {
        mltd::manifest::Manifest::from_slice(data).map(Self).map_err(to_js)
    }

    /// Number of entries.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn length(&self) -> usize {
        self.0.len()
    }

    /// Total size of all assets in bytes.
    #[wasm_bindgen(getter, js_name = assetSize)]
    #[must_use]
    pub fn asset_size(&self) -> usize {
        self.0.asset_size()
    }

    /// Gets all entries as a `Map` from the asset name to `[sha1, filename, size]`.
    ///
    /// # Errors
    ///
    /// Throws if the conversion to a JavaScript value fails.
    pub fn entries(&self) -> Result<JsValue, JsError> {
        serde_wasm_bindgen::to_value(&*self.0).map_err(to_js)
    }

    /// Computes the difference from `other`, as `{ added, updated, removed }` of `Map`s.
    ///
    /// # Errors
    ///
    /// Throws if the conversion to a JavaScript value fails.
    pub fn diff(&self, other: &Manifest) -> Result<JsValue, JsError> {
        serde_wasm_bindgen::to_value(&self.0.diff(&other.0)).map_err(to_js)
    }
}

/// A Unity asset bundle loaded in memory.
#[wasm_bindgen]
pub struct Bundle(RabexBundle<'static>);

#[wasm_bindgen]
impl Bundle {
    /// Loads an Unity asset bundle from its data.
    ///
    /// # Errors
    ///
    /// Throws if the data is not a valid Unity asset bundle.
    #[wasm_bindgen(constructor)]
    pub fn new(data: Vec<u8>) -> Result<Bundle, JsError> {
        EXTRACTOR.load_bytes(data).map(Self).map_err(to_js)
    }

    /// Lists the objects as `{ index, pathId, class, name, origPath }`.
    ///
    /// Pass `index` to the other methods to read the object.
    #[must_use]
    pub fn objects(&self) -> Array {
        self.0
            .objects()
            .iter()
            .enumerate()
            .map(|(index, object)| {
                let o = JsObject::new();
                set(&o, "index", index);
                set(&o, "pathId", BigInt::from(object.path_id));
                set(&o, "class", object.class.name());
                set(&o, "name", object.name.as_str());
                set(&o, "origPath", object.orig_path.clone());
                o
            })
            .collect()
    }

    fn object(&self, index: usize) -> Result<&Object, JsError> {
        self.0
            .objects()
            .get(index)
            .ok_or_else(|| JsError::new(&format!("object index {index} out of range")))
    }

    /// Reads the content of a `TextAsset`.
    ///
    /// # Errors
    ///
    /// Throws if the object is not a `TextAsset` or cannot be read.
    pub fn text(&self, index: usize) -> Result<Vec<u8>, JsError> {
        self.0.text(self.object(index)?).map_err(to_js)
    }

    /// Reads a `Texture2D` and encodes it as PNG.
    ///
    /// # Errors
    ///
    /// Throws if the object is not a `Texture2D`, or cannot be read or encoded.
    #[wasm_bindgen(js_name = texturePng)]
    pub fn texture_png(&self, index: usize) -> Result<Vec<u8>, JsError> {
        let image = self.0.texture(self.object(index)?).map_err(to_js)?;
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).map_err(to_js)?;
        Ok(png.into_inner())
    }
}
