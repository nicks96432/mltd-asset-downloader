//! Extractor backed by the pure Rust [`rabex`] crate.

use std::borrow::Cow;
use std::fmt::{Debug, Formatter};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use ahash::{HashMap, HashMapExt};
use image::DynamicImage;
use mltd_util::sanitize_path;
use rabex::files::SerializedFile;
use rabex::files::bundlefile::{BundleFileReader, ExtractionConfig};
use rabex::files::serializedfile::ObjectInfo;
use rabex::files::unityfile::FileEntry;
use rabex::objects::ClassId;
use rabex::serde_typetree;
use rabex::tpk::TpkTypeTreeBlob;
use rabex::typetree::TypeTreeProvider as RabexProvider;
use rabex::typetree::typetree_cache::sync::TypeTreeCache;
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::bundle_error::BundleError;
use crate::error::{Repr, Result};
use crate::float::Float;
use crate::texture::{Bytes, Int, TextureError, decode_texture};
use crate::typetree::{
    Script, Sources, TypeTreeError, TypeTreeNode, TypeTreeProvider, UnityVersion, validate_tree,
};
use crate::{Bundle, Class, Extractor, Object, Rect, Sprite};

type TypeTrees = TypeTreeCache<Sources>;

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct Named {
    #[serde(default)]
    m_Name: String,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct PPtrData {
    m_FileID: i32,
    m_PathID: i64,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct ScriptPointer {
    m_Script: PPtrData,
}

#[derive(Deserialize)]
#[allow(non_snake_case, clippy::struct_field_names)]
struct MonoScriptData {
    m_ClassName: String,
    m_Namespace: String,
    m_AssemblyName: String,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct ContainerEntry {
    asset: PPtrData,
    preloadIndex: i32,
    preloadSize: i32,
}

#[derive(Deserialize)]
#[allow(non_snake_case, clippy::struct_field_names)]
struct AssetBundleData {
    #[serde(default)]
    m_Name: String,
    m_PreloadTable: Vec<PPtrData>,
    m_Container: Vec<(String, ContainerEntry)>,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct TextAssetData {
    m_Script: Bytes,
}

#[derive(Default, Deserialize)]
struct StreamingInfo {
    #[serde(default)]
    offset: Int,
    #[serde(default)]
    size: Int,
    #[serde(default)]
    path: String,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct Texture2DData {
    m_Width: Int,
    m_Height: Int,
    m_TextureFormat: Int,
    #[serde(rename = "image data", default)]
    image_data: Bytes,
    #[serde(default)]
    m_StreamData: StreamingInfo,
}

#[derive(Deserialize)]
struct RectData {
    x: Float,
    y: Float,
    width: Float,
    height: Float,
}

#[derive(Deserialize)]
struct SpriteRenderData {
    texture: PPtrData,
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct SpriteData {
    m_Rect: RectData,
    m_RD: SpriteRenderData,
}

/// Reads the asset bundle object of a serialized file, if it has one.
fn read_asset_bundle(
    type_trees: &TypeTrees,
    file: &SerializedFile,
    data: &[u8],
) -> Option<AssetBundleData> {
    let Some(info) = file.objects().find(|o| o.m_ClassID == ClassId::AssetBundle) else {
        tracing::debug!("serialized file has no AssetBundle object, container paths are unknown");
        return None;
    };

    match file.read(info, type_trees, &mut Cursor::new(data)) {
        Ok(bundle) => Some(bundle),
        Err(e) => {
            tracing::warn!(
                error = &e as &dyn std::error::Error,
                "failed to read asset bundle container"
            );
            None
        }
    }
}

/// Maps path ids to the container (original) path of the asset bundle.
fn container_paths(bundle: &AssetBundleData) -> HashMap<i64, String> {
    let mut paths = HashMap::new();

    // the asset the entry points to takes priority over assets that are only preloaded by it
    for (path, entry) in &bundle.m_Container {
        if entry.asset.m_FileID == 0 {
            paths.entry(entry.asset.m_PathID).or_insert_with(|| sanitize_path(path));
        }
    }
    for (path, entry) in &bundle.m_Container {
        let (Ok(start), Ok(len)) =
            (usize::try_from(entry.preloadIndex), usize::try_from(entry.preloadSize))
        else {
            continue;
        };
        let range = bundle.m_PreloadTable.iter().skip(start).take(len);
        for ptr in range.filter(|p| p.m_FileID == 0) {
            paths.entry(ptr.m_PathID).or_insert_with(|| sanitize_path(path));
        }
    }

    paths
}

/// Lists the objects of the serialized file `collection`.
fn list_objects(
    type_trees: &TypeTrees,
    collection: usize,
    file: &SerializedFile,
    data: &[u8],
    asset_bundle: Option<&AssetBundleData>,
) -> Vec<Object> {
    let container = asset_bundle.map(container_paths).unwrap_or_default();

    let mut objects = Vec::new();
    for object in file.objects() {
        let class = object.m_ClassID.name().unwrap_or_default();
        let name = if object.m_ClassID == ClassId::AssetBundle {
            asset_bundle.map(|b| b.m_Name.clone()).unwrap_or_default()
        } else {
            match file.read::<Named>(object, type_trees, &mut Cursor::new(data)) {
                Ok(named) => named.m_Name,
                Err(e) => {
                    tracing::debug!(error = ?e, path_id = object.m_PathID, class, "cannot read name");
                    String::new()
                }
            }
        };

        let orig_path = if object.m_ClassID == ClassId::AssetBundle {
            None
        } else {
            container.get(&object.m_PathID).cloned()
        };

        objects.push(Object::new(
            collection,
            object.m_PathID,
            Class::from_name(class),
            name,
            orig_path,
        ));
    }

    objects
}

/// A serialized file inside a bundle.
struct Collection {
    /// Name of the file in the bundle.
    name: String,
    /// Decompressed bytes of the serialized file.
    data: Vec<u8>,
    file: SerializedFile,
}

/// Extractor that reads bundles with the [`rabex`] crate.
///
/// Clones share the type trees.
#[derive(Clone)]
pub struct RabexExtractor {
    type_trees: Arc<TypeTrees>,
}

impl Debug for RabexExtractor {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RabexExtractor").finish_non_exhaustive()
    }
}

impl Default for RabexExtractor {
    fn default() -> Self {
        Self::new()
    }
}

impl RabexExtractor {
    /// Creates a new extractor with the embedded type tree database.
    ///
    /// # Example
    ///
    /// ```
    /// use mltd_unity::RabexExtractor;
    ///
    /// let extractor = RabexExtractor::new();
    /// ```
    #[must_use]
    pub fn new() -> Self {
        Self::from_provider(None)
    }

    /// Creates a new extractor that gets the type trees of stripped bundles from `provider`.
    ///
    /// The embedded type tree database is used if the provider does not have a type tree.
    ///
    /// # Example
    ///
    /// ```
    /// use std::borrow::Cow;
    /// use std::collections::HashMap;
    ///
    /// use mltd_unity::RabexExtractor;
    /// use mltd_unity::typetree::{ClassId, Script, TypeTreeNode, TypeTreeProvider, UnityVersion};
    ///
    /// /// Type trees of the scripts by the name of the class.
    /// struct ScriptTypeTrees(HashMap<String, TypeTreeNode>);
    ///
    /// impl TypeTreeProvider for ScriptTypeTrees {
    ///     fn type_tree(
    ///         &self,
    ///         _: ClassId,
    ///         script: Option<&Script>,
    ///         _: &UnityVersion,
    ///     ) -> Option<Cow<'_, TypeTreeNode>> {
    ///         self.0.get(&script?.class_name).map(Cow::Borrowed)
    ///     }
    /// }
    ///
    /// let extractor = RabexExtractor::with_type_trees(ScriptTypeTrees(HashMap::new()));
    /// ```
    #[must_use]
    pub fn with_type_trees(provider: impl TypeTreeProvider + Send + Sync + 'static) -> Self {
        Self::from_provider(Some(Box::new(provider)))
    }

    fn from_provider(provider: Option<Box<dyn TypeTreeProvider + Send + Sync>>) -> Self {
        let sources = Sources { provider, embedded: TpkTypeTreeBlob::embedded() };

        Self { type_trees: Arc::new(TypeTreeCache::new(sources)) }
    }

    /// Creates `count` extractors sharing one type tree database.
    ///
    /// # Example
    ///
    /// ```
    /// use mltd_unity::RabexExtractor;
    ///
    /// let extractors = RabexExtractor::pool(4);
    /// assert_eq!(extractors.len(), 4);
    /// ```
    #[must_use]
    pub fn pool(count: usize) -> Vec<Self> {
        vec![Self::new(); count]
    }

    /// Loads a Unity asset bundle from bytes in memory.
    ///
    /// # Errors
    ///
    /// This method fails if the bytes are not a valid Unity asset bundle.
    ///
    /// # Example
    ///
    /// ```
    /// use mltd_unity::{Bundle, RabexExtractor};
    ///
    /// let bytes = std::fs::read("../../tests/test_text.unity3d").unwrap();
    /// let extractor = RabexExtractor::new();
    /// let bundle = extractor.load_bytes(bytes).unwrap();
    /// assert!(!bundle.objects().is_empty());
    /// ```
    pub fn load_bytes(&self, bytes: Vec<u8>) -> Result<RabexBundle> {
        RabexBundle::from_bytes(self, bytes, None)
    }
}

impl Extractor for RabexExtractor {
    type Bundle<'a> = RabexBundle;

    fn load(&mut self, path: &Path) -> Result<RabexBundle> {
        RabexBundle::open(self, path)
    }
}

/// A bundle loaded by [`RabexExtractor`].
///
/// It shares the type trees with the extractor, so it can outlive the extractor.
pub struct RabexBundle {
    type_trees: Arc<TypeTrees>,
    reader: BundleFileReader<Cursor<Vec<u8>>>,
    collections: Vec<Collection>,
    objects: Vec<Object>,
}

impl RabexBundle {
    fn open(extractor: &RabexExtractor, path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).map_err(|e| Repr::io("read bundle", Some(path), e))?;
        Self::from_bytes(extractor, bytes, Some(path))
    }

    fn from_bytes(extractor: &RabexExtractor, bytes: Vec<u8>, path: Option<&Path>) -> Result<Self> {
        let type_trees = extractor.type_trees.as_ref();
        let input = path.map(|path| tracing::field::display(path.display()));
        tracing::trace!(input, bytes = bytes.len(), "opening bundle");
        // rabex panics on the other signatures (UnityWeb, UnityRaw, ...) instead of returning an error
        if !bytes.starts_with(b"UnityFS\0") {
            return Err(BundleError::NotUnityFs.into());
        }
        let len = bytes.len() as u64;
        let config = ExtractionConfig::default().assume_recent_unity();
        let reader = BundleFileReader::from_reader(Cursor::new(bytes), &config)
            .map_err(|e| BundleError::corrupted("parse bundle", e))?;

        // resources are decompressed on demand, so a truncated bundle has to be rejected here
        let compressed = reader
            .blocks()
            .iter()
            .try_fold(0_u64, |acc, b| acc.checked_add(u64::from(b.compressed_size)))
            .ok_or(BundleError::Truncated("bundle"))?;
        if reader.reader.position().saturating_add(compressed) > len {
            return Err(BundleError::Truncated("bundle").into());
        }

        let mut collections = Vec::new();
        let mut objects = Vec::new();
        for entry in reader.serialized_files() {
            let data = reader
                .read_at_entry(entry)
                .map_err(|e| Repr::io("decompress bundle file", path, e))?;

            let file = SerializedFile::from_reader(&mut Cursor::new(&data))
                .map_err(|e| BundleError::corrupted("parse serialized file", e))?;
            let asset_bundle = read_asset_bundle(type_trees, &file, &data);

            let listed =
                list_objects(type_trees, collections.len(), &file, &data, asset_bundle.as_ref());
            tracing::debug!(
                collection = collections.len(),
                entry = entry.path,
                bytes = data.len(),
                objects = listed.len(),
                has_container = asset_bundle.is_some(),
                "read serialized file"
            );

            objects.extend(listed);
            collections.push(Collection { name: entry.path.clone(), data, file });
        }

        Ok(Self { type_trees: Arc::clone(&extractor.type_trees), reader, collections, objects })
    }

    /// Gets the serialized file of an object, and the information about the object.
    fn find(&self, object: &Object) -> Result<(&Collection, &ObjectInfo)> {
        let not_found = || BundleError::ObjectNotFound(object.path_id);
        let collection = self.collections.get(object.collection).ok_or_else(not_found)?;
        let info = collection.file.get_object_info(object.path_id).ok_or_else(not_found)?;

        Ok((collection, info))
    }

    /// Same as [`Self::find`], but makes sure that the object is a `MonoBehaviour`.
    fn find_mono_behaviour(
        &self,
        object: &Object,
        as_: &'static str,
    ) -> Result<(&Collection, &ObjectInfo)> {
        let (collection, info) = self.find(object)?;
        if info.m_ClassID != ClassId::MonoBehaviour {
            return Err(BundleError::UnsupportedClass(object.class.to_string(), as_).into());
        }

        Ok((collection, info))
    }

    /// Reads and deserializes an object.
    fn read<T: DeserializeOwned>(&self, object: &Object, what: &'static str) -> Result<T> {
        let (collection, info) = self.find(object)?;

        collection
            .file
            .read(info, &*self.type_trees, &mut Cursor::new(&collection.data))
            .map_err(|e| BundleError::corrupted(what, e).into())
    }

    /// Reads a `MonoBehaviour`.
    ///
    /// `T` must be a struct or a map, for example a struct that has some of the fields of the
    /// script. The names of the fields are the names in the script. All objects also have the fields
    /// `m_GameObject`, `m_Enabled`, `m_Script` and `m_Name`.
    ///
    /// The type tree comes from the bundle, and it has the fields of the script. If the bundle does
    /// not have type trees, the type tree comes from the [`TypeTreeProvider`] of the extractor. If the
    /// provider does not know the script, the type tree is sufficient only for scripts without fields.
    ///
    /// # Errors
    ///
    /// This method fails in these conditions:
    ///
    /// - The object is not a `MonoBehaviour`, or it is not from this bundle.
    /// - The type tree does not describe all the data of the object. The kind of the error is
    ///   [`ErrorKind::TypeTree`](crate::ErrorKind::TypeTree). This occurs if the bundle does not have
    ///   type trees, and the provider does not know the script.
    /// - The data of the object does not agree with `T`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use mltd_unity::{Bundle, Class, RabexExtractor};
    /// use serde::Deserialize;
    ///
    /// #[derive(Deserialize)]
    /// struct Player {
    ///     speed: f32,
    /// }
    ///
    /// let extractor = RabexExtractor::new();
    /// let bundle = extractor.load_bytes(std::fs::read("player.unity3d").unwrap()).unwrap();
    /// for object in bundle.objects() {
    ///     if object.class == Class::MonoBehaviour {
    ///         let player: Player = bundle.mono_behaviour(object).unwrap();
    ///         println!("{}", player.speed);
    ///     }
    /// }
    /// ```
    pub fn mono_behaviour<T: DeserializeOwned>(&self, object: &Object) -> Result<T> {
        let (collection, info) = self.find_mono_behaviour(object, "MonoBehaviour")?;

        let provider = ScriptTypeTrees { bundle: self, collection, info };
        let tree = collection
            .file
            .get_typetree_for(info, &provider)
            .map_err(|source| TypeTreeError::NotFound { path_id: info.m_PathID, source })?;
        validate_tree(&tree)?;

        let start = usize::try_from(info.m_Offset).ok();
        let data = start
            .zip(usize::try_from(info.m_Size).ok())
            .and_then(|(start, size)| collection.data.get(start..start.checked_add(size)?))
            .ok_or(BundleError::Truncated("object"))?;
        // an object is aligned in the file, so the alignment of its fields does not change
        let mut reader = Cursor::new(data);
        let endianness = collection.file.m_Header.m_Endianess;
        let value = serde_typetree::from_reader_endianed(&mut reader, &tree, endianness)
            .map_err(|e| BundleError::corrupted("read MonoBehaviour", e))?;

        if reader.position() < data.len() as u64 {
            let (read, size) = (reader.position(), data.len());
            return Err(TypeTreeError::Mismatch { path_id: info.m_PathID, read, size }.into());
        }

        Ok(value)
    }

    /// Gets the script of the `MonoBehaviour` object `info` in `collection`.
    ///
    /// Returns [`None`] if the object has no script, or if the script is not in this bundle.
    fn read_script(&self, collection: &Collection, info: &ObjectInfo) -> Result<Option<Script>> {
        let Some((collection, script)) = self.find_script(collection, info)? else {
            return Ok(None);
        };
        let script: MonoScriptData = collection
            .file
            .read(script, &*self.type_trees, &mut Cursor::new(&collection.data))
            .map_err(|e| BundleError::corrupted("read MonoScript", e))?;

        Ok(Some(Script {
            assembly_name: script.m_AssemblyName,
            namespace: script.m_Namespace,
            class_name: script.m_ClassName,
        }))
    }

    /// Finds the `MonoScript` object that the `MonoBehaviour` object `info` in `collection` uses.
    fn find_script<'a>(
        &'a self,
        collection: &'a Collection,
        info: &ObjectInfo,
    ) -> Result<Option<(&'a Collection, &'a ObjectInfo)>> {
        // the file usually has the pointer in its metadata, and then it is not necessary to read the
        // object, which can be large
        let (file_id, path_id) = if let Some(pointer) = collection.file.script_type(info) {
            (pointer.m_FileID.value(), pointer.m_PathID)
        } else {
            let ScriptPointer { m_Script: pointer } = collection
                .file
                .read(info, &*self.type_trees, &mut Cursor::new(&collection.data))
                .map_err(|e| BundleError::corrupted("read the script pointer", e))?;
            (pointer.m_FileID, pointer.m_PathID)
        };

        let find_collection = || match usize::try_from(file_id).ok()?.checked_sub(1) {
            None => Some(collection),
            Some(index) => {
                // for example, `archive:/CAB-1/CAB-1` or `globalgamemanagers.assets`
                let path = collection.file.m_Externals.get(index)?.pathName.as_str();
                let name = path.rsplit('/').next().unwrap_or_default();
                self.collections.iter().find(|c| c.name.eq_ignore_ascii_case(name))
            }
        };

        Ok(find_collection().and_then(|collection| {
            let script = collection.file.get_object_info(path_id)?;
            (script.m_ClassID == ClassId::MonoScript).then_some((collection, script))
        }))
    }

    /// Makes sure that the object is of the `expected` class.
    fn check_class(object: &Object, expected: &Class, as_: &'static str) -> Result<()> {
        if object.class == *expected {
            return Ok(());
        }

        Err(BundleError::UnsupportedClass(object.class.to_string(), as_).into())
    }

    /// Reads `size` bytes at `offset` of a non-serialized file, decompressing only the blocks
    /// covering them.
    fn read_resource(&self, name: &str, offset: i64, size: i64) -> Result<Vec<u8>> {
        let entry =
            self.reader.file(name).ok_or_else(|| BundleError::ResourceNotFound(name.to_owned()))?;

        if entry.flags & FileEntry::FLAG_SERIALIZEDFILE != 0 {
            return Err(BundleError::NotAResource(name.to_owned()).into());
        }

        tracing::trace!(name, offset, size, "reading streamed resource");

        let out_of_range = || BundleError::ResourceOutOfRange;
        if offset < 0 || size < 0 || offset.checked_add(size).is_none_or(|end| end > entry.size) {
            return Err(out_of_range().into());
        }
        let start = entry.offset.checked_add(offset).ok_or_else(out_of_range)?;
        let range = FileEntry { offset: start, size, flags: entry.flags, path: entry.path.clone() };

        let data = self
            .reader
            .read_at_entry(&range)
            .map_err(|e| Repr::io("decompress bundle file", None, e))?;
        if usize::try_from(size).ok() != Some(data.len()) {
            return Err(BundleError::Truncated("streaming data").into());
        }

        Ok(data)
    }
}

/// The type trees for one `MonoBehaviour` object, if the bundle does not have them.
struct ScriptTypeTrees<'a> {
    bundle: &'a RabexBundle,
    collection: &'a Collection,
    info: &'a ObjectInfo,
}

impl RabexProvider for ScriptTypeTrees<'_> {
    fn get_typetree_node(
        &self,
        class_id: ClassId,
        target_version: &UnityVersion,
    ) -> Option<Cow<'_, TypeTreeNode>> {
        let type_trees = &self.bundle.type_trees;

        type_trees
            .inner
            .provider
            .as_ref()
            .and_then(|provider| {
                let script = self
                    .bundle
                    .read_script(self.collection, self.info)
                    .inspect_err(|e| {
                        let path_id = self.info.m_PathID;
                        tracing::debug!(error = ?e, path_id, "cannot read the script of the object");
                    })
                    .ok()??;
                provider.type_tree(class_id, Some(&script), target_version)
            })
            .or_else(|| type_trees.get_typetree_node(class_id, target_version))
    }
}

impl Bundle for RabexBundle {
    fn objects(&self) -> &[Object] {
        &self.objects
    }

    fn text(&self, object: &Object) -> Result<Vec<u8>> {
        Self::check_class(object, &Class::TextAsset, "text")?;

        let text: TextAssetData = self.read(object, "read TextAsset")?;

        Ok(text.m_Script.0)
    }

    fn texture(&self, object: &Object) -> Result<DynamicImage> {
        Self::check_class(object, &Class::Texture2D, "texture")?;

        let texture: Texture2DData = self.read(object, "read Texture2D")?;

        let stream = &texture.m_StreamData;
        if stream.size.0 < 0 {
            return Err(BundleError::ResourceOutOfRange.into());
        }
        let streamed;
        let data = if stream.size.0 > 0 {
            let name = stream.path.rsplit('/').next().unwrap_or_default();
            streamed = self.read_resource(name, stream.offset.0, stream.size.0)?;
            &streamed
        } else {
            &texture.image_data.0
        };

        tracing::trace!(
            name = object.name,
            format = texture.m_TextureFormat.0,
            width = texture.m_Width.0,
            height = texture.m_Height.0,
            streamed = stream.size.0 > 0,
            bytes = data.len(),
            "decoding texture"
        );

        let dimension =
            |v: Int| u32::try_from(v.0).map_err(|e| BundleError::corrupted("read texture size", e));
        let mut image = decode_texture(
            i32::try_from(texture.m_TextureFormat.0)
                .map_err(|e| BundleError::corrupted("read texture format", e))?,
            dimension(texture.m_Width)?,
            dimension(texture.m_Height)?,
            data,
        )
        .map_err(|e| match e {
            TextureError::UnsupportedFormat(format) => {
                BundleError::UnsupportedTextureFormat(format)
            }
            e @ TextureError::Invalid(_) => BundleError::corrupted("decode Texture2D", e),
        })?;

        // Unity textures are bottom-up
        image::imageops::flip_vertical_in_place(&mut image);

        Ok(DynamicImage::ImageRgba8(image))
    }

    fn sprite(&self, object: &Object) -> Result<Sprite> {
        Self::check_class(object, &Class::Sprite, "sprite")?;

        let sprite: SpriteData = self.read(object, "read Sprite")?;
        let rect = sprite.m_Rect;

        Ok(Sprite {
            texture_id: sprite.m_RD.texture.m_PathID,
            rect: Rect {
                x: rect.x.to_u32()?,
                y: rect.y.to_u32()?,
                width: rect.width.to_u32()?,
                height: rect.height.to_u32()?,
            },
        })
    }

    fn script(&self, object: &Object) -> Result<Option<Script>> {
        let (collection, info) = self.find_mono_behaviour(object, "script")?;

        self.read_script(collection, info)
    }
}

#[cfg(test)]
mod mono_tests;

#[cfg(test)]
mod tests {
    use rabex::files::unityfile::FileEntry;

    use super::{RabexBundle, RabexExtractor};
    use crate::{Bundle, Class, Extractor, Object, init_test_logger};

    struct TestCase {
        path: &'static str,
        object_count: usize,
        object: Object,
    }

    fn test_cases() -> [TestCase; 3] {
        let object = |path_id, class, name: &str, orig_path: &str| {
            Object::new(0, path_id, class, name.to_owned(), Some(orig_path.to_owned()))
        };

        [
            TestCase {
                path: concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/test_acb_awb.unity3d"),
                object_count: 3,
                object: object(
                    -0x6cf7_7bfb_5b55_db24,
                    Class::TextAsset,
                    "drama_mtg06_01.acb",
                    "assets/imas/resources/adx2/drama/drama_mtg06_01.acb.bytes",
                ),
            },
            TestCase {
                path: concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/test_image.unity3d"),
                object_count: 14,
                object: object(
                    0x5c6b_8a21_bcbc_972e,
                    Class::Texture2D,
                    "014mir0011_0",
                    "assets/imas/resources/card/014mir0011_0.png",
                ),
            },
            TestCase {
                path: concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/test_text.unity3d"),
                object_count: 2,
                object: object(
                    0x7aa6_cd6c_f238_30a9,
                    Class::TextAsset,
                    "card_blst_014mir0034_zh.gtx",
                    "assets/imas/resources/textassets/zh/commu/card/card_blst_014mir0034_zh.gtx.bytes",
                ),
            },
        ]
    }

    fn texture_bundle(extractor: &mut RabexExtractor) -> (RabexBundle, Object) {
        let case = &test_cases()[1];
        (extractor.load(case.path.as_ref()).unwrap(), case.object.clone())
    }

    #[test]
    fn test_load_objects() {
        init_test_logger();

        // a bundle is unloaded when dropped, so the extractor can load the same file again
        let mut extractor = RabexExtractor::new();
        for case in test_cases().iter().chain(test_cases().iter()) {
            let bundle = extractor.load(case.path.as_ref()).unwrap();
            assert_eq!(bundle.objects().len(), case.object_count);
            assert!(bundle.objects().contains(&case.object));
        }
    }

    #[test]
    fn test_load_invalid() {
        init_test_logger();

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("invalid.unity3d");
        let bytes = std::fs::read(test_cases()[1].path).unwrap();

        // truncated inside the streaming resource, which is not decompressed when loading
        for len in [100_000, bytes.len() - 1] {
            std::fs::write(&path, &bytes[..len]).unwrap();
            assert!(RabexExtractor::new().load(&path).is_err());
        }

        // non-UnityFS header
        let mut non_unityfs = bytes;
        non_unityfs[..8].copy_from_slice(b"UnityWeb");
        std::fs::write(&path, non_unityfs).unwrap();
        assert!(RabexExtractor::new().load(&path).is_err());
    }

    #[test]
    fn test_corrupted() {
        init_test_logger();

        let case = &test_cases()[1];
        let mut bytes = std::fs::read(case.path).unwrap();
        // corrupts the streamed texture data, the decoder panics on it (also in release builds)
        bytes[40080] ^= 0xff;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("corrupted.unity3d");
        std::fs::write(&path, bytes).unwrap();

        let mut extractor = RabexExtractor::new();
        let bundle = extractor.load(&path).unwrap();

        assert!(bundle.texture(&case.object).is_err());
    }

    #[test]
    fn test_text() {
        init_test_logger();

        let mut extractor = RabexExtractor::new();
        let case = &test_cases()[2];
        let bundle = extractor.load(case.path.as_ref()).unwrap();

        let expected =
            std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/test_text.gtx"))
                .unwrap();
        assert_eq!(bundle.text(&case.object).unwrap(), expected);
    }

    #[test]
    fn test_texture_and_sprite() {
        init_test_logger();

        let mut extractor = RabexExtractor::new();
        let (bundle, texture) = texture_bundle(&mut extractor);

        let actual = bundle.texture(&texture).unwrap();
        let expected =
            image::open(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/test_image.png"))
                .unwrap();
        assert_eq!(actual.to_rgba8(), expected.to_rgba8());

        let object = bundle.objects().iter().find(|o| o.name == "014mir0011_0_6").unwrap();
        let sprite = bundle.sprite(object).unwrap();
        assert_eq!(sprite.texture_id, texture.path_id);
        assert_eq!(sprite.rect.x, 1);
        assert_eq!(sprite.rect.width, 640);
    }

    #[test]
    fn test_invalid_object() {
        init_test_logger();

        let mut extractor = RabexExtractor::new();
        let (bundle, texture) = texture_bundle(&mut extractor);
        let sprite = bundle.objects().iter().find(|o| o.class == Class::Sprite).unwrap();

        assert!(bundle.text(sprite).is_err());
        assert!(bundle.texture(sprite).is_err());
        assert!(bundle.sprite(&texture).is_err());

        let mut foreign = texture;
        foreign.collection = 99;
        assert!(bundle.texture(&foreign).is_err());

        foreign.collection = 0;
        foreign.path_id += 1;
        assert!(bundle.texture(&foreign).is_err());
    }

    #[test]
    fn test_read_resource() {
        init_test_logger();

        let mut extractor = RabexExtractor::new();
        let (bundle, _) = texture_bundle(&mut extractor);

        let resource = bundle
            .reader
            .files()
            .iter()
            .find(|entry| entry.flags & FileEntry::FLAG_SERIALIZEDFILE == 0)
            .unwrap();
        let name = resource.path.as_str();
        let all = bundle.reader.read_at(name).unwrap().unwrap();
        assert_eq!(all.len(), usize::try_from(resource.size).unwrap());

        // a range is the same as the matching part of the whole file
        assert_eq!(bundle.read_resource(name, 0, resource.size).unwrap(), all);
        assert_eq!(bundle.read_resource(name, 3, 5).unwrap(), all[3..8]);

        // invalid ranges and names fail instead of panicking
        assert!(bundle.read_resource(name, 0, resource.size + 1).is_err());
        assert!(bundle.read_resource(name, resource.size, 1).is_err());
        assert!(bundle.read_resource(name, -1, 1).is_err());
        assert!(bundle.read_resource(name, 1, i64::MAX).is_err());
        assert!(bundle.read_resource("missing.resS", 0, 1).is_err());
        // serialized files are not resources
        let serialized = &bundle.reader.serialized_files().next().unwrap().path;
        assert!(bundle.read_resource(serialized, 0, 1).is_err());
    }
}
