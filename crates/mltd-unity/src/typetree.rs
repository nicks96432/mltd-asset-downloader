//! Type trees, which describe the fields of the objects in a bundle.
//!
//! The type tree of an object comes from the first of these sources that has it:
//!
//! 1. the bundle, which usually has the type trees of its objects
//! 2. the [`TypeTreeProvider`] of the extractor, see
//!    [`RabexExtractor::with_type_trees`](crate::RabexExtractor::with_type_trees)
//! 3. the embedded database, which has the classes of Unity but not the fields of the scripts
//!
//! The bundles from the MLTD asset server have their type trees. Other files can be stripped, for
//! example `data.unity3d` in the APK. To read the scripts in them, a provider is necessary.

use std::borrow::Cow;

pub use rabex::UnityVersion;
pub use rabex::objects::ClassId;
use rabex::tpk::TpkTypeTreeBlob;
pub use rabex::typetree::TypeTreeNode;
use rabex::typetree::TypeTreeProvider as RabexProvider;

use crate::error::{Repr, Result};

/// The script of a `MonoBehaviour` object, which tells the fields of the object.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Script {
    /// Name of the assembly as the file records it, for example `Assembly-CSharp` or
    /// `Assembly-CSharp.dll`.
    pub assembly_name: String,

    /// Namespace of the class, which is empty for the global namespace.
    pub namespace: String,

    /// Name of the class.
    pub class_name: String,
}

/// A source of the type trees that the bundles do not have.
pub trait TypeTreeProvider {
    /// Gets the type tree for the objects of `class_id` that Unity `version` wrote.
    ///
    /// `script` is the script of the object if `class_id` is [`ClassId::MonoBehaviour`], and [`None`]
    /// if not. The type tree of a script must also have the fields that all `MonoBehaviour` objects
    /// have.
    ///
    /// If the result is [`None`], the type tree comes from the embedded database.
    fn type_tree(
        &self,
        class_id: ClassId,
        script: Option<&Script>,
        version: &UnityVersion,
    ) -> Option<Cow<'_, TypeTreeNode>>;
}

/// A type tree cannot be used to read an object.
#[derive(Debug, thiserror::Error)]
pub(crate) enum TypeTreeError {
    /// No source has the type tree.
    #[error("cannot find the type tree of object {path_id}")]
    NotFound { path_id: i64, source: rabex::files::serializedfile::Error },

    /// The type tree is invalid.
    #[error("type tree is invalid: {0}")]
    Invalid(&'static str),

    /// The type tree does not describe all bytes of the object.
    #[error("type tree does not match object {path_id}: it describes {read} of {size} bytes")]
    Mismatch { path_id: i64, read: u64, size: usize },
}

impl From<TypeTreeError> for crate::Error {
    fn from(value: TypeTreeError) -> Self {
        Repr::from(value).into()
    }
}

/// The sources of the type trees that a bundle does not have.
pub(crate) struct Sources {
    pub provider: Option<Box<dyn TypeTreeProvider + Send + Sync>>,
    pub embedded: TpkTypeTreeBlob,
}

impl RabexProvider for Sources {
    /// Gets the type tree of a class.
    ///
    /// The type tree of `MonoBehaviour` has only the fields that all scripts have, because the script
    /// is not known here.
    fn get_typetree_node(
        &self,
        class_id: ClassId,
        target_version: &UnityVersion,
    ) -> Option<Cow<'_, TypeTreeNode>> {
        self.provider
            .as_ref()
            .filter(|_| class_id != ClassId::MonoBehaviour)
            .and_then(|provider| provider.type_tree(class_id, None, target_version))
            .or_else(|| RabexProvider::get_typetree_node(&self.embedded, class_id, target_version))
    }
}

/// Maximum depth of a type tree.
///
/// Unity stops at a depth of approximately 10 nested classes, and each of them uses at most 3
/// levels.
const MAX_DEPTH: u32 = 64;

/// Makes sure that the [`rabex`] deserializer can use the type tree.
///
/// The deserializer gets the children of the arrays and the maps without a check.
pub(crate) fn validate_tree(tree: &TypeTreeNode) -> Result<()> {
    fn validate(node: &TypeTreeNode, depth: u32) -> Result<(), TypeTreeError> {
        if depth > MAX_DEPTH {
            return Err(TypeTreeError::Invalid("it is too deep"));
        }
        check_node(&node.m_Type, &node.children, |child| (&child.m_Type, &child.children))?;

        node.children.iter().try_for_each(|child| validate(child, depth + 1))
    }

    Ok(validate(tree, 0)?)
}

/// Checks the children of a node of the type `type_name`.
///
/// `get` gets the type name and the children of a node.
fn check_node<'a, T>(
    type_name: &str,
    children: &'a [T],
    get: impl Fn(&'a T) -> (&'a str, &'a [T]),
) -> Result<(), TypeTreeError> {
    match type_name {
        "Array" if children.len() != 2 => {
            Err(TypeTreeError::Invalid("an array must have a size and an element"))
        }
        "map" => {
            let is_map = if let [array] = children
                && let ("Array", [_, pair]) = get(array)
            {
                get(pair).1.len() == 2
            } else {
                false
            };
            if is_map {
                Ok(())
            } else {
                Err(TypeTreeError::Invalid("a map must have an array of pairs"))
            }
        }
        _ => Ok(()),
    }
}
