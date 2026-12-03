//! Captures diagnostics emitted on the calling test thread.

use std::cell::RefCell;
use std::sync::Once;

thread_local! {
    static MESSAGES: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

pub(crate) fn capture(run: impl FnOnce()) -> Vec<String> {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        log::set_logger(&Capture).unwrap();
        log::set_max_level(log::LevelFilter::Debug);
    });
    MESSAGES.with_borrow_mut(|entries| *entries = Some(Vec::new()));
    run();
    MESSAGES.with_borrow_mut(|entries| entries.take().unwrap())
}

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }

    fn log(&self, record: &log::Record<'_>) {
        MESSAGES.with_borrow_mut(|entries| {
            if let Some(entries) = entries {
                entries.push(record.args().to_string());
            }
        });
    }

    fn flush(&self) {}
}
