use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::LazyLock;

use anyhow::{Result, anyhow};
use clap::Args;
use mltd::decode::audio::AudioOptions;
use mltd::pipeline::{AssetClass, Options, unpack_all};
use mltd::unity::RabexExtractor;

use crate::args::{AudioArgs, ClassArgs};
use crate::util::{default_parallel, glob_files};

/// Default value of `--class`.
///
/// It is one value, so that the help text shows it with the commas.
static DEFAULT_CLASSES: LazyLock<String> = LazyLock::new(|| {
    AssetClass::DEFAULT.iter().map(|class| class.name()).collect::<Vec<_>>().join(",")
});

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
#[command(mut_arg("classes", |arg| arg.default_value(DEFAULT_CLASSES.as_str())))]
pub struct BundleUnpackArgs {
    /// The asset bundles to unpack, which can be glob patterns
    #[arg(value_name = "PATH", num_args = 1.., required = true)]
    pub input_paths: Vec<String>,

    /// The output directory
    ///
    /// If different images or texts have the same path, the name of the bundle is added to their
    /// file names.
    #[arg(short, long, value_name = "DIR", display_order = 1)]
    #[arg(default_value_os_t = PathBuf::from("output"))]
    pub output: PathBuf,

    #[command(flatten)]
    pub classes: ClassArgs,

    /// Write text and audio assets as they are, without decryption and decoding
    #[arg(long, display_order = 2)]
    pub raw: bool,

    #[command(flatten)]
    pub audio: AudioArgs,

    /// Image output format, which is also the extension of the output files, such as png, jpg or webp
    #[arg(long, value_name = "EXT", display_order = 2)]
    #[arg(value_parser = parse_image_format, default_value = "png")]
    pub image_ext: image::ImageFormat,

    /// The number of bundles to unpack at the same time
    #[arg(short = 'P', long, value_name = "COUNT", display_order = 2)]
    #[arg(default_value_t = default_parallel())]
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

impl From<&BundleUnpackArgs> for Options {
    fn from(args: &BundleUnpackArgs) -> Self {
        let mut options = Self::new(args.output.clone());
        options.classes = args.classes.to_set();
        options.image_format = args.image_ext;
        options.decrypt_text = !args.raw;
        options.decode_audio = !args.raw;
        options.audio = AudioOptions::from(&args.audio);

        options
    }
}

pub fn unpack_bundles(args: &BundleUnpackArgs) -> Result<()> {
    let files = glob_files(&args.input_paths)?.into_iter();

    let options = Options::from(args);

    tracing::debug!(parallel = args.parallel, "creating extractors");
    let failures = unpack_all(RabexExtractor::pool(args.parallel.get()), files, &options);

    if !failures.is_empty() {
        return Err(anyhow!("failed to unpack {} file(s)", failures.len()));
    }

    Ok(())
}
