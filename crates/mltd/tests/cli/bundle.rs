use std::ffi::OsStr;
use std::path::Path;

use assert_cmd::cargo::cargo_bin_cmd;
use assert_fs::TempDir;
use assert_fs::prelude::*;
use predicates::prelude::*;

use crate::{ROOT, asset, mltd, wav_audio};

/// The first line of `bundle list`.
const LIST_HEADER: &str = "BUNDLE\tCLASS\tPATH_ID\tNAME\tORIGINAL_PATH\tSCRIPT\n";

/// Returns the width and height of a PNG file.
fn png_size(path: &Path) -> (u32, u32) {
    let bytes = std::fs::read(path).unwrap();
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG file");

    let be = |range: std::ops::Range<usize>| u32::from_be_bytes(bytes[range].try_into().unwrap());
    (be(16..20), be(20..24))
}

struct TestCase {
    pub bundle_path: &'static str,
    pub expected_path: &'static str,
    pub got_relpath: &'static str,
    pub predicate: fn(&TempDir, &Self),
}

const TEST_CASES: &[TestCase] = &[
    TestCase {
        bundle_path: "tests/test_acb_awb.unity3d",
        expected_path: "test_acb_awb.wav",
        got_relpath: "assets/imas/resources/adx2/drama/drama_mtg06_01.wav",
        predicate: |dir, case| {
            let got = dir.child(case.got_relpath);
            assert!(
                wav_audio(got.path()) == wav_audio(&asset(case.expected_path)),
                "decoded audio differs from {}",
                case.expected_path
            );
        },
    },
    TestCase {
        bundle_path: "tests/test_text.unity3d",
        expected_path: "test_text_decrypted.gtx",
        got_relpath: "assets/imas/resources/textassets/zh/commu/card/card_blst_014mir0034_zh.gtx",
        predicate: |dir, case| {
            dir.child(case.got_relpath).assert(predicate::path::eq_file(asset(case.expected_path)));
        },
    },
    TestCase {
        bundle_path: "tests/test_image.unity3d",
        expected_path: "test_image_processed.png",
        got_relpath: "assets/imas/resources/card/014mir0011_0.png",
        predicate: |dir, case| {
            // a texture of a card has the pieces of 2 images, which are put together by the
            // layout of cards
            for (name, expected) in [
                ("014mir0011_0_0.png", "test_image_processed_0.png"),
                ("014mir0011_0_1.png", "test_image_processed_1.png"),
            ] {
                let got_path = dir.child(Path::new(case.got_relpath).with_file_name(name));
                got_path.assert(predicate::path::eq_file(asset(expected)));
            }
        },
    },
];

#[test]
fn test_unpack() {
    for case in TEST_CASES {
        let dir = TempDir::new().unwrap();

        let mut cmd = cargo_bin_cmd!("mltd");
        cmd.args(["bundle", "unpack", case.bundle_path])
            .args([OsStr::new("-o"), dir.path().as_os_str()])
            .current_dir(ROOT);

        cmd.assert().success();

        (case.predicate)(&dir, case);
    }
}

#[test]
fn test_unpack_ex4c() {
    let dir = TempDir::new().unwrap();
    let relpath =
        Path::new("assets/imas/update/zh/202106_p10_translation_04/resources/ex4c/ex4c00116");

    cargo_bin_cmd!("mltd")
        .args(["bundle", "unpack", "tests/test_ex4c.unity3d"])
        .args([OsStr::new("-o"), dir.path().as_os_str()])
        .current_dir(ROOT)
        .assert()
        .success();

    // the 6 textures of the comic are stacked into one image, whose height is the sum of theirs
    let comic = dir.child(relpath.join("ex4c_00116.png"));
    assert_eq!(png_size(comic.path()), (640, 125 + 466 * 3 + 490 + 180));
    comic.assert(predicate::path::eq_file(asset("test_ex4c.png")));
    assert_eq!(std::fs::read_dir(dir.child(relpath).path()).unwrap().count(), 1);
}

#[test]
fn test_audio_args_separated_by_commas() {
    let dir = TempDir::new().unwrap();

    cargo_bin_cmd!("mltd")
        .args(["bundle", "unpack", "tests/test_acb_awb.unity3d"])
        .args(["--audio-format", "flac", "--audio-codec", "flac"])
        .arg("--audio-args=-compression_level=0,-ar=48000")
        .args([OsStr::new("-o"), dir.path().as_os_str()])
        .current_dir(ROOT)
        .assert()
        .success();

    let flac = dir.child("assets/imas/resources/adx2/drama/drama_mtg06_01.flac");
    let flac = std::fs::read(flac.path()).unwrap();
    let sample_rate = u32::from_be_bytes(flac[18..22].try_into().unwrap()) >> 12;
    assert_eq!(sample_rate, 48000);
}

#[test]
fn test_unsupported_image_format_is_rejected() {
    let dir = TempDir::new().unwrap();

    cargo_bin_cmd!("mltd")
        .args(["bundle", "unpack", "tests/test_image.unity3d", "--image-ext", "bmp"])
        .args([OsStr::new("-o"), dir.path().as_os_str()])
        .current_dir(ROOT)
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot write images in the format: bmp"));

    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// The objects of `tests/test_text.unity3d` in `bundle list`.
fn text_objects(bundle: &str) -> String {
    format!(
        "{bundle}\tAssetBundle\t1\tcard_blst_014mir0034_zh.gtx.unity3d\t\t\n\
         {bundle}\tTextAsset\t8837977186565107881\tcard_blst_014mir0034_zh.gtx\t\
         assets/imas/resources/textassets/zh/commu/card/card_blst_014mir0034_zh.gtx.bytes\t\n"
    )
}

#[test]
fn test_list() {
    // the logs are not in the standard output
    mltd(&["bundle", "list", "-vvv", "tests/test_text.unity3d"])
        .assert()
        .success()
        .stdout(format!("{LIST_HEADER}{}", text_objects("tests/test_text.unity3d")))
        .stderr(predicate::str::contains("list_objects"));
}

#[test]
fn test_list_has_the_bundle_of_each_object() {
    let output = mltd(&["bundle", "list", "-P", "2"])
        .args(["tests/test_image.unity3d", "tests/test_acb_awb.unity3d"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let output = String::from_utf8(output).unwrap();

    let rows: Vec<Vec<_>> = output.lines().skip(1).map(|l| l.split('\t').collect()).collect();
    assert!(rows.iter().all(|row| row.len() == 6));

    // the bundles are in the order of the arguments
    let count = |bundle| rows.iter().filter(|row| row[0] == bundle).count();
    assert_eq!(rows.len(), count("tests/test_image.unity3d") + 3);
    assert_eq!(count("tests/test_acb_awb.unity3d"), 3);
    assert_eq!(rows[0][0], "tests/test_image.unity3d");
    assert_eq!(rows[rows.len() - 1][0], "tests/test_acb_awb.unity3d");

    assert!(rows.contains(&vec![
        "tests/test_image.unity3d",
        "Texture2D",
        "6659568351502440238",
        "014mir0011_0",
        "assets/imas/resources/card/014mir0011_0.png",
        "",
    ]));
}

#[test]
fn test_list_class() {
    let classes = |args: &[&str]| {
        let output = mltd(&["bundle", "list", "tests/test_image.unity3d"])
            .arg("tests/test_text.unity3d")
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let output = String::from_utf8(output).unwrap();
        let rows = output.lines().skip(1);
        rows.map(|row| row.split('\t').nth(1).unwrap().to_owned()).collect::<Vec<_>>()
    };

    assert_eq!(classes(&["--class", "Texture2D"]), ["Texture2D"]);
    for args in [
        ["--class", "TextAsset,Texture2D"].as_slice(),
        &["--class", "Texture2D", "--class", "TextAsset"],
    ] {
        assert_eq!(classes(args), ["Texture2D", "TextAsset"]);
    }
}

#[test]
fn test_unpack_class() {
    // the class replaces the default classes
    for (class, expected) in [
        ("TextAsset", "assets/imas/resources/textassets"),
        ("Texture2D", "assets/imas/resources/card"),
    ] {
        let dir = TempDir::new().unwrap();
        mltd(&["bundle", "unpack", "tests/test_text.unity3d", "tests/test_image.unity3d"])
            .args(["--class", class])
            .args([OsStr::new("-o"), dir.path().as_os_str()])
            .assert()
            .success();

        let resources = std::fs::read_dir(dir.child("assets/imas/resources").path()).unwrap();
        let paths: Vec<_> = resources.map(|entry| entry.unwrap().path()).collect();
        assert_eq!(paths, [dir.child(expected).path()]);
    }
}

#[test]
fn test_invalid_class_is_rejected() {
    for command in ["list", "unpack"] {
        for class in ["Mesh", "texture2d", "TextAsset,", ""] {
            // the value is rejected before the files are searched
            mltd(&["bundle", command, "missing.unity3d", "--class", class])
                .assert()
                .code(2)
                .stdout(predicate::str::is_empty())
                .stderr(predicate::str::contains("[possible values: TextAsset, Texture2D"));
        }
    }
}

#[test]
fn test_help_of_class() {
    mltd(&["bundle", "unpack", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("[default: TextAsset,Texture2D"));
    mltd(&["bundle", "list", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("- `SCRIPT`: "));
}

#[test]
fn test_list_continues_after_bad_bundle() {
    let dir = TempDir::new().unwrap();
    let bundle = std::fs::read(asset("test_text.unity3d")).unwrap();
    dir.child("a.unity3d").write_binary(b"not a bundle").unwrap();
    dir.child("b.unity3d").write_binary(&bundle[..bundle.len() / 2]).unwrap();
    dir.child("c.unity3d").write_binary(&bundle).unwrap();

    cargo_bin_cmd!("mltd")
        .args(["bundle", "list", "*.unity3d"])
        .current_dir(dir.path())
        .assert()
        .code(1)
        .stdout(format!("{LIST_HEADER}{}", text_objects("c.unity3d")))
        .stderr(predicate::str::contains("failed to list 2 file(s)"));
}
