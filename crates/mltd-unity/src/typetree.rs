//! Type trees, which describe the fields of the objects in a bundle.
//!
//! A bundle usually has the type trees of its objects. If they are stripped, they come from the
//! [`TypeTreeProvider`] of the extractor, see
//! [`RabexExtractor::with_type_trees`](crate::RabexExtractor::with_type_trees).
//!
//! A provider finds a type tree by the class of the object only. Thus it cannot tell the scripts of
//! `MonoBehaviour` objects apart, which have different fields. This has no effect on the bundles from
//! the MLTD asset server, because they have their type trees.

use std::borrow::Cow;

pub use rabex::UnityVersion;
pub use rabex::objects::ClassId;
pub use rabex::typetree::{TypeTreeNode, TypeTreeProvider};

use crate::error::{Repr, Result};

/// A type tree cannot be used to read an object.
#[derive(Debug, thiserror::Error)]
pub(crate) enum TypeTreeError {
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

/// A [`TypeTreeProvider`] of any type, which can be shared between threads.
pub(crate) struct DynProvider(pub Box<dyn TypeTreeProvider + Send + Sync>);

impl TypeTreeProvider for DynProvider {
    fn get_typetree_node(
        &self,
        class_id: ClassId,
        target_version: &UnityVersion,
    ) -> Option<Cow<'_, TypeTreeNode>> {
        self.0.get_typetree_node(class_id, target_version)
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
