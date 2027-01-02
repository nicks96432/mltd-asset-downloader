//! Reading Unity asset bundles.
//!
//! An [`Extractor`] loads a bundle file into a [`Bundle`], which lists the [`Object`]s in the
//! bundle and reads their contents. The bundle is unloaded when it is dropped.
//!
//! [`compose`] puts the images together that are cut into the sprites or the textures of a bundle.

mod bundle_error;
pub mod compose;
mod error;
mod float;
pub mod puzzle;
pub mod rabex;
mod texture;
pub mod typetree;

use std::fmt::{Display, Formatter};
use std::path::Path;

use image::DynamicImage;

pub use self::error::{Error, ErrorKind};
pub use self::rabex::RabexExtractor;
pub use self::typetree::Script;
use crate::error::Result;

/// Class of an [`Object`].
#[derive(Debug, Clone, Hash, Eq, PartialEq)]
#[non_exhaustive]
pub enum Class {
    /// Container information of a bundle.
    AssetBundle,

    /// Text or binary data.
    TextAsset,

    /// A texture.
    Texture2D,

    /// A region of a texture.
    Sprite,

    /// The data of a script, which is a component of a game object or an asset.
    MonoBehaviour,

    /// Any other class with its name.
    Other(String),
}

impl Class {
    /// Gets the class from the name used by Unity, e.g. `Texture2D`.
    ///
    /// # Example
    ///
    /// ```
    /// use mltd_unity::Class;
    ///
    /// assert_eq!(Class::from_name("Texture2D"), Class::Texture2D);
    /// assert_eq!(Class::from_name("Mesh"), Class::Other("Mesh".to_owned()));
    /// ```
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name {
            "AssetBundle" => Self::AssetBundle,
            "TextAsset" => Self::TextAsset,
            "Texture2D" => Self::Texture2D,
            "Sprite" => Self::Sprite,
            "MonoBehaviour" => Self::MonoBehaviour,
            other => Self::Other(other.to_owned()),
        }
    }

    /// Gets the name used by Unity.
    ///
    /// # Example
    ///
    /// ```
    /// use mltd_unity::Class;
    ///
    /// assert_eq!(Class::TextAsset.name(), "TextAsset");
    /// assert_eq!(Class::Other("Mesh".to_owned()).name(), "Mesh");
    /// ```
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::AssetBundle => "AssetBundle",
            Self::TextAsset => "TextAsset",
            Self::Texture2D => "Texture2D",
            Self::Sprite => "Sprite",
            Self::MonoBehaviour => "MonoBehaviour",
            Self::Other(name) => name,
        }
    }
}

impl Display for Class {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// An object (asset) in a [`Bundle`].
#[derive(Debug, Clone, Hash, Eq, PartialEq)]
// prevent user from constructing this struct directly
#[non_exhaustive]
pub struct Object {
    /// Path ID of the object, which is unique in a serialized file.
    pub path_id: i64,

    /// Class of the object.
    pub class: Class,

    /// Name of the object.
    pub name: String,

    /// Original path of the object before bundled, if the bundle records it.
    pub orig_path: Option<String>,

    /// Index of the serialized file the object belongs to, which is meaningful to the bundle only.
    pub(crate) collection: usize,
}

impl Object {
    /// Creates an object, for other implementations of [`Bundle`].
    ///
    /// `collection` is the index of the serialized file the object belongs to, which is meaningful
    /// to the bundle only.
    #[must_use]
    pub const fn new(
        collection: usize,
        path_id: i64,
        class: Class,
        name: String,
        orig_path: Option<String>,
    ) -> Self {
        Self { path_id, class, name, orig_path, collection }
    }
}

/// A rectangle in a texture, whose origin is the bottom left corner.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A [`Class::Sprite`], which is a region of a [`Class::Texture2D`] in the same serialized file.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Sprite {
    /// Path ID of the texture.
    pub texture_id: i64,

    /// Region of the sprite in the texture.
    pub rect: Rect,
}

/// A trait for loading Unity asset bundles.
pub trait Extractor {
    /// The loaded bundle, which unloads the file when dropped.
    type Bundle<'a>: Bundle
    where
        Self: 'a;

    /// Loads a Unity asset bundle file from the specified path.
    ///
    /// # Errors
    ///
    /// This method fails if the path does not exist or is not a valid Unity
    /// asset bundle.
    fn load(&mut self, path: &Path) -> Result<Self::Bundle<'_>>;
}

/// Abstraction of a loaded Unity asset bundle.
///
/// The methods that read an object fail if the object is not from this bundle, or if its class
/// is not the one the method reads.
pub trait Bundle {
    /// Gets all objects across all serialized files in the bundle.
    fn objects(&self) -> &[Object];

    /// Reads the content of a [`Class::TextAsset`].
    ///
    /// # Errors
    ///
    /// This method fails if the object cannot be read.
    fn text(&self, object: &Object) -> Result<Vec<u8>>;

    /// Reads the image of a [`Class::Texture2D`].
    ///
    /// The image is upright, i.e. the same as the one exported by the Unity editor.
    ///
    /// # Errors
    ///
    /// This method fails if the object cannot be read or the texture cannot be decoded.
    fn texture(&self, object: &Object) -> Result<DynamicImage>;

    /// Reads the texture reference and the region of a [`Class::Sprite`].
    ///
    /// # Errors
    ///
    /// This method fails if the object cannot be read.
    fn sprite(&self, object: &Object) -> Result<Sprite>;

    /// Gets the script of a [`Class::MonoBehaviour`].
    ///
    /// Returns [`None`] if the object has no script, or if the script is not in this bundle.
    ///
    /// # Errors
    ///
    /// This method fails if the object or its script cannot be read.
    fn script(&self, object: &Object) -> Result<Option<Script>>;
}

/// Shows the logs of this crate in the tests.
#[cfg(test)]
pub(crate) fn init_test_logger() {
    // fails if another test did this
    let _ = tracing_subscriber::fmt()
        .compact()
        .with_max_level(tracing::Level::DEBUG)
        .with_test_writer()
        .try_init();
}
