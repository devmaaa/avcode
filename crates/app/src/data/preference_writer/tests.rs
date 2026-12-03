//! The preferences writer: newest value, failures told once, fields
//! pending only while not on disk, redundant writes dropped.

use super::*;

fn intended(key: &str, value: &str, opened: &str) -> Vec<Intended> {
    vec![Intended {
        key: key.into(),
        value: value.into(),
        opened: opened.into(),
    }]
}

#[test]
fn the_newest_value_is_written_and_a_flush_waits_for_it() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("preferences");
    let writer = PreferenceWriter::start(path.clone())?;
    for value in 0..200 {
        writer.save(format!("value {value}"));
    }
    writer.ask_flush().wait().unwrap()?;
    assert_eq!(std::fs::read_to_string(&path)?, "value 199");
    writer.save("after the flush".into());
    writer.ask_flush().wait().unwrap()?;
    assert_eq!(std::fs::read_to_string(&path)?, "after the flush");
    Ok(())
}

#[test]
fn a_failure_is_reported_once_until_a_write_succeeds() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let folder = directory.path().join("missing");
    let writer = PreferenceWriter::start(folder.join("preferences"))?;
    let mut failures = writer.events();
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    for value in 0..3 {
        writer.save(format!("value {value}"));
        assert!(writer.ask_flush().wait().unwrap().is_err());
    }
    assert!(matches!(
        Pin::new(&mut failures).poll(&mut cx),
        Poll::Ready(Some(_))
    ));
    assert!(
        Pin::new(&mut failures).poll(&mut cx).is_pending(),
        "told once"
    );
    std::fs::create_dir(&folder)?;
    writer.save("written".into());
    writer.ask_flush().wait().unwrap()?;
    std::fs::remove_dir_all(&folder)?;
    writer.save("fails again".into());
    assert!(writer.ask_flush().wait().unwrap().is_err());
    assert!(
        matches!(Pin::new(&mut failures).poll(&mut cx), Poll::Ready(Some(_))),
        "a new failure after a success is told again"
    );
    Ok(())
}

#[test]
fn each_critical_field_is_pending_until_a_write_covers_it() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let folder = directory.path().join("gone");
    let writer = PreferenceWriter::start(folder.join("preferences"))?;
    let mut events = writer.events();
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    writer.save_critical("a pin".into(), intended("pin:codex", "/new", ""));
    writer.save_critical("and a folder".into(), intended("folder:/work", "Codex", ""));
    assert!(writer.ask_flush().wait().unwrap().is_err());
    assert_eq!(
        writer.unsaved_critical(),
        ["folder:/work", "pin:codex"],
        "both remain"
    );
    assert!(writer.error().is_some(), "the reason is kept");
    let _ = Pin::new(&mut events).poll(&mut cx);
    // A later ordinary write covers both and tells the window.
    std::fs::create_dir(&folder)?;
    writer.save("ordinary".into());
    writer.ask_flush().wait().unwrap()?;
    assert!(writer.unsaved_critical().is_empty());
    assert_eq!(
        Pin::new(&mut events).poll(&mut cx),
        Poll::Ready(Some(Event::Settled))
    );
    assert!(
        !folder
            .join("preferences")
            .with_extension("pending")
            .exists(),
        "no marker file"
    );
    Ok(())
}

/// Runs the next write, if any, with the outcome given; returns
/// whether a file was written.
fn land(state: &mut State, saved: bool) -> bool {
    let Some((text, written)) = state.begin() else {
        return false;
    };
    state.finish(written, saved.then_some(text));
    true
}

#[test]
fn a_field_is_pending_only_while_its_value_is_not_on_disk() {
    let mut state = State::default();
    // Back to the saved value before the write starts: nothing pending.
    state.hand_over("new".into(), intended("pin:codex", "/new", "/old"));
    state.hand_over("old".into(), intended("pin:codex", "/old", "/old"));
    assert!(state.pending().is_empty(), "the file already holds it");
    land(&mut state, true);
    // A folder used again with the harness already saved for it.
    state.hand_over("recency".into(), intended("folder:/work", "Codex", "Codex"));
    assert!(state.pending().is_empty(), "recency alone is not pending");
    // Back to the saved value while the new one is being written: the
    // running write may replace it, so the field is pending (and said
    // to be replaceable) until a later write lands.
    state.hand_over("new".into(), intended("pin:codex", "/new", "/old"));
    let (text, running) = state.begin().unwrap();
    state.hand_over("old".into(), intended("pin:codex", "/old", "/old"));
    assert_eq!(state.replaceable(), ["pin:codex"]);
    state.finish(running, Some(text));
    assert_eq!(state.pending(), ["pin:codex"], "the newer write is due");
    assert!(state.replaceable().is_empty(), "now it is not on disk");
    land(&mut state, false);
    assert_eq!(
        state.pending(),
        ["pin:codex"],
        "a failed write changes nothing"
    );
    state.hand_over("old".into(), intended("pin:codex", "/old", "/old"));
    assert!(land(&mut state, true));
    assert!(state.pending().is_empty());
    assert!(std::mem::take(&mut state.settled), "the window is told");
}

/// The checker's ordering: B, then C while B is being written, then
/// B again. Once B lands the file holds the intended value: nothing is
/// pending, the window is told, and the queued write is dropped.
#[test]
fn a_value_back_on_disk_is_not_pending_while_a_redundant_write_waits() {
    let mut state = State::default();
    state.hand_over("B".into(), intended("pin", "B", "A"));
    let (text, written) = state.begin().unwrap();
    state.hand_over("C".into(), intended("pin", "C", "A"));
    state.hand_over("B".into(), intended("pin", "B", "A"));
    state.finish(written, Some(text));
    assert!(state.pending().is_empty(), "the file holds B");
    assert!(state.settled, "the window is told");
    assert!(!land(&mut state, true), "the redundant write is dropped");
}

/// Three choices of a pin (A on disk, B, C), the first one's write
/// running while the other two are made, then landing or failing:
/// the field is pending exactly while the file does not hold the
/// intended value or a running write may replace it, and a queued
/// write that would change nothing is dropped.
#[test]
fn every_three_choice_ordering_follows_the_file() {
    let values = ["A", "B", "C"];
    for first in values {
        for second in values {
            for third in values {
                for lands in [true, false] {
                    check_ordering([first, second, third], lands);
                }
            }
        }
    }
}

/// One ordering of [`every_three_choice_ordering_follows_the_file`].
fn check_ordering(choices: [&str; 3], lands: bool) {
    let mut state = State::default();
    let mut current = "A";
    let mut running = None;
    let mut queued = false;
    for choice in choices {
        if choice == current {
            continue;
        }
        current = choice;
        state.hand_over(current.into(), intended("pin", current, "A"));
        if running.is_none() {
            running = Some((state.begin().unwrap(), current));
        } else {
            queued = true;
        }
    }
    let case = format!("{} lands={lands}", choices.concat());
    let Some(((text, written), writing)) = running else {
        assert!(state.pending().is_empty(), "{case}");
        return;
    };
    let pending = current != "A" || writing != current;
    assert_eq!(!state.pending().is_empty(), pending, "{case}");
    let replaceable = pending && current == "A";
    assert_eq!(!state.replaceable().is_empty(), replaceable, "{case}");
    state.finish(written, lands.then_some(text));
    let disk = if lands { writing } else { "A" };
    assert_eq!(!state.pending().is_empty(), current != disk, "{case}");
    assert!(state.replaceable().is_empty(), "{case}");
    let wrote = land(&mut state, true);
    // The file's text is known once this writer wrote it.
    let due = queued && (current != disk || !lands);
    assert_eq!(wrote, due, "{case}: redundant write kept");
    // Without a later change, a failed value waits for Retry.
    let left = current != disk && !due;
    assert_eq!(!state.pending().is_empty(), left, "{case}");
}

#[test]
fn cancelling_drops_what_is_not_yet_written() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("preferences");
    let writer = PreferenceWriter::start(path.clone())?;
    writer.save("committed".into());
    writer.ask_flush().wait().unwrap()?;
    writer.cancel();
    writer.save_critical("dropped".into(), intended("pin:codex", "/new", ""));
    assert!(writer.unsaved_critical().is_empty());
    thread::sleep(std::time::Duration::from_millis(50));
    assert_eq!(
        std::fs::read_to_string(&path)?,
        "committed",
        "a committed value stays"
    );
    Ok(())
}

#[test]
fn dropping_the_writer_does_not_wait_for_it() -> io::Result<()> {
    let directory = tempfile::tempdir()?;
    let writer = PreferenceWriter::start(directory.path().join("preferences"))?;
    let started = std::time::Instant::now();
    writer.save("x".repeat(1024));
    drop(writer);
    assert!(started.elapsed() < std::time::Duration::from_millis(100));
    Ok(())
}
