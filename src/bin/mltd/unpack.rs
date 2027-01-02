use std::num::NonZeroUsize;
use std::path::PathBuf;

use anyhow::{Result, anyhow};
use clap::{Args, ValueEnum};
#[cfg(feature = "decode-audio")]
use mltd::decode::audio::AudioOptions;
use mltd::unpack::pipeline::{Options, unpack_all};

#[cfg(feature = "decode-audio")]
use crate::audio::AudioArgs;
use crate::util::glob_files;

/// Library used to read Unity asset bundles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Backend {
    /// External `AssetRipper` process (deprecated; will be removed in v4.0)
    #[cfg(feature = "asset-ripper")]
    AssetRipper,

    /// Built-in pure Rust parser
    #[cfg(feature = "rabex")]
    Rabex,
}

impl Default for Backend {
    fn default() -> Self {
        #[cfg(feature = "rabex")]
        return Self::Rabex;

        #[cfg(all(feature = "asset-ripper", not(feature = "rabex")))]
        return Self::AssetRipper;
    }
}

#[derive(Debug, Args)]
#[command(author, version, about, arg_required_else_help(true))]
pub struct UnpackerArgs {
    /// The library used to read the asset bundles
    #[arg(long, value_enum, default_value_t = Backend::default(), display_order = 3)]
    pub backend: Backend,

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
    #[cfg(any(feature = "decrypt-text", feature = "decode-audio"))]
    #[arg(long, alias = "no-decrypt", display_order = 2)]
    pub raw: bool,

    #[cfg(feature = "decode-audio")]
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

    /// The path to the asset ripper executable (deprecated; will be removed in v4.0)
    #[cfg(feature = "asset-ripper")]
    #[arg(long, value_name = "PATH", display_order = 3)]
    #[arg(default_value_os_t = default_asset_ripper_path())]
    pub asset_ripper_path: PathBuf,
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

#[cfg(feature = "asset-ripper")]
#[inline]
fn default_asset_ripper_path() -> PathBuf {
    let mut path = PathBuf::from("AssetRipper");

    path.push(if cfg!(windows) { "AssetRipper.GUI.Free.exe" } else { "AssetRipper.GUI.Free" });

    path
}

impl From<&UnpackerArgs> for Options {
    fn from(args: &UnpackerArgs) -> Self {
        let mut options = Self::new(args.output.clone());
        options.image_format = args.image_ext;

        #[cfg(feature = "decrypt-text")]
        {
            options.decrypt_text = !args.raw;
        }
        #[cfg(feature = "decode-audio")]
        {
            options.decode_audio = !args.raw;
            options.audio = AudioOptions::from(&args.audio);
        }

        options
    }
}

pub fn unpack_files(args: &UnpackerArgs) -> Result<()> {
    let files = glob_files(&args.input_paths)?.into_iter();

    let options = Options::from(args);

    let failures = match args.backend {
        #[cfg(feature = "asset-ripper")]
        Backend::AssetRipper => {
            tracing::warn!(
                "the `asset-ripper` backend is deprecated and will be removed in v4.0; use the default `rabex` backend instead"
            );
            tracing::debug!(
                parallel = args.parallel,
                asset_ripper_path = %args.asset_ripper_path.display(),
                "creating AssetRippers"
            );

            #[allow(deprecated)]
            let rippers =
                mltd::unity::AssetRipper::pool(&args.asset_ripper_path, args.parallel.get())?;
            unpack_all(rippers, files, &options)
        }

        #[cfg(feature = "rabex")]
        Backend::Rabex => {
            tracing::debug!(parallel = args.parallel, "creating rabex extractors");

            unpack_all(mltd::unity::RabexExtractor::pool(args.parallel.get()), files, &options)
        }
    };

    if !failures.is_empty() {
        return Err(anyhow!("failed to unpack {} file(s)", failures.len()));
    }

    Ok(())
}
