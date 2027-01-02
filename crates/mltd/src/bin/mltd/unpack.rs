use std::num::NonZeroUsize;
use std::path::PathBuf;

use anyhow::{Result, anyhow};
use clap::Args;
use mltd::decode::audio::AudioOptions;
use mltd::pipeline::{Options, unpack_all};
use mltd::unity::RabexExtractor;

use crate::audio::AudioArgs;
use crate::util::glob_files;

#[derive(Debug, Args)]
#[command(author, version, about, arg_required_else_help(true))]
pub struct UnpackerArgs {
    /// The input files, supports glob patterns
    #[arg(value_name = "PATH", num_args = 1.., required = true)]
    pub input_paths: Vec<String>,

    /// The output directory
    ///
    /// If different images or texts have the same path, the name of the bundle is added to their
    /// file names
    #[arg(short, long, value_name = "DIR", display_order = 1)]
    #[arg(default_value_os_t = PathBuf::from("output"))]
    pub output: PathBuf,

    /// Write encrypted text and audio assets as is
    #[arg(long, alias = "no-decrypt", display_order = 2)]
    pub raw: bool,

    #[clap(flatten)]
    pub audio: AudioArgs,

    /// Extension for image output
    #[arg(long, value_name = "EXT", display_order = 2)]
    #[arg(value_parser = parse_image_format, default_value = "png")]
    pub image_ext: image::ImageFormat,

    /// The number of asset to unpack at the same time
    #[arg(short = 'P', long, value_name = "CPUS", display_order = 2)]
    #[arg(default_value_t = std::thread::available_parallelism().unwrap_or_else(|_|1.try_into().unwrap()))]
    pub parallel: NonZeroUsize,
}

/// Parses string to image format
fn parse_image_format(s: &str) -> Result<image::ImageFormat> {
    let Some(image_format) = image::ImageFormat::from_extension(s) else {
        return Err(anyhow!("invalid image format: {}", s));
    };
    if !image_format.writing_enabled() {
        return Err(anyhow!("this build cannot write images in the format: {}", s));
    }

    Ok(image_format)
}

impl From<&UnpackerArgs> for Options {
    fn from(args: &UnpackerArgs) -> Self {
        let mut options = Self::new(args.output.clone());
        options.image_format = args.image_ext;
        options.decrypt_text = !args.raw;
        options.decode_audio = !args.raw;
        options.audio = AudioOptions::from(&args.audio);

        options
    }
}

pub fn unpack_files(args: &UnpackerArgs) -> Result<()> {
    let files = glob_files(&args.input_paths)?.into_iter();

    let options = Options::from(args);

    tracing::debug!(parallel = args.parallel, "creating extractors");
    let failures = unpack_all(RabexExtractor::pool(args.parallel.get()), files, &options);

    if !failures.is_empty() {
        return Err(anyhow!("failed to unpack {} file(s)", failures.len()));
    }

    Ok(())
}
