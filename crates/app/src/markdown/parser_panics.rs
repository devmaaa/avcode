//! The Markdown parser (`markdown` 1.0.0) panics on some nested lists, for
//! example an ordered item that opens a fence followed by a bullet
//! (`1. ```\n-`, wooorm/markdown-rs#275). Every call to it is wrapped in
//! `catch_unwind` (avcode's in `syntax.rs`, the text view's in gpui-kit), and
//! the message is then drawn, and read by Find, as plain lines. What the
//! default panic hook would print to stderr on every such parse is dropped
//! here instead: the first one is logged once, without the text.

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

/// Whether a panic was raised in the parser crate's own sources: a path
/// with a `markdown-<version>` directory followed by `src`.
fn raised_by_parser(location: Option<&Location<'_>>) -> bool {
    location.is_some_and(|location| {
        let file = location.file().replace('\\', "/");
        let mut parts = file.split('/').peekable();
        while let Some(part) = parts.next() {
            if part
                .strip_prefix("markdown-")
                .is_some_and(|version| version.starts_with(|c: char| c.is_ascii_digit()))
                && parts.peek() == Some(&"src")
            {
                return true;
            }
        }
        false
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown::{literal, shown, syntax};

    /// The smallest input found that makes the parser panic.
    const PANICS: &str = "1. ```\n-";

    #[test]
    fn the_parser_panic_is_caught_and_find_reads_the_plain_lines_drawn() {
        let source = literal::source(PANICS);
        assert!(
            syntax::parse(&source).is_none(),
            "the parser no longer panics"
        );
        // The view draws a source it cannot parse as one paragraph of its
        // lines; Find reads the same parse.
        assert_eq!(shown::text(PANICS), "1. ```\n-\n");
    }

    #[test]
    fn a_parser_panic_is_kept_off_stderr_and_others_are_not() {
        static INSTALLED: std::sync::Once = std::sync::Once::new();
        INSTALLED.call_once(quiet);
        let before = QUIETED.load(Ordering::Relaxed);
        assert!(syntax::parse(PANICS).is_none());
        assert!(
            QUIETED.load(Ordering::Relaxed) > before,
            "the hook let it through"
        );
        assert!(!raised_by_parser(Some(Location::caller())));
    }
}
