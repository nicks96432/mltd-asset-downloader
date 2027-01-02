mod args;
mod asset;
mod bundle;
mod decode;
mod log;
mod manifest;
mod util;

use anyhow::Result;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use clap_verbosity_flag::{InfoLevel, Verbosity};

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
            tracing::warn!(error = &e as &dyn std::error::Error, "failed to listen for Ctrl+C");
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

    self::log::init(args.verbose.tracing_level_filter())?;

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
