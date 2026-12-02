//! The Markdown parser (`markdown` 1.0.0) panics on some nested lists, for
//! example an ordered item that opens a fence followed by a bullet
//! (`1. ```\n-`, wooorm/markdown-rs#275). Every call to it is wrapped in
//! `catch_unwind` (avcode's in `syntax.rs`, the text view's in gpui-kit), and
//! the message is then drawn, and read by Find, as plain lines. What the
//! default panic hook would print to stderr on every such parse is dropped
//! here instead: the first one is logged once, without the text. Only a
//! panic located in the pinned parser package's own sources is dropped;
//! every other panic reaches the earlier hook.

use std::panic::{Location, PanicHookInfo};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Parser panics kept off stderr since the process started.
static QUIETED: AtomicUsize = AtomicUsize::new(0);

/// Puts a filter in front of the process's panic hook. Called once at
/// startup, after logging is set up; any panic not raised inside the
/// parser crate reaches the earlier hook unchanged.
pub(crate) fn quiet() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info: &PanicHookInfo<'_>| {
        if !raised_by_parser(info.location()) {
            previous(info);
            return;
        }
        if QUIETED.fetch_add(1, Ordering::Relaxed) == 0 {
            log::warn!("the Markdown parser failed on a message; it is drawn as plain text");
        } else {
            log::debug!("the Markdown parser failed again; drawn as plain text");
        }
    }));
}

/// The parser's package as Cargo unpacks it from crates.io: its name and the
/// version the lock file pins (a test keeps the two equal).
const PARSER_PACKAGE: &str = "markdown-1.0.0";

/// Whether a panic was raised in the parser's own sources.
fn raised_by_parser(location: Option<&Location<'_>>) -> bool {
    location.is_some_and(|location| parser_source(location.file()))
}

/// Whether `file` is a source of the pinned parser package as Cargo
/// unpacks it: `…/registry/src/index.crates.io-<hash>/markdown-1.0.0/src/…`.
/// Anything else, a vendored copy included, is not quieted: its panics
/// reach the earlier hook.
fn parser_source(file: &str) -> bool {
    let file = file.replace('\\', "/");
    let parts: Vec<&str> = file.split('/').collect();
    parts.windows(5).any(|window| {
        matches!(
            window,
            ["registry", "src", index, package, "src"]
                if index.starts_with("index.crates.io-") && *package == PARSER_PACKAGE
        )
    })
}

#[cfg(test)]
mod tests;
