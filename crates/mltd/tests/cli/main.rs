//! Tests of the `mltd` command line tool.

mod bundle;
mod decode;

use std::path::{Path, PathBuf};

use assert_cmd::Command;
use assert_cmd::cargo::cargo_bin_cmd;
use assert_fs::TempDir;
use predicates::prelude::*;

/// The workspace root, which has the test assets in `tests`.
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// Path of the test asset `name`.
fn asset(name: &str) -> PathBuf {
    Path::new(ROOT).join("tests").join(name)
}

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

/// Makes the command `mltd <args>`, which runs in the workspace root.
fn mltd(args: &[&str]) -> Command {
    let mut command = cargo_bin_cmd!("mltd");
    command.args(args).current_dir(ROOT);
    command
}

#[test]
fn test_help_of_all_commands() {
    for command in [
        "",
        "manifest",
        "manifest list",
        "manifest download",
        "manifest diff",
        "asset",
        "asset download",
        "bundle",
        "bundle list",
        "bundle unpack",
        "decode",
        "decode text",
        "decode audio",
    ] {
        let args: Vec<_> = command.split_whitespace().chain(["--help"]).collect();
        mltd(&args)
            .assert()
            .success()
            .stdout(predicate::str::contains("Usage: mltd"))
            .stderr(predicate::str::is_empty());
    }
}

#[test]
fn test_old_commands_are_rejected() {
    for args in [
        ["download", "android"].as_slice(),
        &["unpack", "tests/test_text.unity3d"],
        &["extract", "tests/test_text.unity3d"],
    ] {
        mltd(args)
            .assert()
            .code(2)
            .stdout(predicate::str::is_empty())
            .stderr(predicate::str::contains(format!("unrecognized subcommand '{}'", args[0])));
    }

    mltd(&["bundle", "unpack", "tests/test_text.unity3d", "--no-decrypt"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("unexpected argument '--no-decrypt'"));
}

#[test]
fn test_manifest_diff_of_files() {
    mltd(&["manifest", "diff", "tests/test1.msgpack", "tests/test2.msgpack"])
        .assert()
        .success()
        .stdout(predicate::str::is_match(r"^added \d+ files, \d+ bytes\nupdated \d+ files, \d+ bytes\nremoved \d+ files, \d+ bytes\n$").unwrap());
}

#[test]
fn test_versions_require_platform() {
    // this fails before the download
    mltd(&["manifest", "diff", "1", "2"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("platform is required"));
}

#[test]
fn test_asset_download_manifest_requires_version() {
    mltd(&["asset", "download", "android", "--manifest", "tests/test1.msgpack"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--asset-version <VERSION>"));
}

#[test]
fn test_missing_input_fails() {
    let dir = TempDir::new().unwrap();

    for command in ["bundle list", "bundle unpack", "decode", "decode text", "decode audio"] {
        cargo_bin_cmd!("mltd")
            .args(command.split(' '))
            .arg("missing.*")
            .current_dir(dir.path())
            .assert()
            .failure()
            .stderr(predicate::str::contains("no file matches `missing.*`"));
    }
}
