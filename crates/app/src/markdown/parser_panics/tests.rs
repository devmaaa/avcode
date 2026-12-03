//! The filter quiets the parser's caught panics and nothing else. The hook
//! and the logger are process-wide, so the cases that install them run in a
//! process of their own: the parent test starts this test binary again for
//! one ignored case, which acts only when the parent asked for it.

use std::process::Command;
use std::sync::Mutex;

use super::*;
use crate::markdown::{literal, shown, syntax};

#[path = "markdown-123/src/unrelated.rs"]
mod unrelated;

/// The smallest input found that makes the parser panic.
const PANICS: &str = "1. ```\n-";
/// Set by the parent for the child process it starts.
const CHILD: &str = "AVCODE_PARSER_PANIC_CHILD";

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
fn only_the_pinned_parser_package_counts_as_the_parser() {
    let registry = "/home/u/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f";
    assert!(parser_source(&format!(
        "{registry}/markdown-1.0.0/src/to_mdast.rs"
    )));
    assert!(parser_source(
        "/kache/.cargo/registry/src/index.crates.io-1/markdown-1.0.0/src/util/x.rs"
    ));
    for other in [
        "crates/app/src/markdown/parser_panics/markdown-123/src/unrelated.rs".to_owned(),
        "markdown-1.0.0/src/to_mdast.rs".to_owned(),
        "vendor/markdown-1.0.0/src/to_mdast.rs".to_owned(),
        format!("{registry}/markdown-1.0.1/src/to_mdast.rs"),
        format!("{registry}/markdown-it-1.0.0/src/lib.rs"),
        format!("{registry}/gpui-base-0.11.0/src/text/format/markdown.rs"),
    ] {
        assert!(!parser_source(&other), "{other}");
    }
}

#[test]
fn the_package_matches_the_version_the_lock_file_pins() {
    let lock = include_str!("../../../../../Cargo.lock");
    let version = lock
        .split("[[package]]")
        .find(|package| package.contains("\nname = \"markdown\"\n"))
        .and_then(|package| {
            package
                .lines()
                .find_map(|line| line.strip_prefix("version = \""))
        })
        .and_then(|version| version.strip_suffix('"'))
        .expect("the lock file names the parser");
    assert_eq!(PARSER_PACKAGE, format!("markdown-{version}"));
}

/// Runs one ignored case of this binary in a process of its own.
fn in_own_process(case: &str) -> std::process::Output {
    Command::new(std::env::current_exe().expect("the test binary"))
        .args([
            "--exact",
            case,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD, case)
        .output()
        .expect("the test binary runs again")
}

#[test]
fn the_hook_quiets_parser_panics_and_forwards_every_other() {
    let case = "markdown::parser_panics::tests::hook_case";
    let output = in_own_process(case);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{stdout}");
    assert!(
        stdout.contains("1 passed"),
        "the case did not run: {stdout}"
    );
}

#[test]
fn an_uncaught_panic_from_a_similar_path_reaches_the_default_hook() {
    let case = "markdown::parser_panics::tests::uncaught_case";
    let output = in_own_process(case);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("unrelated panic inside a similarly named directory")
            && stderr.contains("markdown-123/src/unrelated.rs"),
        "the default hook did not print it: {stderr}"
    );
}

struct Records;
static RECORDS: Records = Records;
static MESSAGES: Mutex<Vec<log::Level>> = Mutex::new(Vec::new());
static FORWARDED: AtomicUsize = AtomicUsize::new(0);

impl log::Log for Records {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        MESSAGES.lock().expect("records").push(record.level());
    }
    fn flush(&self) {}
}

#[test]
#[ignore = "run in its own process by the_hook_quiets_parser_panics_and_forwards_every_other"]
fn hook_case() {
    if std::env::var(CHILD).as_deref() != Ok("markdown::parser_panics::tests::hook_case") {
        return;
    }
    log::set_logger(&RECORDS).expect("no other logger in this process");
    log::set_max_level(log::LevelFilter::Debug);
    // A real earlier hook, counting what reaches it.
    std::panic::set_hook(Box::new(|_| {
        FORWARDED.fetch_add(1, Ordering::Relaxed);
    }));
    quiet();
    for _ in 0..2 {
        assert!(syntax::parse(PANICS).is_none());
    }
    assert_eq!(QUIETED.load(Ordering::Relaxed), 2);
    assert_eq!(FORWARDED.load(Ordering::Relaxed), 0);
    assert!(std::panic::catch_unwind(|| panic!("an ordinary panic")).is_err());
    assert_eq!(FORWARDED.load(Ordering::Relaxed), 1);
    assert!(std::panic::catch_unwind(unrelated::unrelated_panic).is_err());
    assert_eq!(FORWARDED.load(Ordering::Relaxed), 2);
    assert_eq!(QUIETED.load(Ordering::Relaxed), 2);
    let levels = MESSAGES.lock().expect("records").clone();
    let _ = std::panic::take_hook();
    assert_eq!(levels, [log::Level::Warn, log::Level::Debug]);
}

#[test]
#[ignore = "run in its own process by an_uncaught_panic_from_a_similar_path_reaches_the_default_hook"]
fn uncaught_case() {
    if std::env::var(CHILD).as_deref() != Ok("markdown::parser_panics::tests::uncaught_case") {
        return;
    }
    quiet();
    unrelated::unrelated_panic();
}
