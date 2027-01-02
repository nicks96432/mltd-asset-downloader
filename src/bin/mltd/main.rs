#![warn(unsafe_code, clippy::all, clippy::pedantic)]
#![allow(clippy::uninlined_format_args)] // I think uninlined args are more readable

#[cfg(feature = "decode-audio")]
mod audio;
#[cfg(any(feature = "decrypt-text", feature = "decode-audio"))]
mod decode;

#[cfg(feature = "download")]
mod download;

#[cfg(feature = "unpack")]
mod unpack;

mod manifest;
mod util;

use std::io::{IsTerminal, stdout};

use anyhow::Result;
use clap::{Parser, Subcommand};
use clap_verbosity_flag::{InfoLevel, Verbosity};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

#[derive(Parser)]
#[command(author, version = env!("VERGEN_GIT_DESCRIBE"), long_version = env!("MLTD_VERSION_LONG"))]
#[command(about, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    pub command: Command,

    #[command(flatten)]
    pub verbose: Verbosity<InfoLevel>,
}

#[derive(Subcommand)]
enum Command {
    /// Decrypt text and audio assets
    #[cfg(any(feature = "decrypt-text", feature = "decode-audio"))]
    Decode(self::decode::DecoderArgs),

    /// Download assets from MLTD asset server
    #[cfg(feature = "download")]
    Download(self::download::DownloaderArgs),

    /// Unpack files from MLTD asset bundles
    #[cfg(feature = "unpack")]
    Unpack(self::unpack::UnpackerArgs),

    /// Download manifest from MLTD asset server
    Manifest(self::manifest::ManifestArgs),
}

fn run_async<F: std::future::Future<Output = Result<()>>>(
    runtime: &tokio::runtime::Runtime,
    fut: F,
) -> Result<()> {
    let interrupted = async {
        if let Err(e) = tokio::signal::ctrl_c().await {
            tracing::warn!(error = ?e, "failed to listen for Ctrl+C");
            std::future::pending::<()>().await;
        }
    };

    runtime.block_on(async {
        tokio::select! {
            result = fut => result,
            () = interrupted => {
                tracing::warn!("interrupted, cleaning up");
                Err(anyhow::anyhow!("interrupted"))
            }
        }
    })
}

fn main() -> Result<()> {
    let args = Cli::parse();

    let subscriber = tracing_subscriber::registry().with(
        tracing_subscriber::fmt::layer()
            .compact()
            .with_ansi(stdout().is_terminal())
            .with_file(true)
            .with_line_number(true),
    );

    #[cfg(debug_assertions)]
    let subscriber = subscriber.with(
        tracing_subscriber::fmt::layer()
            .compact()
            .with_ansi(false)
            .with_file(true)
            .with_line_number(true)
            .with_writer(std::fs::OpenOptions::new().append(true).create(true).open("mltd.log")?),
    );

    subscriber
        .with(
            tracing_subscriber::filter::Targets::new()
                .with_target("mltd", args.verbose)
                .with_default(LevelFilter::OFF),
        )
        .init();

    let runtime = tokio::runtime::Runtime::new()?;

    match args.command {
        #[cfg(any(feature = "decrypt-text", feature = "decode-audio"))]
        Command::Decode(d) => self::decode::decode_files(&d),

        #[cfg(feature = "download")]
        Command::Download(d) => run_async(&runtime, self::download::download_assets(&d)),

        #[cfg(feature = "unpack")]
        Command::Unpack(e) => {
            // AssetRipper requires running outside of tokio runtime because of reqwest blocking
            self::unpack::unpack_files(&e)
        }

        Command::Manifest(m) => run_async(&runtime, self::manifest::manifest_main(&m)),
    }?;

    Ok(())
}
