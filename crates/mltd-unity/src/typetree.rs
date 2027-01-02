//! Type trees, which describe the fields of the objects in a bundle.
//!
//! A bundle usually has the type trees of its objects. If they are stripped, they come from the
//! [`TypeTreeProvider`] of the extractor, see
//! [`RabexExtractor::with_type_trees`](crate::RabexExtractor::with_type_trees).

use std::borrow::Cow;

pub use rabex::UnityVersion;
pub use rabex::objects::ClassId;
pub use rabex::typetree::{TypeTreeNode, TypeTreeProvider};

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
