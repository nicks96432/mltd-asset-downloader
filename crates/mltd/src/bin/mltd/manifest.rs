//! The `manifest` commands.

use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, Subcommand};
use mltd::assets::asset::{Asset, AssetInfo, Platform};
use mltd::assets::net::MatsuriApiClient;

use crate::args::PlatformArg;
use crate::util::{BarProgress, ManifestSource, create_progress_bar};

#[derive(Args)]
#[command(arg_required_else_help = true)]
pub struct ManifestArgs {
    #[command(subcommand)]
    pub command: ManifestCommand,
}

#[derive(Subcommand)]
pub enum ManifestCommand {
    /// List the available manifest versions
    List,

    /// Download a manifest from the MLTD asset server
    Download(ManifestDownloadArgs),

    /// Count the assets that are added, updated and removed between two manifests
    Diff(ManifestDiffArgs),
}

#[derive(Args)]
#[command(arg_required_else_help = true)]
pub struct ManifestDiffArgs {
    /// The old manifest, which is a version number or a file path
    #[arg(value_name = "VERSION|PATH")]
    first: ManifestSource,

    /// The new manifest, which is a version number or a file path
    #[arg(value_name = "VERSION|PATH")]
    second: ManifestSource,

    /// The platform variant, required if a manifest is a version number
    #[arg(long, value_enum, value_name = "PLATFORM")]
    platform: Option<PlatformArg>,
}

#[derive(Args)]
#[command(arg_required_else_help = true)]
pub struct ManifestDownloadArgs {
    /// The platform variant to download
    #[arg(value_enum, value_name = "PLATFORM")]
    pub platform: PlatformArg,

    /// The manifest version to download, which is the latest version by default
    #[arg(long, value_name = "VERSION")]
    pub asset_version: Option<u64>,

    /// The output path, which is the original file name of the manifest by default
    #[arg(short, long, value_name = "PATH")]
    pub output: Option<PathBuf>,
}

pub async fn download_manifest(args: &ManifestDownloadArgs) -> Result<()> {
    let asset_info = AssetInfo::manifest(args.platform.into(), args.asset_version).await?;

    let progress_bar = create_progress_bar().with_message(asset_info.filename.clone());

    Asset::download_to_file(
        &asset_info,
        args.output.as_deref(),
        Some(&mut BarProgress(&progress_bar)),
    )
    .await?;

    Ok(())
}

pub async fn diff_manifest(args: &ManifestDiffArgs) -> Result<()> {
    let platform = args.platform.map(Platform::from);
    let first_manifest = args.first.load(platform).await?;
    let second_manifest = args.second.load(platform).await?;

    let diff = first_manifest.diff(&second_manifest);

    let added_bytes: u64 = diff.added.values().map(|v| v.2 as u64).sum();
    let updated_bytes: u64 = diff.updated.values().map(|v| v.2 as u64).sum();
    let removed_bytes: u64 = diff.removed.values().map(|v| v.2 as u64).sum();

    let added_files_count = diff.added.len();
    let updated_files_count = diff.updated.len();
    let removed_files_count = diff.removed.len();

    println!("added {} files, {} bytes", added_files_count, added_bytes);
    println!("updated {} files, {} bytes", updated_files_count, updated_bytes);
    println!("removed {} files, {} bytes", removed_files_count, removed_bytes);

    Ok(())
}

pub async fn list_manifests() -> Result<()> {
    let versions = MatsuriApiClient::new().get_all_asset_versions().await?;

    for version in versions {
        println!(
            "version {:>7}: filename {}, updated at {}",
            version.version, version.manifest_filename, version.updated_at
        );
    }

    Ok(())
}

pub async fn manifest_main(args: &ManifestArgs) -> Result<()> {
    match &args.command {
        ManifestCommand::List => list_manifests().await,
        ManifestCommand::Download(args) => download_manifest(args).await,
        ManifestCommand::Diff(args) => diff_manifest(args).await,
    }
}
