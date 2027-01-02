//! Selects the objects to unpack or to list.

use std::collections::BTreeSet;
use std::fmt::{Display, Formatter};

use mltd_unity::{Bundle, Class, Object};

use crate::error::Result;

/// A class of assets that the pipeline can unpack.
///
/// New classes may be added. If an object is of more than one class, the first one in this order
/// handles it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum AssetClass {
    /// Texts, audio and other data, which are [`Class::TextAsset`].
    TextAsset,

    /// Images, which are [`Class::Texture2D`].
    Texture2D,
}

impl AssetClass {
    /// The classes that are unpacked by default.
    pub const DEFAULT: &'static [Self] = &[Self::TextAsset, Self::Texture2D];

    /// Gets the name of the class.
    ///
    /// # Example
    ///
    /// ```
    /// use mltd::pipeline::AssetClass;
    ///
    /// assert_eq!(AssetClass::Texture2D.name(), "Texture2D");
    /// ```
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::TextAsset => "TextAsset",
            Self::Texture2D => "Texture2D",
        }
    }

    /// Checks whether `object` is of this class.
    ///
    /// This can fail, because the [`Class`] of the object is not always sufficient, and then the
    /// object must be read.
    #[expect(
        unused_variables,
        clippy::unnecessary_wraps,
        reason = "the classes of the scripts will read the object"
    )]
    fn matches(self, bundle: &impl Bundle, object: &Object) -> Result<bool> {
        Ok(match self {
            Self::TextAsset => object.class == Class::TextAsset,
            Self::Texture2D => object.class == Class::Texture2D,
        })
    }
}

impl Display for AssetClass {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// Gets the first of `classes` that `object` is of, or [`None`] if the object is not selected.
pub(super) fn select(
    classes: &BTreeSet<AssetClass>,
    bundle: &impl Bundle,
    object: &Object,
) -> Result<Option<AssetClass>> {
    for &class in classes {
        if class.matches(bundle, object)? {
            return Ok(Some(class));
        }
    }

    Ok(None)
}
