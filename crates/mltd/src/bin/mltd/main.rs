mod args;
mod asset;
mod bundle;
mod decode;
mod manifest;
mod util;

use std::io::{IsTerminal, stderr};

use anyhow::Result;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use clap_verbosity_flag::{InfoLevel, Verbosity};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use self::asset::AssetCommand;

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
    /// List, download and compare asset manifests
    Manifest(self::manifest::ManifestArgs),

    /// Download assets
    Asset(self::asset::AssetArgs),

    /// List and unpack Unity asset bundles
    Bundle(self::bundle::BundleArgs),

    /// Decrypt text files and decode audio files
    Decode(self::decode::DecodeArgs),
}

/// Parses the command line, and exits if it is not correct.
fn parse_args() -> Cli {
    let mut command = Cli::command();
    let matches = command.get_matches_mut();

    let result = match (command.find_subcommand_mut("decode"), matches.subcommand_matches("decode"))
    {
        (Some(command), Some(matches)) => self::decode::check_matches(command, matches),
        _ => Ok(()),
    };

    result
        .and_then(|()| Cli::from_arg_matches(&matches))
        .unwrap_or_else(|e| e.format(&mut command).exit())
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
    let args = parse_args();

    // the standard output is for the results of the commands
    let subscriber = tracing_subscriber::registry().with(
        tracing_subscriber::fmt::layer()
            .compact()
            .with_ansi(stderr().is_terminal())
            .with_file(true)
            .with_line_number(true)
            .with_writer(stderr),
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
        Command::Manifest(args) => run_async(&runtime, self::manifest::manifest_main(&args)),

        Command::Asset(args) => match args.command {
            AssetCommand::Download(args) => {
                run_async(&runtime, self::asset::download::download_assets(&args))
            }
        },

        Command::Bundle(args) => self::bundle::bundle_main(&args),

        Command::Decode(args) => self::decode::decode_main(&args),
    }?;

    Ok(())
}
