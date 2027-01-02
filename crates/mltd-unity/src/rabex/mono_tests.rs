//! Tests of [`RabexBundle::mono_behaviour`] with synthetic bundles.

use std::borrow::Cow;
use std::io::Cursor;

use rabex::files::bundlefile::{BundleFileBuilder, CompressionType};
use rabex::files::serializedfile::build_common_offset_map;
use rabex::files::serializedfile::builder::SerializedFileBuilder;
use rabex::objects::pptr::FileId;
use rabex::objects::{ClassId, ClassIdType, PPtr};
use rabex::typetree::typetree_cache::TypeTreeCache;
use rabex::typetree::{TypeTreeNode, TypeTreeProvider};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

use super::{RabexBundle, RabexExtractor};
use crate::typetree::UnityVersion;
use crate::{Bundle, ErrorKind, Object, init_test_logger};

const UNITY_VERSION: &str = "2022.3.0f1";

#[derive(Serialize)]
#[allow(non_snake_case, clippy::struct_field_names)]
struct MonoScript {
    m_Name: String,
    m_ExecutionOrder: i32,
    m_PropertiesHash: [u8; 16],
    m_ClassName: String,
    m_Namespace: String,
    m_AssemblyName: String,
}

impl ClassIdType for MonoScript {
    const CLASS_ID: ClassId = ClassId::MonoScript;
}

#[derive(Serialize)]
#[allow(non_snake_case)]
struct PlayerData {
    m_GameObject: PPtr,
    m_Enabled: u8,
    m_Script: PPtr,
    m_Name: String,
    speed: f32,
    items: Vec<i32>,
}

#[derive(Debug, PartialEq, Deserialize)]
#[allow(non_snake_case)]
struct Player {
    m_Name: String,
    items: Vec<i32>,
}

fn node(type_name: &str, name: &str, byte_size: i32, children: Vec<TypeTreeNode>) -> TypeTreeNode {
    TypeTreeNode {
        m_Type: type_name.to_owned(),
        m_Name: name.to_owned(),
        m_Version: 1,
        m_ByteSize: byte_size,
        m_MetaFlag: Some(0),
        children,
        ..Default::default()
    }
}

fn fields() -> Vec<TypeTreeNode> {
    let array = vec![node("int", "size", 4, vec![]), node("int", "data", 4, vec![])];
    let array = node("Array", "Array", -1, array);
    vec![node("float", "speed", 4, vec![]), node("vector", "items", -1, vec![array])]
}

/// A provider that knows the fields of one script.
struct ScriptProvider(Vec<TypeTreeNode>);

impl TypeTreeProvider for ScriptProvider {
    fn get_typetree_node(
        &self,
        class_id: ClassId,
        target_version: &UnityVersion,
    ) -> Option<Cow<'_, TypeTreeNode>> {
        let tpk = TypeTreeCache::embedded();
        let mut tree = tpk.get_typetree_node(class_id, target_version)?.into_owned();
        if class_id == ClassId::MonoBehaviour {
            tree.children.extend(self.0.iter().cloned());
        }

        Some(Cow::Owned(tree))
    }
}

/// Makes a bundle that has one `MonoBehaviour`.
fn bundle(embed_type_trees: bool) -> Vec<u8> {
    let version = UNITY_VERSION.parse().unwrap();
    let tpk = TypeTreeCache::embedded();
    let common = build_common_offset_map(&tpk.inner, &version);
    let mut bundle = BundleFileBuilder::unityfs(8, &version);
    let mut main = SerializedFileBuilder::new(&version, &tpk, &common, embed_type_trees);

    let mono_script = MonoScript {
        m_Name: "Player".to_owned(),
        m_ExecutionOrder: 0,
        m_PropertiesHash: [0; 16],
        m_ClassName: "Player".to_owned(),
        m_Namespace: "Game".to_owned(),
        m_AssemblyName: "Assembly-CSharp.dll".to_owned(),
    };

    let pointer = PPtr::new(FileId::LOCAL, main.add_object(&mono_script).unwrap());

    let mut tree = tpk.get_typetree_node(ClassId::MonoBehaviour, &version).unwrap().into_owned();
    tree.children.extend(fields());
    let type_id = main.add_monobehaviour_type(pointer, Some(tree));
    let player = PlayerData {
        m_GameObject: PPtr::default(),
        m_Enabled: 1,
        m_Script: pointer,
        m_Name: "hero".to_owned(),
        speed: 1.5,
        items: vec![1, 2, 3],
    };
    main.add_monobehaviour_with_type(&player, type_id).unwrap();
    bundle.add_file("CAB-1", Cursor::new(main.write_vec().unwrap())).unwrap();

    let mut bytes = Cursor::new(Vec::new());
    bundle.write(&mut bytes, CompressionType::None).unwrap();
    bytes.into_inner()
}

fn find_mono_behaviour(bundle: &RabexBundle) -> Object {
    bundle.objects().iter().find(|o| o.class.name() == "MonoBehaviour").unwrap().clone()
}

fn expected() -> Player {
    Player { m_Name: "hero".to_owned(), items: vec![1, 2, 3] }
}

#[test]
fn test_embedded() {
    init_test_logger();

    let bundle = RabexExtractor::new().load_bytes(bundle(true)).unwrap();
    let object = find_mono_behaviour(&bundle);
    assert_eq!(bundle.mono_behaviour::<Player>(&object).unwrap(), expected());
}

#[test]
fn test_type_tree_from_provider() {
    init_test_logger();

    let extractor = RabexExtractor::with_type_trees(ScriptProvider(fields()));
    let bundle = extractor.load_bytes(bundle(false)).unwrap();
    let object = find_mono_behaviour(&bundle);
    assert_eq!(bundle.mono_behaviour::<Player>(&object).unwrap(), expected());
}

#[test]
fn test_unknown_script() {
    init_test_logger();

    let bundle = RabexExtractor::new().load_bytes(bundle(false)).unwrap();
    let object = find_mono_behaviour(&bundle);
    let error = bundle.mono_behaviour::<IgnoredAny>(&object).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TypeTree);
}

#[test]
fn test_incorrect_type_tree() {
    init_test_logger();

    // the type tree describes more data than the object has
    let mut fields = fields();
    fields.push(node("int", "extra", 4, vec![]));
    let extractor = RabexExtractor::with_type_trees(ScriptProvider(fields));
    let bundle = extractor.load_bytes(bundle(false)).unwrap();
    let object = find_mono_behaviour(&bundle);
    let error = bundle.mono_behaviour::<IgnoredAny>(&object).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Bundle);
}

#[test]
fn test_other_class() {
    init_test_logger();

    let bundle = RabexExtractor::new().load_bytes(bundle(true)).unwrap();
    let script = bundle.objects().iter().find(|o| o.class.name() == "MonoScript").unwrap();
    assert!(bundle.mono_behaviour::<Player>(script).is_err());
}
