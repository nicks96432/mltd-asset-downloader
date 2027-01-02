use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use clap::Args;
use mltd::decode::audio::{AudioOptions, decode as decode_audio};
use tempfile::TempDir;

use super::{decode_all, output_dir_for};
use crate::args::AudioArgs;

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct DecodeAudioArgs {
    /// The audio files, which can be glob patterns
    ///
    /// All files are decoded as audio, whatever their extensions are. The content of a file tells if
    /// it is an .acb or .awb file when the extension is .bytes or is incorrect. Other formats of
    /// vgmstream require their usual extensions, with or without .bytes.
    ///
    /// An .acb file and its .awb file must have the same name and be in the same directory.
    #[arg(value_name = "PATH", num_args = 1.., required = true)]
    input_paths: Vec<String>,

    /// The output directory, which is the directory of each input file by default
    #[arg(short, long, value_name = "DIR")]
    output: Option<PathBuf>,

    #[command(flatten)]
    audio: AudioArgs,
}

/// Tells the extension of the CRI audio file `path` from its content.
///
/// Returns [`None`] if it is not an `.acb` or `.awb` file.
fn detect_extension(path: &Path) -> std::io::Result<Option<&'static str>> {
    let mut magic = Vec::with_capacity(4);
    std::fs::File::open(path)?.take(4).read_to_end(&mut magic)?;

    Ok(match magic.as_slice() {
        b"@UTF" => Some("acb"),
        b"AFS2" => Some("awb"),
        _ => None,
    })
}

/// Copies `input` to a temporary directory, with a name that vgmstream can recognize.
///
/// `path` is the path of `input` without the `.bytes` extension, and `extension` is the extension
/// for its content, or [`None`] to keep the one of `path`. An `.acb` file and its `.awb` file need
/// each other, so the other file is also copied if it exists.
fn copy_with_extension(
    input: &Path,
    path: &Path,
    extension: Option<&str>,
) -> Result<(TempDir, PathBuf)> {
    let dir = tempfile::tempdir().context("cannot create a temporary directory")?;
    let copy = |from: &Path, to: &Path| -> Result<PathBuf> {
        let name = to.file_name().ok_or_else(|| anyhow!("`{}` has no file name", to.display()))?;
        let to = dir.path().join(name);
        std::fs::copy(from, &to).with_context(|| format!("cannot copy `{}`", from.display()))?;

        Ok(to)
    };

    let copied = match extension {
        Some(extension) => copy(input, &path.with_extension(extension))?,
        None => copy(input, path)?,
    };

    let pair = match extension {
        Some("acb") => Some(path.with_extension("awb")),
        Some("awb") => Some(path.with_extension("acb")),
        _ => None,
    };
    if let Some(pair) = pair {
        let mut pair_bytes = OsString::from(&pair);
        pair_bytes.push(".bytes");

        let source = [pair.as_path(), Path::new(&pair_bytes)]
            .into_iter()
            .find(|source| *source != input && source.is_file());
        if let Some(source) = source {
            copy(source, &pair)?;
        }
    }

    Ok((dir, copied))
}

/// Decodes the audio file `input` into `output_dir`, whatever its extension is.
///
/// vgmstream does not open a file if its extension is not correct for the format.
fn decode(input: &Path, output_dir: &Path, options: &AudioOptions) -> Result<()> {
    let has_bytes = input.extension() == Some(OsStr::new("bytes"));
    let extension = detect_extension(input)
        .with_context(|| format!("cannot read audio `{}`", input.display()))?;

    if !has_bytes {
        let Err(e) = decode_audio(input, output_dir, options) else {
            return Ok(());
        };

        // other formats can have the same magic number, so the real extension is used first
        let is_correct =
            |extension| input.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension));
        if extension.is_none_or(is_correct) {
            return Err(e.into());
        }
        tracing::debug!(input_path = %input.display(), error = ?e, extension, "trying the extension for the content");
    }

    let path = if has_bytes { input.with_extension("") } else { input.to_owned() };
    let (_dir, copied) = copy_with_extension(input, &path, extension)?;
    decode_audio(&copied, output_dir, options)?;

    Ok(())
}

pub fn decode_audio_files(args: &DecodeAudioArgs) -> Result<()> {
    let output_dir = args.output.as_deref();
    let options = AudioOptions::from(&args.audio);

    decode_all(&args.input_paths, output_dir, |input| {
        decode(input, output_dir_for(input, output_dir)?, &options)
    })
}
