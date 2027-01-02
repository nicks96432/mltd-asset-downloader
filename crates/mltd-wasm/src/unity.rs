//! The `unity` interface.

use std::cell::OnceCell;
use std::io::Cursor;
use std::sync::LazyLock;

use image::{DynamicImage, ImageError, ImageFormat};
use mltd_unity::compose::{solve_texture, stack_textures, strip_groups};
use mltd_unity::rabex::RabexBundle;
use mltd_unity::{Bundle as _, Class, ErrorKind as UnityErrorKind, RabexExtractor};

use crate::Component;
use crate::bindings::exports::mltd::tools::unity::{
    Bundle as BundleResource, Comic, Error, ErrorKind, Guest, GuestBundle, GuestTypeTrees, Object,
    Rect, Sprite, TypeTrees as TypeTreesResource, TypeTreesBorrow,
};

impl Error {
    fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }
}

impl From<mltd_unity::Error> for Error {
    fn from(error: mltd_unity::Error) -> Self {
        let kind = match error.kind() {
            // the component reads no files, so only the decompression of a bundle causes `Io`
            UnityErrorKind::Bundle | UnityErrorKind::Io => ErrorKind::InvalidData,
            UnityErrorKind::TypeTree => ErrorKind::TypeTree,
            UnityErrorKind::Unsupported => ErrorKind::Unsupported,
            _ => ErrorKind::Other,
        };

        Self::new(kind, error.to_string())
    }
}

impl From<ImageError> for Error {
    fn from(error: ImageError) -> Self {
        Self::new(ErrorKind::Encode, error.to_string())
    }
}

/// Converts an index in the objects of a bundle.
fn to_u32(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

fn encode_png(image: &DynamicImage) -> Result<Vec<u8>, Error> {
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png)?;

    Ok(png.into_inner())
}

/// Extractor of all the bundles, which share its embedded type trees.
static EXTRACTOR: LazyLock<RabexExtractor> = LazyLock::new(RabexExtractor::new);

/// Type trees of the game scripts, the `type-trees` resource.
///
/// The resource is reserved, so it has no values.
pub enum TypeTrees {}

impl GuestTypeTrees for TypeTrees {
    fn parse(_data: Vec<u8>) -> Result<TypeTreesResource, Error> {
        Err(Error::new(ErrorKind::Unsupported, "type tree input is not supported"))
    }
}

/// A Unity asset bundle loaded in memory, the `bundle` resource.
pub struct Bundle {
    inner: RabexBundle,

    /// The sprites with their indices, which are read when a texture is solved.
    sprites: OnceCell<Result<Vec<(usize, mltd_unity::Sprite)>, Error>>,
}

impl Bundle {
    /// Gets the object at `index`, which must be of `class`.
    fn object(&self, index: u32, class: &Class) -> Result<&mltd_unity::Object, Error> {
        let objects = self.inner.objects();
        let object = usize::try_from(index).ok().and_then(|i| objects.get(i)).ok_or_else(|| {
            let message =
                format!("object {index} out of range, the bundle has {} objects", objects.len());
            Error::new(ErrorKind::OutOfRange, message)
        })?;

        if object.class != *class {
            let message = format!("object {index} is a {}, not a {class}", object.class);
            return Err(Error::new(ErrorKind::WrongClass, message));
        }

        Ok(object)
    }

    /// Gets the sprites of the bundle.
    ///
    /// This method fails if any of them cannot be read, because the texture of that sprite is not
    /// known. Thus it can be a piece of any puzzle in the bundle.
    fn sprites(&self) -> Result<&[(usize, mltd_unity::Sprite)], Error> {
        let sprites = self.sprites.get_or_init(|| {
            let objects = self.inner.objects().iter().enumerate();
            objects
                .filter(|(_, object)| object.class == Class::Sprite)
                .map(|(i, object)| Ok((i, self.inner.sprite(object)?)))
                .collect()
        });

        sprites.as_deref().map_err(Clone::clone)
    }
}

impl Guest for Component {
    type Bundle = Bundle;
    type TypeTrees = TypeTrees;
}

impl GuestBundle for Bundle {
    fn load(
        data: Vec<u8>,
        // always `None`, because `TypeTrees` has no values
        _type_trees: Option<TypeTreesBorrow<'_>>,
    ) -> Result<BundleResource, Error> {
        let inner = EXTRACTOR.load_bytes(data)?;

        Ok(BundleResource::new(Self { inner, sprites: OnceCell::new() }))
    }

    fn objects(&self) -> Vec<Object> {
        self.inner
            .objects()
            .iter()
            .enumerate()
            .map(|(index, object)| Object {
                index: to_u32(index),
                path_id: object.path_id,
                class: object.class.name().to_owned(),
                name: object.name.clone(),
                orig_path: object.orig_path.clone(),
            })
            .collect()
    }

    fn text(&self, index: u32) -> Result<Vec<u8>, Error> {
        Ok(self.inner.text(self.object(index, &Class::TextAsset)?)?)
    }

    fn texture_png(&self, index: u32) -> Result<Vec<u8>, Error> {
        encode_png(&self.inner.texture(self.object(index, &Class::Texture2D)?)?)
    }

    fn sprite(&self, index: u32) -> Result<Sprite, Error> {
        let sprite = self.inner.sprite(self.object(index, &Class::Sprite)?)?;
        let mltd_unity::Rect { x, y, width, height } = sprite.rect;
        let texture = self
            .inner
            .objects()
            .iter()
            .position(|o| o.class == Class::Texture2D && o.path_id == sprite.texture_id);

        Ok(Sprite {
            texture_path_id: sprite.texture_id,
            texture: texture.map(to_u32),
            rect: Rect { x, y, width, height },
        })
    }

    fn solved_pngs(&self, index: u32) -> Result<Vec<Vec<u8>>, Error> {
        let texture = self.object(index, &Class::Texture2D)?;
        let objects = self.inner.objects();
        let sprites: Vec<_> = self.sprites()?.iter().map(|&(i, s)| (&objects[i], s)).collect();

        solve_texture(&self.inner, texture, &sprites)?
            .iter()
            .filter(|image| image.width() > 0 && image.height() > 0)
            .map(encode_png)
            .collect()
    }

    fn comics(&self) -> Vec<Comic> {
        let index = |strip: &mltd_unity::Object| {
            self.inner.objects().iter().position(|object| std::ptr::eq(object, strip))
        };

        strip_groups(&self.inner)
            .into_iter()
            .map(|(name, strips)| Comic {
                name: name.to_owned(),
                strips: strips.into_iter().filter_map(index).map(to_u32).collect(),
            })
            .collect()
    }

    fn comic_png(&self, name: String) -> Result<Vec<u8>, Error> {
        let groups = strip_groups(&self.inner);
        let strips = groups.get(name.as_str()).ok_or_else(|| {
            Error::new(ErrorKind::NotFound, format!("four-panel comic `{name}` does not exist"))
        })?;

        encode_png(&stack_textures(&self.inner, strips)?)
    }
}
