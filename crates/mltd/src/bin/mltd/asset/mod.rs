//! The `asset` commands.

pub mod download;

use clap::{Args, Subcommand};

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct AssetArgs {
    #[command(subcommand)]
    pub command: AssetCommand,
}

#[derive(Debug, Subcommand)]
pub enum AssetCommand {
    /// Download assets from the MLTD asset server
    Download(self::download::AssetDownloadArgs),
}
