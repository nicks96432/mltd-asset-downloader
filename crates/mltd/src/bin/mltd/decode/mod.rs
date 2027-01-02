//! The `decode` commands.

mod audio;
mod text;

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use clap::error::ErrorKind;
use clap::parser::ValueSource;
use clap::{ArgMatches, Args, Command, Subcommand};
use mltd::decode::audio::{AudioOptions, decode as decode_audio};
use mltd::decode::{AssetKind, asset_kind};
use rayon::iter::{IntoParallelIterator, ParallelIterator};

use crate::args::AudioArgs;
use crate::util::glob_files;

#[derive(Debug, Args)]
#[command(arg_required_else_help = true, subcommand_negates_reqs = true)]
#[command(override_usage = "mltd decode [OPTIONS] <PATH>...\n       mltd decode <COMMAND>")]
pub struct DecodeArgs {
    #[command(subcommand)]
    pub command: Option<DecodeCommand>,

    #[command(flatten)]
    pub auto: AutoArgs,
}

#[derive(Debug, Subcommand)]
pub enum DecodeCommand {
    /// Decrypt text files, whatever their extensions are
    Text(self::text::DecodeTextArgs),

    /// Decode audio files, whatever their extensions are
    Audio(self::audio::DecodeAudioArgs),
}

/// Arguments of `decode` without a subcommand.
#[derive(Debug, Args)]
pub struct AutoArgs {
    /// The unpacked assets to decode, which can be glob patterns
    ///
    /// The extension of a file selects the operation. Encrypted text files (.gtx, .mld) are
    /// decrypted, with or without the .bytes extension. Audio files (.acb, .awb) are decoded. Other
    /// files are skipped, and so are audio files with the .bytes extension.
    ///
    /// If the name of a file is the same as the name of a command, put `./` before it, for example
    /// `./text`.
    #[arg(value_name = "PATH", num_args = 1.., required = true)]
    pub input_paths: Vec<String>,

    /// The output directory, which is the directory of each input file by default
    #[arg(short, long, value_name = "DIR")]
    pub output: Option<PathBuf>,

    #[command(flatten)]
    pub audio: AudioArgs,
}

/// Checks that the `matches` of the `decode` command have no arguments before a subcommand, except
/// the arguments that all commands have.
///
/// The subcommand does not use these arguments, so they must not be ignored silently.
pub fn check_matches(command: &mut Command, matches: &ArgMatches) -> Result<(), clap::Error> {
    let Some((subcommand, _)) = matches.subcommand() else {
        return Ok(());
    };

    let misplaced = command
        .get_arguments()
        .filter(|arg| !arg.is_global_set())
        .find(|arg| matches.value_source(arg.get_id().as_str()) == Some(ValueSource::CommandLine))
        .map(ToString::to_string);

    misplaced.map_or(Ok(()), |arg| {
        Err(command.error(
            ErrorKind::ArgumentConflict,
            format!(
                "the argument '{arg}' cannot be used before the command '{subcommand}'\n\n  \
                 tip: to use the command, put its arguments after '{subcommand}'\n  \
                 tip: to decode a file with this name, use './{subcommand}'"
            ),
        ))
    })
}

/// What to do with an input file.
enum Task {
    /// Decrypt a text file.
    Text,

    /// Decode an audio file.
    Audio,

    /// Skip the file for the given reason.
    Skip(&'static str),
}

/// Decides what to do with `input` from its extension.
fn classify(input: &Path) -> Task {
    match asset_kind(input) {
        Some(AssetKind::Audio) if input.extension() == Some(OsStr::new("bytes")) => {
            Task::Skip("audio with the .bytes extension, use `mltd decode audio` to decode it")
        }
        Some(AssetKind::Audio) => Task::Audio,
        Some(AssetKind::EncryptedText) => Task::Text,
        None => Task::Skip("not an encrypted text or audio file"),
    }
}

/// Gets the directory for the output files of `input`.
fn output_dir_for<'a>(input: &'a Path, output_dir: Option<&'a Path>) -> Result<&'a Path> {
    output_dir
        .or_else(|| input.parent())
        .ok_or_else(|| anyhow!("`{}` has no parent directory", input.display()))
}

/// Calls `decode` with each file that `patterns` match, in parallel.
///
/// # Errors
///
/// This function fails if a pattern matches no file, or if `decode` fails for any of the files. The
/// other files are still decoded.
fn decode_all(
    patterns: &[String],
    output_dir: Option<&Path>,
    decode: impl Fn(&Path) -> Result<()> + Sync,
) -> Result<()> {
    let files = glob_files(patterns)?;

    if let Some(output_dir) = output_dir {
        std::fs::create_dir_all(output_dir)?;
    }

    let failed = files
        .into_par_iter()
        .filter(|input| {
            decode(input)
                .inspect_err(|e| {
                    tracing::warn!(input = %input.display(), error = AsRef::<dyn std::error::Error>::as_ref(e), "failed to decode file");
                })
                .is_err()
        })
        .count();

    if failed > 0 {
        return Err(anyhow!("failed to decode {failed} file(s)"));
    }

    Ok(())
}

/// Decodes the input files according to their extensions.
fn decode_auto(args: &AutoArgs) -> Result<()> {
    let output_dir = args.output.as_deref();
    let options = AudioOptions::from(&args.audio);

    decode_all(&args.input_paths, output_dir, |input| {
        match classify(input) {
            Task::Text => self::text::decrypt(input, output_dir)?,
            Task::Audio => decode_audio(input, output_dir_for(input, output_dir)?, &options)?,
            Task::Skip(reason) => {
                tracing::warn!(input = %input.display(), reason, "skipped");
            }
        }

        Ok(())
    })
}

pub fn decode_main(args: &DecodeArgs) -> Result<()> {
    match &args.command {
        Some(DecodeCommand::Text(args)) => self::text::decode_text_files(args),
        Some(DecodeCommand::Audio(args)) => self::audio::decode_audio_files(args),
        None => decode_auto(&args.auto),
    }
}
