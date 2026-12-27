use std::ffi::OsStr;
use std::path::Path;

use assert_cmd::cargo::cargo_bin_cmd;
use assert_fs::TempDir;
use assert_fs::prelude::*;
use predicates::prelude::*;

/// Returns the `fmt ` and `data` chunks of a WAV file.
///
/// The other chunks are skipped because ffmpeg writes its own version into the `LIST` chunk,
/// which changes whenever the library is upgraded.
fn wav_audio(path: &Path) -> Vec<u8> {
    let bytes = std::fs::read(path).unwrap();
    assert!(bytes.starts_with(b"RIFF") && bytes[8..12] == *b"WAVE", "not a WAV file");

    let mut audio = Vec::new();
    let mut rest = &bytes[12..];
    while let Some((header, payload)) = rest.split_first_chunk::<8>() {
        let (id, size) = header.split_at(4);
        let size = u32::from_le_bytes(size.try_into().unwrap()) as usize;
        let (chunk, tail) = payload.split_at(size);
        if id == b"fmt " || id == b"data" {
            audio.extend_from_slice(id);
            audio.extend_from_slice(chunk);
        }

        // chunks are padded to an even size
        rest = tail.get(chunk.len() % 2..).unwrap_or_default();
    }

    audio
}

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
        expected_path: "tests/test_acb_awb.wav",
        got_relpath: "assets/imas/resources/adx2/drama/drama_mtg06_01.wav",
        predicate: |dir, case| {
            let got = dir.child(case.got_relpath);
            assert!(
                wav_audio(got.path()) == wav_audio(Path::new(case.expected_path)),
                "decoded audio differs from {}",
                case.expected_path
            );
        },
    },
    TestCase {
        bundle_path: "tests/test_text.unity3d",
        expected_path: "tests/test_text.gtx",
        got_relpath: "assets/imas/resources/textassets/zh/commu/card/card_blst_014mir0034_zh.gtx",
        predicate: |dir, case| {
            dir.child(case.got_relpath).assert(predicate::path::eq_file(
                Path::new(case.expected_path).with_file_name("test_text_decrypted.gtx"),
            ));
        },
    },
    TestCase {
        bundle_path: "tests/test_image.unity3d",
        expected_path: "tests/test_image_processed.png",
        got_relpath: "assets/imas/resources/card/014mir0011_0.png",
        predicate: |dir, case| {
            // a texture of a card has the pieces of 2 images, which are put together by the
            // layout of cards
            for (name, expected) in [
                ("014mir0011_0_0.png", "tests/test_image_processed_0.png"),
                ("014mir0011_0_1.png", "tests/test_image_processed_1.png"),
            ] {
                let got_path = dir.child(Path::new(case.got_relpath).with_file_name(name));
                got_path.assert(predicate::path::eq_file(expected));
            }
        },
    },
];

#[test]
fn test_unpack_raw_then_decode_audio() {
    let dir = TempDir::new().unwrap();
    let output = dir.child("assets/imas/resources/adx2/drama");

    cargo_bin_cmd!("mltd")
        .args(["unpack", "tests/test_acb_awb.unity3d", "--raw"])
        .args([OsStr::new("-o"), dir.path().as_os_str()])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .assert()
        .success();

    let acb = output.child("drama_mtg06_01.acb");
    let awb = output.child("drama_mtg06_01.awb");
    acb.assert(predicate::path::is_file());
    awb.assert(predicate::path::is_file());
    let wav = output.child("drama_mtg06_01.wav");
    wav.assert(predicate::path::missing());

    cargo_bin_cmd!("mltd")
        .arg("decode")
        .args([acb.path(), awb.path()])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .assert()
        .success();

    assert!(wav_audio(wav.path()) == wav_audio(Path::new("tests/test_acb_awb.wav")));
}

#[test]
fn test_unpack_raw_then_decrypt_text() {
    let dir = TempDir::new().unwrap();
    let relpath = Path::new("assets/imas/resources/textassets/zh/commu/card");
    let name = "card_blst_014mir0034_zh.gtx";

    cargo_bin_cmd!("mltd")
        .args(["unpack", "tests/test_text.unity3d", "--no-decrypt"])
        .args([OsStr::new("-o"), dir.path().as_os_str()])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .assert()
        .success();

    // the encrypted text keeps `.bytes` so it is not mistaken for a decrypted one
    let raw = dir.child(relpath.join(format!("{name}.bytes")));
    raw.assert(predicate::path::eq_file("tests/test_text.gtx"));
    dir.child(relpath.join(name)).assert(predicate::path::missing());

    cargo_bin_cmd!("mltd")
        .arg("decode")
        .arg(raw.path())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .assert()
        .success();

    dir.child(relpath.join(name)).assert(predicate::path::eq_file("tests/test_text_decrypted.gtx"));

    // a file without `.bytes` is never decrypted in place
    cargo_bin_cmd!("mltd")
        .arg("decode")
        .arg(dir.child(relpath.join(name)).path())
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .assert()
        .failure();
}

#[test]
fn test_unpack_ex4c() {
    let dir = TempDir::new().unwrap();
    let relpath =
        Path::new("assets/imas/update/zh/202106_p10_translation_04/resources/ex4c/ex4c00116");

    cargo_bin_cmd!("mltd")
        .args(["unpack", "tests/test_ex4c.unity3d"])
        .args([OsStr::new("-o"), dir.path().as_os_str()])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .assert()
        .success();

    // the 6 textures of the comic are stacked into one image, whose height is the sum of theirs
    let comic = dir.child(relpath.join("ex4c_00116.png"));
    assert_eq!(png_size(comic.path()), (640, 125 + 466 * 3 + 490 + 180));
    comic.assert(predicate::path::eq_file("tests/test_ex4c.png"));
    assert_eq!(std::fs::read_dir(dir.child(relpath).path()).unwrap().count(), 1);
}

#[test]
fn test_unpack() {
    for case in TEST_CASES {
        let dir = TempDir::new().unwrap();

        let mut cmd = cargo_bin_cmd!("mltd");
        cmd.arg("unpack")
            .arg(case.bundle_path)
            .args([OsStr::new("-o"), dir.path().as_os_str()])
            .current_dir(env!("CARGO_MANIFEST_DIR"));

        cmd.assert().success();

        (case.predicate)(&dir, case);
    }
}

#[test]
fn test_missing_input_fails() {
    let dir = TempDir::new().unwrap();

    for command in ["unpack", "decode"] {
        cargo_bin_cmd!("mltd")
            .args([command, "missing.*", "-o", "output"])
            .current_dir(dir.path())
            .assert()
            .failure()
            .stderr(predicate::str::contains("no file matches `missing.*`"));
    }
}

#[test]
fn test_decode_literal_path_with_glob_characters() {
    let dir = TempDir::new().unwrap();
    std::fs::copy("tests/test_text.gtx", dir.child("text[1].gtx.bytes").path()).unwrap();

    cargo_bin_cmd!("mltd")
        .args(["decode", "text[1].gtx.bytes"])
        .current_dir(dir.path())
        .assert()
        .success();

    dir.child("text[1].gtx").assert(predicate::path::eq_file("tests/test_text_decrypted.gtx"));
}

#[test]
fn test_audio_args_separated_by_commas() {
    let dir = TempDir::new().unwrap();

    cargo_bin_cmd!("mltd")
        .args(["unpack", "tests/test_acb_awb.unity3d"])
        .args(["--audio-format", "flac", "--audio-codec", "flac"])
        .arg("--audio-args=-compression_level=0,-ar=48000")
        .args([OsStr::new("-o"), dir.path().as_os_str()])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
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
        .args(["unpack", "tests/test_image.unity3d", "--image-ext", "bmp"])
        .args([OsStr::new("-o"), dir.path().as_os_str()])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot write images in the format: bmp"));

    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
