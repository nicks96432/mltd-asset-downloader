use std::collections::BTreeSet;
use std::io::{BufWriter, ErrorKind, Write, stdout};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use clap::Args;
use mltd::pipeline::{AssetClass, ListedObject, list_objects};
use mltd::unity::RabexExtractor;
use rayon::ThreadPoolBuilder;
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};

use crate::args::ClassArgs;
use crate::util::{default_parallel, escape_control, glob_files};

/// Names of the columns.
const HEADER: [&str; 6] = ["BUNDLE", "CLASS", "PATH_ID", "NAME", "ORIGINAL_PATH", "SCRIPT"];

/// Number of bundles that each thread reads before their objects are written.
const BUNDLES_PER_THREAD: usize = 16;

#[derive(Debug, Args)]
#[command(arg_required_else_help = true)]
pub struct BundleListArgs {
    /// The asset bundles to list, which can be glob patterns
    #[arg(value_name = "PATH", num_args = 1.., required = true)]
    input_paths: Vec<String>,

    #[command(flatten)]
    classes: ClassArgs,

    /// The number of bundles to read at the same time
    #[arg(short = 'P', long, value_name = "COUNT", default_value_t = default_parallel())]
    parallel: NonZeroUsize,
}

/// Writes one line for each of the `objects` in `bundle`.
fn write_objects(
    writer: &mut impl Write,
    bundle: &Path,
    objects: &[ListedObject],
) -> std::io::Result<()> {
    let bundle = bundle.to_string_lossy();
    let bundle = escape_control(&bundle);

    for ListedObject { object, script } in objects {
        writeln!(
            writer,
            "{bundle}\t{}\t{}\t{}\t{}\t{}",
            escape_control(object.class.name()),
            object.path_id,
            escape_control(&object.name),
            escape_control(object.orig_path.as_deref().unwrap_or_default()),
            escape_control(script.as_ref().map_or("", |script| &script.class_name)),
        )?;
    }

    Ok(())
}

/// Lists the objects of `files` that are of one of the `classes` to `writer`, in the order of `files`.
/// If `classes` is [`None`], all the objects are listed.
///
/// Returns the number of bundles that cannot be read. Fails only if the list cannot be written.
fn write_list(
    writer: &mut impl Write,
    files: &[PathBuf],
    classes: Option<&BTreeSet<AssetClass>>,
    parallel: NonZeroUsize,
) -> Result<usize> {
    let threads = ThreadPoolBuilder::new()
        .num_threads(parallel.get())
        .build()
        .context("cannot create threads")?;
    let extractor = RabexExtractor::new();
    let mut failed = 0;

    let mut write_all = || -> std::io::Result<()> {
        writeln!(writer, "{}", HEADER.join("\t"))?;

        // the results of one batch are in memory at the same time
        for batch in files.chunks(parallel.get().saturating_mul(BUNDLES_PER_THREAD)) {
            let results: Vec<_> = threads.install(|| {
                batch
                    .par_iter()
                    .map_init(
                        || extractor.clone(),
                        |extractor, path| list_objects(extractor, path, classes),
                    )
                    .collect()
            });

            for (path, result) in std::iter::zip(batch, results) {
                match result {
                    Ok(objects) => write_objects(writer, path, &objects)?,
                    Err(e) => {
                        tracing::warn!(input = %path.display(), error = &e as &dyn std::error::Error, "failed to list bundle");
                        failed += 1;
                    }
                }
            }
            writer.flush()?;
        }

        Ok(())
    };

    match write_all() {
        // the reader has enough lines, e.g. `head`
        Err(e) if e.kind() == ErrorKind::BrokenPipe => {
            tracing::debug!("the standard output is closed");
        }
        result => result.context("cannot write the list")?,
    }

    Ok(failed)
}

pub fn list_bundles(args: &BundleListArgs) -> Result<()> {
    let files = glob_files(&args.input_paths)?;

    let classes = Some(args.classes.to_set()).filter(|classes| !classes.is_empty());

    let mut writer = BufWriter::new(stdout().lock());
    let failed = write_list(&mut writer, &files, classes.as_ref(), args.parallel)?;
    if failed > 0 {
        return Err(anyhow!("failed to list {failed} file(s)"));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use mltd::unity::{Class, Object};

    use super::*;

    #[test]
    fn test_write_objects_escapes_control_characters() {
        let object = |name: &str, orig_path: Option<&str>| {
            let orig_path = orig_path.map(str::to_owned);
            let object = Object::new(0, -1, Class::TextAsset, name.to_owned(), orig_path);
            ListedObject { object, script: None }
        };
        let objects = [object("a\tb\nc\u{1b}", Some("資產/a b")), object("", None)];

        let mut output = Vec::new();
        write_objects(&mut output, Path::new(r"dir\new.unity3d"), &objects).unwrap();

        assert_eq!(
            String::from_utf8(output).unwrap(),
            "dir\\new.unity3d\tTextAsset\t-1\ta\\tb\\nc\\u{1b}\t資產/a b\t\n\
             dir\\new.unity3d\tTextAsset\t-1\t\t\t\n"
        );
    }

    #[test]
    fn test_write_list_stops_if_output_is_closed() {
        struct Closed;

        impl Write for Closed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(ErrorKind::BrokenPipe.into())
            }

            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        assert_eq!(write_list(&mut Closed, &[], None, NonZeroUsize::MIN).unwrap(), 0);
    }
}
