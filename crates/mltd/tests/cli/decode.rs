use std::ffi::OsStr;
use std::path::Path;

use assert_cmd::cargo::cargo_bin_cmd;
use assert_fs::TempDir;
use assert_fs::prelude::*;
use predicates::prelude::*;

use crate::{ROOT, asset, mltd, wav_audio};

/// Makes a directory with encrypted text files of the given `names`.
fn text_dir(names: &[&str]) -> TempDir {
    let dir = TempDir::new().unwrap();
    for name in names {
        std::fs::copy(asset("test_text.gtx"), dir.child(name).path()).unwrap();
    }
    dir
}

/// Makes a directory with the audio files in `tests/test_acb_awb.unity3d`, as `<name>.acb` and
/// `<name>.awb`.
fn audio_dir() -> TempDir {
    let dir = TempDir::new().unwrap();
    mltd(&["bundle", "unpack", "tests/test_acb_awb.unity3d", "--raw", "-o"])
        .arg(dir.path())
        .assert()
        .success();

    for extension in ["acb", "awb"] {
        let name = format!("drama_mtg06_01.{extension}");
        let unpacked = dir.child("assets/imas/resources/adx2/drama").child(&name);
        std::fs::rename(unpacked.path(), dir.child(&name).path()).unwrap();
    }
    std::fs::remove_dir_all(dir.child("assets").path()).unwrap();
    dir
}

/// Checks that the file `name` is the decrypted text.
fn assert_text(dir: &TempDir, name: &str) {
    dir.child(name).assert(predicate::path::eq_file(asset("test_text_decrypted.gtx")));
}

/// Checks that the file `name` is the decoded audio.
fn assert_audio(dir: &TempDir, name: &str) {
    assert!(wav_audio(dir.child(name).path()) == wav_audio(&asset("test_acb_awb.wav")));
}

/// Sorted names of the files in `dir`.
fn file_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn test_unpack_raw_then_decode_audio() {
    let dir = TempDir::new().unwrap();
    let output = dir.child("assets/imas/resources/adx2/drama");

    cargo_bin_cmd!("mltd")
        .args(["bundle", "unpack", "tests/test_acb_awb.unity3d", "--raw"])
        .args([OsStr::new("-o"), dir.path().as_os_str()])
        .current_dir(ROOT)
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
        .current_dir(ROOT)
        .assert()
        .success();

    assert!(wav_audio(wav.path()) == wav_audio(&asset("test_acb_awb.wav")));
}

#[test]
fn test_unpack_raw_then_decrypt_text() {
    let dir = TempDir::new().unwrap();
    let relpath = Path::new("assets/imas/resources/textassets/zh/commu/card");
    let name = "card_blst_014mir0034_zh.gtx";

    cargo_bin_cmd!("mltd")
        .args(["bundle", "unpack", "tests/test_text.unity3d", "--raw"])
        .args([OsStr::new("-o"), dir.path().as_os_str()])
        .current_dir(ROOT)
        .assert()
        .success();

    // the encrypted text keeps `.bytes` so it is not mistaken for a decrypted one
    let raw = dir.child(relpath.join(format!("{name}.bytes")));
    raw.assert(predicate::path::eq_file(asset("test_text.gtx")));
    dir.child(relpath.join(name)).assert(predicate::path::missing());

    cargo_bin_cmd!("mltd").arg("decode").arg(raw.path()).current_dir(ROOT).assert().success();

    dir.child(relpath.join(name))
        .assert(predicate::path::eq_file(asset("test_text_decrypted.gtx")));

    // a file without `.bytes` is never decrypted in place
    cargo_bin_cmd!("mltd")
        .arg("decode")
        .arg(dir.child(relpath.join(name)).path())
        .current_dir(ROOT)
        .assert()
        .failure();
}

#[test]
fn test_decode_literal_path_with_glob_characters() {
    let dir = TempDir::new().unwrap();
    std::fs::copy(asset("test_text.gtx"), dir.child("text[1].gtx.bytes").path()).unwrap();

    cargo_bin_cmd!("mltd")
        .args(["decode", "text[1].gtx.bytes"])
        .current_dir(dir.path())
        .assert()
        .success();

    dir.child("text[1].gtx").assert(predicate::path::eq_file(asset("test_text_decrypted.gtx")));
}

#[test]
fn test_decode_skips_other_files() {
    let dir = text_dir(&["text.bin", "song.acb.bytes", "a.gtx.bytes"]);

    cargo_bin_cmd!("mltd")
        .args(["decode", "*.b*"])
        .current_dir(dir.path())
        .assert()
        .success()
        .stderr(predicate::str::contains("skipped").count(2));

    assert_text(&dir, "a.gtx");
}

#[test]
fn test_decode_text_with_any_extension() {
    let dir = text_dir(&["a.bin", "b.acb", "c", "d.bin.bytes", "text"]);

    cargo_bin_cmd!("mltd")
        .args(["decode", "text", "a.bin", "b.acb", "c", "d.bin.bytes", "text", "-o", "out"])
        .current_dir(dir.path())
        .assert()
        .success();

    assert_eq!(file_names(dir.child("out").path()), ["a.bin", "b.acb", "c", "d.bin", "text"]);
    for name in ["a.bin", "b.acb", "c", "d.bin", "text"] {
        assert_text(&dir, &format!("out/{name}"));
    }
}

#[test]
fn test_decode_text_is_never_in_place() {
    let dir = text_dir(&["a.bin", "b.bin.bytes"]);

    for args in [["a.bin", "b.bin.bytes"].as_slice(), &["a.bin", "-o", "."]] {
        cargo_bin_cmd!("mltd")
            .args(["decode", "text"])
            .args(args)
            .current_dir(dir.path())
            .assert()
            .code(1)
            .stderr(predicate::str::contains("would be decrypted in place"));
    }

    // the other file is still decrypted
    dir.child("a.bin").assert(predicate::path::eq_file(asset("test_text.gtx")));
    assert_text(&dir, "b.bin");
}

#[test]
fn test_decode_text_rejects_audio_options() {
    for option in ["--audio-format", "--audio-codec", "--audio-bitrate", "--audio-args"] {
        mltd(&["decode", "text", option, "1", "tests/test_text.gtx"])
            .assert()
            .code(2)
            .stderr(predicate::str::contains(format!("unexpected argument '{option}'")));
    }
}

#[test]
fn test_decode_audio_with_any_extension() {
    // the .acb file and the .awb file use the names of each other
    for (acb, awb) in [
        ("drama_mtg06_01.acb", "drama_mtg06_01.awb"),
        ("drama_mtg06_01.acb.bytes", "drama_mtg06_01.awb.bytes"),
        ("drama_mtg06_01.acb", "drama_mtg06_01.awb.bytes"),
        ("drama_mtg06_01.acb", "drama_mtg06_01.bin"),
        ("drama_mtg06_01.acb", "drama_mtg06_01"),
    ] {
        let dir = audio_dir();
        for (from, to) in [("drama_mtg06_01.acb", acb), ("drama_mtg06_01.awb", awb)] {
            std::fs::rename(dir.child(from).path(), dir.child(to).path()).unwrap();
        }

        cargo_bin_cmd!("mltd")
            .args(["decode", "audio", awb, "-o", "out"])
            .current_dir(dir.path())
            .assert()
            .success();

        assert_eq!(file_names(dir.child("out").path()), ["drama_mtg06_01.wav"], "{awb}");
        assert_audio(&dir, "out/drama_mtg06_01.wav");
    }
}

#[test]
fn test_decode_audio_writes_next_to_input() {
    let dir = audio_dir();

    cargo_bin_cmd!("mltd")
        .args(["decode", "audio", "*.acb", "*.awb", "--audio-format", "flac"])
        .args(["--audio-codec", "flac"])
        .current_dir(dir.path())
        .assert()
        .success();

    dir.child("drama_mtg06_01.flac").assert(predicate::path::is_file());
}

#[test]
fn test_decode_audio_rejects_other_files() {
    let dir = text_dir(&["a.gtx", "b.bytes"]);

    cargo_bin_cmd!("mltd")
        .args(["decode", "audio", "a.gtx", "b.bytes"])
        .current_dir(dir.path())
        .assert()
        .code(1)
        .stderr(predicate::str::contains("failed to decode 2 file(s)"));

    assert_eq!(file_names(dir.path()).iter().filter(|n| *n != "mltd.log").count(), 2);
}

#[test]
fn test_decode_file_with_the_name_of_a_command() {
    let dir = text_dir(&["text", "audio", "a.gtx"]);
    let decode = |args: &[&str]| {
        let mut command = cargo_bin_cmd!("mltd");
        command.arg("decode").args(args).current_dir(dir.path());
        command.assert()
    };

    // the first argument is a command
    decode(&["text"]).code(2).stderr(predicate::str::contains("Usage: mltd"));

    // these are files, which are skipped because they have no extensions
    for args in [
        ["./text", "./audio"].as_slice(),
        &["--", "text", "audio"],
        &["-o", "out", "a.gtx", "text", "audio"],
    ] {
        decode(args).success().stderr(predicate::str::contains("skipped").count(2));
    }
    assert_text(&dir, "out/a.gtx");
}

#[test]
fn test_decode_options_before_command() {
    let dir = text_dir(&["text", "a.bin"]);
    let decode = |args: &[&str]| {
        let mut command = cargo_bin_cmd!("mltd");
        command.arg("decode").args(args).current_dir(dir.path());
        command.assert()
    };

    // the options of `decode` are not for its commands
    for (args, option) in [
        (["-o", "out", "text", "a.bin"].as_slice(), "--output <DIR>"),
        (&["--audio-format", "flac", "text", "a.bin"], "--audio-format <FORMAT>"),
        (&["--audio-format", "flac", "audio", "a.bin"], "--audio-format <FORMAT>"),
        (&["a.bin", "-o", "out", "text", "a.bin"], "<PATH>..."),
    ] {
        decode(args).code(2).stderr(predicate::str::contains(format!(
            "the argument '{option}' cannot be used before the command"
        )));
    }
    dir.child("out").assert(predicate::path::missing());

    // the logging options are for all commands
    decode(&["-v", "text", "a.bin", "-o", "out"]).success();
    assert_text(&dir, "out/a.bin");
}
