//! Log output of the command line tool.

use std::error::Error;
use std::fmt::Debug;
use std::io::{IsTerminal, stderr};

use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::Layer;
use tracing_subscriber::field::{RecordFields, VisitOutput};
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::FormatFields;
use tracing_subscriber::fmt::format::{DefaultVisitor, Writer};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

/// Starts to write the logs of this workspace to the standard error.
///
/// Time and target are only shown from the debug level, and source locations at the trace level.
/// Debug builds also write the logs to `mltd.log` with all of them.
///
/// # Errors
///
/// This function fails if `mltd.log` cannot be opened.
pub fn init(level: LevelFilter) -> std::io::Result<()> {
    // the standard output is for the results of the commands
    let layer = tracing_subscriber::fmt::layer()
        .compact()
        .fmt_fields(ErrorChainFields)
        .with_ansi(stderr().is_terminal())
        .with_writer(stderr);
    let layer = if level >= LevelFilter::DEBUG {
        let show_location = level >= LevelFilter::TRACE;
        layer.with_file(show_location).with_line_number(show_location).boxed()
    } else {
        layer.without_time().with_target(false).boxed()
    };
    let subscriber = tracing_subscriber::registry().with(layer);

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
        .with(Targets::new().with_target("mltd", level).with_default(LevelFilter::OFF))
        .init();

    Ok(())
}

/// Formats the fields as the default formatter does, but errors are formatted by [`error_chain`].
struct ErrorChainFields;

impl<'writer> FormatFields<'writer> for ErrorChainFields {
    fn format_fields<R: RecordFields>(
        &self,
        writer: Writer<'writer>,
        fields: R,
    ) -> std::fmt::Result {
        let mut visitor = ErrorChainVisitor(DefaultVisitor::new(writer, true));
        fields.record(&mut visitor);
        visitor.0.finish()
    }
}

struct ErrorChainVisitor<'writer>(DefaultVisitor<'writer>);

impl Visit for ErrorChainVisitor<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.record_str(field, value);
    }

    fn record_error(&mut self, field: &Field, value: &(dyn Error + 'static)) {
        self.0.record_debug(field, &format_args!("{}", error_chain(value)));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0.record_debug(field, value);
    }
}

/// Formats an error and its sources in one line.
///
/// The messages of some errors already end with the message of the source, which is not repeated.
fn error_chain(error: &(dyn Error + 'static)) -> String {
    let mut chain = error.to_string();
    for source in std::iter::successors(error.source(), |&e| e.source()) {
        let message = source.to_string();
        if !chain.ends_with(&message) {
            chain.push_str(": ");
            chain.push_str(&message);
        }
    }

    // names in the assets can be a part of the messages, so they may have any character
    let mut line = String::with_capacity(chain.len());
    for c in chain.chars() {
        if c.is_control() {
            line.extend(c.escape_default());
        } else {
            line.push(c);
        }
    }

    line
}

#[cfg(test)]
mod tests {
    use anyhow::anyhow;

    use super::*;

    #[test]
    fn test_error_chain() {
        let cases = [
            (anyhow!("denied"), "denied"),
            (anyhow!("denied").context("cannot write"), "cannot write: denied"),
            (anyhow!("denied").context("cannot write: denied"), "cannot write: denied"),
            (anyhow!("c").context("b: c").context("a"), "a: b: c"),
            (anyhow!("a\n\x1b[31mb"), "a\\n\\u{1b}[31mb"),
        ];

        for (error, expected) in cases {
            assert_eq!(error_chain(error.as_ref()), expected);
        }
    }
}
