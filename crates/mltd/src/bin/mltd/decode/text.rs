use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use clap::Args;
use mltd::decode::text::decrypt_file;

use super::{decode_all, output_dir_for};

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct DecodeTextArgs {
    /// The encrypted text files, which can be glob patterns
    ///
    /// All files are decrypted as text, whatever their extensions are. The output file has the name
    /// of the input file without the .bytes extension. A file is never decrypted in place, so a file
    /// without the .bytes extension requires `--output`.
    #[arg(value_name = "PATH", num_args = 1.., required = true)]
    input_paths: Vec<String>,

    /// The output directory, which is the directory of each input file by default
    #[arg(short, long, value_name = "DIR")]
    output: Option<PathBuf>,
}

/// Checks if `a` and `b` are the same file.
///
/// The paths are compared as they are if they cannot be canonicalized, e.g. a file that does not
/// exist yet.
fn is_same_file(a: &Path, b: &Path) -> bool {
    use std::fs::canonicalize;

    a == b || matches!((canonicalize(a), canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// Decrypts the text file `input` into `output_dir`, or next to `input` if it is [`None`].
///
/// `x.gtx.bytes` is decrypted to `x.gtx`. Text without `.bytes` is decrypted to the same name,
/// which is refused unless the output directory is different from the input's, because the encrypted
/// and decrypted files cannot be told apart.
pub(super) fn decrypt(input: &Path, output_dir: Option<&Path>) -> Result<()> {
    let text = if input.extension() == Some(OsStr::new("bytes")) {
        input.with_extension("")
    } else {
        input.to_owned()
    };
    let name = text.file_name().ok_or_else(|| anyhow!("`{}` has no file name", input.display()))?;
    let output = output_dir_for(input, output_dir)?.join(name);

    if is_same_file(input, &output) {
        return Err(anyhow!(
            "`{}` would be decrypted in place, use --output to write it elsewhere",
            input.display()
        ));
    }

    tracing::info!(input_path = %input.display(), output_path = %output.display(), "decrypting text");
    decrypt_file(input, &output)?;

    Ok(())
}

pub fn decode_text_files(args: &DecodeTextArgs) -> Result<()> {
    let output_dir = args.output.as_deref();

    decode_all(&args.input_paths, output_dir, |input| decrypt(input, output_dir))
}
