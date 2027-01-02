//! The `bundle` commands.

mod list;
mod unpack;

use anyhow::Result;
use clap::{Args, Subcommand};

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct BundleArgs {
    #[command(subcommand)]
    pub command: BundleCommand,
}

#[derive(Debug, Subcommand)]
pub enum BundleCommand {
    /// List the objects in asset bundles
    ///
    /// The list goes to the standard output, and the logs go to the standard error. The first line
    /// has the column names, and each subsequent line has one object. Tabs separate the columns:
    ///
    /// - `BUNDLE`: the path of the bundle
    /// - `CLASS`: the Unity class of the object
    /// - `PATH_ID`: the ID of the object in its file
    /// - `NAME`: the name of the object, which can be empty
    /// - `ORIGINAL_PATH`: the path of the object before it was bundled
    ///
    /// If the bundle does not record the original path of an object, the path is made from its class
    /// and its name, for example `assets/Sprite/name`. `AssetBundle` objects have no original path.
    /// Control characters are escaped, for example a tab becomes `\t`.
    #[command(verbatim_doc_comment)]
    List(self::list::BundleListArgs),

    /// Unpack the texts, images and audio in asset bundles
    Unpack(self::unpack::BundleUnpackArgs),
}

pub fn bundle_main(args: &BundleArgs) -> Result<()> {
    match &args.command {
        BundleCommand::List(args) => self::list::list_bundles(args),
        BundleCommand::Unpack(args) => self::unpack::unpack_bundles(args),
    }
}
