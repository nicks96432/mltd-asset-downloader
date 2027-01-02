//! Tests of [`RabexBundle::mono_behaviour`] with synthetic bundles.

use std::borrow::Cow;
use std::io::Cursor;

use rabex::files::bundlefile::{BundleFileBuilder, CompressionType};
use rabex::files::serializedfile::build_common_offset_map;
use rabex::files::serializedfile::builder::SerializedFileBuilder;
use rabex::objects::pptr::FileId;
use rabex::objects::{ClassId, ClassIdType, PPtr};
use rabex::typetree::TypeTreeProvider as _;
use rabex::typetree::typetree_cache::TypeTreeCache;
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

use super::{RabexBundle, RabexExtractor};
use crate::typetree::{Script, TypeTreeNode, TypeTreeProvider, UnityVersion};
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

#[derive(Serialize)]
#[allow(non_snake_case)]
struct EnemyData {
    m_GameObject: PPtr,
    m_Enabled: u8,
    m_Script: PPtr,
    m_Name: String,
    hp: i32,
}

#[derive(Debug, PartialEq, Deserialize)]
struct Enemy {
    hp: i32,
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

fn player_fields() -> Vec<TypeTreeNode> {
    let array = vec![node("int", "size", 4, vec![]), node("int", "data", 4, vec![])];
    let array = node("Array", "Array", -1, array);
    vec![node("float", "speed", 4, vec![]), node("vector", "items", -1, vec![array])]
}

fn enemy_fields() -> Vec<TypeTreeNode> {
    vec![node("int", "hp", 4, vec![])]
}

/// Gets the type tree of a script with `fields`.
fn script_tree(fields: Vec<TypeTreeNode>, version: &UnityVersion) -> TypeTreeNode {
    let tpk = TypeTreeCache::embedded();
    let mut tree = tpk.get_typetree_node(ClassId::MonoBehaviour, version).unwrap().into_owned();
    tree.children.extend(fields);
    tree
}

/// A provider that knows only the fields of some scripts, by the name of the class.
struct ScriptProvider(Vec<(&'static str, Vec<TypeTreeNode>)>);

impl TypeTreeProvider for ScriptProvider {
    fn type_tree(
        &self,
        class_id: ClassId,
        script: Option<&Script>,
        version: &UnityVersion,
    ) -> Option<Cow<'_, TypeTreeNode>> {
        assert_eq!(script.is_some(), class_id == ClassId::MonoBehaviour);
        let script = script?;
        assert_eq!(script.assembly_name, "Assembly-CSharp.dll");
        assert_eq!(script.namespace, "Game");

        let (_, fields) = self.0.iter().find(|(name, _)| *name == script.class_name)?;
        Some(Cow::Owned(script_tree(fields.clone(), version)))
    }
}

fn mono_script(class_name: &str) -> MonoScript {
    MonoScript {
        m_Name: class_name.to_owned(),
        m_ExecutionOrder: 0,
        m_PropertiesHash: [0; 16],
        m_ClassName: class_name.to_owned(),
        m_Namespace: "Game".to_owned(),
        m_AssemblyName: "Assembly-CSharp.dll".to_owned(),
    }
}

/// Makes a bundle that has the `MonoBehaviour` objects `hero` and `slime`.
///
/// The script of `hero` is in the same file, and the script of `slime` is in the other file.
fn bundle(embed_type_trees: bool) -> Vec<u8> {
    let version = UNITY_VERSION.parse().unwrap();
    let tpk = TypeTreeCache::embedded();
    let common = build_common_offset_map(&tpk.inner, &version);
    let mut bundle = BundleFileBuilder::unityfs(8, &version);
    let mut main = SerializedFileBuilder::new(&version, &tpk, &common, embed_type_trees);

    let mut scripts = SerializedFileBuilder::new(&version, &tpk, &common, embed_type_trees);

    let path_id = main.add_object(&mono_script("Player")).unwrap();
    let pointer = PPtr::new(FileId::LOCAL, path_id);
    let tree = script_tree(player_fields(), &version);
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

    let path_id = scripts.add_object(&mono_script("Enemy")).unwrap();
    let pointer = PPtr::new(main.get_or_insert_external("archive:/CAB-2/CAB-2"), path_id);
    let tree = script_tree(enemy_fields(), &version);
    let type_id = main.add_monobehaviour_type(pointer, Some(tree));
    let enemy = EnemyData {
        m_GameObject: PPtr::default(),
        m_Enabled: 1,
        m_Script: pointer,
        m_Name: "slime".to_owned(),
        hp: 7,
    };
    main.add_monobehaviour_with_type(&enemy, type_id).unwrap();

    bundle.add_file("CAB-1", Cursor::new(main.write_vec().unwrap())).unwrap();
    bundle.add_file("CAB-2", Cursor::new(scripts.write_vec().unwrap())).unwrap();

    let mut bytes = Cursor::new(Vec::new());
    bundle.write(&mut bytes, CompressionType::None).unwrap();
    bytes.into_inner()
}

fn find(bundle: &RabexBundle, name: &str) -> Object {
    bundle.objects().iter().find(|o| o.name == name).unwrap().clone()
}

fn expected() -> Player {
    Player { m_Name: "hero".to_owned(), items: vec![1, 2, 3] }
}

#[test]
fn test_embedded() {
    init_test_logger();

    let bundle = RabexExtractor::new().load_bytes(bundle(true)).unwrap();
    assert_eq!(bundle.mono_behaviour::<Player>(&find(&bundle, "hero")).unwrap(), expected());
    assert_eq!(
        bundle.mono_behaviour::<Enemy>(&find(&bundle, "slime")).unwrap(),
        Enemy { hp: 7 }
    );
}

#[test]
fn test_type_tree_from_provider() {
    init_test_logger();

    let scripts = vec![("Player", player_fields()), ("Enemy", enemy_fields())];
    let extractor = RabexExtractor::with_type_trees(ScriptProvider(scripts));
    let bundle = extractor.load_bytes(bundle(false)).unwrap();
    assert_eq!(bundle.mono_behaviour::<Player>(&find(&bundle, "hero")).unwrap(), expected());
    assert_eq!(
        bundle.mono_behaviour::<Enemy>(&find(&bundle, "slime")).unwrap(),
        Enemy { hp: 7 }
    );
}

#[test]
fn test_provider_without_type_tree() {
    init_test_logger();

    // the names of the objects come from the embedded database
    let extractor = RabexExtractor::with_type_trees(ScriptProvider(vec![]));
    let bundle = extractor.load_bytes(bundle(false)).unwrap();
    assert_eq!(find(&bundle, "Player").class.name(), "MonoScript");

    let error = bundle.mono_behaviour::<IgnoredAny>(&find(&bundle, "hero")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TypeTree);
}

#[test]
fn test_unknown_script() {
    init_test_logger();

    let bundle = RabexExtractor::new().load_bytes(bundle(false)).unwrap();
    let error = bundle.mono_behaviour::<IgnoredAny>(&find(&bundle, "hero")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TypeTree);
}

#[test]
fn test_incorrect_type_tree() {
    init_test_logger();

    // the type tree describes more data than the object has
    let mut fields = player_fields();
    fields.push(node("int", "extra", 4, vec![]));
    let extractor = RabexExtractor::with_type_trees(ScriptProvider(vec![("Player", fields)]));
    let bundle = extractor.load_bytes(bundle(false)).unwrap();
    let error = bundle.mono_behaviour::<IgnoredAny>(&find(&bundle, "hero")).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Bundle);
}

#[test]
fn test_other_class() {
    init_test_logger();

    let bundle = RabexExtractor::new().load_bytes(bundle(true)).unwrap();
    let script = bundle.objects().iter().find(|o| o.class.name() == "MonoScript").unwrap();
    assert!(bundle.mono_behaviour::<Player>(script).is_err());
}
