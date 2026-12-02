//! Exercise replay pages, model changes and collapsed children in a windowless render.

use std::time::Duration;

use avcode_engine::{EngineConfig, Script};
use avcode_events::{
    EngineEvent, ThreadEvent, ToolCall, ToolCallContent, ToolCallId, ToolKind, ToolStatus,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{ListOffset, ScrollDelta, point, px, size};

use super::{Fixture, Result};
use crate::{data::PreferenceFile, snapshots::scenes, thread::Item};

pub(super) fn paging(mode: ThemeMode) -> Result<()> {
    let mut fixture = Fixture::new("long-thread", 0., size(px(960.), px(660.)), mode)?;
    scenes::history(&mut fixture)?;
    let id = fixture
        .read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
        .ok_or("no thread")?;
    fixture.window(|window, cx| window.input("Keep my draft while paging", cx))?;
    fixture.update(|view, _, _| view.unload_active_thread())?;
    fixture.open(&id)?;
    let loaded = fixture.read(|view| {
        view.active_tab()
            .map_or(0, |tab| tab.copy.borrow().timeline.prompts().len())
    });
    if loaded == 0 || loaded >= 500 {
        return Err("opening did not load just the newest page".into());
    }
    check_copy_scope(&mut fixture)?;
    let list = fixture
        .read(|view| view.active_tab().map(|tab| tab.list.clone()))
        .ok_or("no list")?;
    list.scroll_to(ListOffset {
        item_ix: 2,
        offset_in_item: px(3.),
    });
    fixture.frame()?;
    fixture.window(|window, cx| {
        window.scroll(
            "conversation",
            ScrollDelta::Pixels(point(px(0.), px(2.))),
            cx,
        );
    })?;
    let anchor = fixture
        .read(|view| view.active_tab().and_then(|tab| tab.anchor()))
        .ok_or("no anchor")?;
    fixture.wait("older page after a scroll near the top", |view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().timeline.prompts().len() > loaded)
    })?;
    if !fixture.read(|view| {
        view.active_tab().is_some_and(|tab| {
            tab.anchor().is_some_and(|(seq, position)| {
                seq == anchor.0 && position.offset_in_item == anchor.1.offset_in_item
            }) && tab.draft.as_ref() == "Keep my draft while paging"
        })
    }) {
        return Err("the older page moved the reading position or draft".into());
    }
    catch_up(&mut fixture)
}

/// Copying the thread reads the history not yet loaded and leaves the thread
/// on screen as it was.
fn check_copy_scope(fixture: &mut Fixture) -> Result<()> {
    let loaded = |view: &crate::view::WorkspaceView| {
        view.active_tab()
            .map_or(0, |tab| tab.copy.borrow().items().len())
    };
    let before = fixture.read(loaded);
    check_copy_yields(fixture)?;
    fixture.window(|window, cx| {
        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(String::new()));
        window.press("cmd-shift-c", cx);
    })?;
    let mut copy = None;
    for _ in 0..200 {
        fixture.frame()?;
        copy = fixture.window(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()))?;
        if copy.as_ref().is_some_and(|copy| !copy.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let copy = copy.unwrap_or_default();
    if copy.contains("loaded history only")
        || !copy.contains("Check log entry **001**.")
        || !copy.contains("Check log entry **500**.")
    {
        return Err("copying the thread did not include its whole history".into());
    }
    if fixture.read(loaded) != before {
        return Err("copying the thread changed the loaded conversation".into());
    }
    let (_, on_window) = crate::view::thread_copy::worker::written();
    if on_window != 0 {
        return Err("Copy thread wrote its Markdown on the window thread".into());
    }
    let notice = fixture.read(|view| view.snapshot_composer_notice());
    if notice.as_deref() != Some(crate::view::thread_copy::COPIED) {
        return Err(format!("a finished copy did not say so: {notice:?}").into());
    }
    // Copying anything else makes "Thread copied." untrue.
    fixture.window(|_, cx| {
        crate::clipboard::write(cx, gpui_kit::ClipboardItem::new_string("later".into()));
    })?;
    fixture.frame()?;
    let notice = fixture.read(|view| view.snapshot_composer_notice());
    if notice.is_some_and(|notice| notice.contains(crate::view::thread_copy::COPIED)) {
        return Err("the copy notice stayed after another copy".into());
    }
    fixture.window(|window, cx| window.press("cmd-f", cx))?;
    fixture.frame()?;
    if !fixture.window(|window, _| window.try_find("thread-search").is_some())? {
        return Err("search was unavailable while older history remained".into());
    }
    fixture.window(|window, cx| window.press("escape", cx))
}

/// A copy that reads pages says so, even beside another notice, and never
/// overwrites what was copied while it read: other text, an image over an
/// empty clipboard, or the same text copied again in avcode.
fn check_copy_yields(fixture: &mut Fixture) -> Result<()> {
    use gpui_kit::{ClipboardEntry, ClipboardItem, Image, ImageFormat};
    const OWN: &str = "Copied by the person meanwhile";
    let image = || ClipboardItem {
        entries: vec![ClipboardEntry::Image(Image::from_bytes(
            ImageFormat::Png,
            vec![1, 2, 3],
        ))],
    };
    type Meanwhile = fn(&mut gpui_kit::App);
    let cases: [(Option<ClipboardItem>, Meanwhile); 3] = [
        (Some(ClipboardItem::new_string(String::new())), |cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(OWN.into()));
        }),
        (None, |cx| {
            cx.write_to_clipboard(ClipboardItem {
                entries: vec![ClipboardEntry::Image(Image::from_bytes(
                    ImageFormat::Png,
                    vec![1, 2, 3],
                ))],
            });
        }),
        (Some(ClipboardItem::new_string(OWN.into())), |cx| {
            crate::clipboard::write(cx, ClipboardItem::new_string(OWN.into()));
        }),
    ];
    for (index, (before, meanwhile)) in cases.into_iter().enumerate() {
        let expected = if index == 1 {
            Some(image())
        } else {
            Some(ClipboardItem::new_string(OWN.into()))
        };
        fixture.update(|view, _, _| view.snapshot_set_notice("An earlier notice."))?;
        fixture.window(|window, cx| {
            match before {
                Some(item) => cx.write_to_clipboard(item),
                None => cx.write_to_clipboard(ClipboardItem {
                    entries: Vec::new(),
                }),
            }
            window.press("cmd-shift-c", cx);
        })?;
        let notice = fixture.read(|view| view.snapshot_composer_notice());
        if !notice
            .as_deref()
            .is_some_and(|notice| notice.starts_with(crate::view::thread_copy::COPYING))
        {
            return Err(format!("a copy reading history said nothing: {notice:?}").into());
        }
        fixture.window(|_, cx| meanwhile(cx))?;
        fixture.wait("the superseded copy to finish", |view| {
            view.snapshot_composer_notice()
                .is_some_and(|notice| notice.starts_with(crate::view::thread_copy::SUPERSEDED))
        })?;
        let clipboard = fixture.window(|_, cx| cx.read_from_clipboard())?;
        if clipboard != expected {
            return Err(format!(
                "a late thread copy overwrote what was copied meanwhile (case {index})"
            )
            .into());
        }
        fixture.update(|view, _, _| view.snapshot_set_notice(""))?;
    }
    Ok(())
}

fn catch_up(fixture: &mut Fixture) -> Result<()> {
    let anchor = fixture.read(|view| view.active_tab().and_then(|tab| tab.anchor()));
    let requested = fixture.update(|view, window, cx| {
        view.apply_batch(vec![EngineEvent::ThreadStreamLagged], window, cx);
        view.active_tab()
            .is_some_and(|tab| tab.history.recovering())
    })?;
    if !requested {
        return Err("the lag notice did not request a replay".into());
    }
    fixture.wait("lag catch-up to settle", |view| {
        view.active_tab()
            .is_some_and(|tab| !tab.history.recovering())
    })?;
    if fixture.read(|view| view.active_tab().and_then(|tab| tab.anchor())) != anchor {
        return Err("lag recovery moved the reading position".into());
    }
    Ok(())
}

pub(super) fn resynchronize_waiting_decisions(mode: ThemeMode) -> Result<()> {
    let mut fixture = Fixture::with_config(
        EngineConfig::default().script_delay_factor(0.),
        size(px(960.), px(660.)),
        mode,
    )?;
    let permission = fixture.start("permission", None)?;
    fixture.prompt("Check a permission.")?;
    let question = fixture.start("question-options", None)?;
    fixture.prompt("Ask a question.")?;
    let decisions = |view: &crate::view::WorkspaceView| {
        view.thread_rows().is_some_and(|rows| {
            rows.iter().any(|row| {
                row.summary.info.id == permission && !row.summary.pending_permissions.is_empty()
            }) && rows.iter().any(|row| {
                row.summary.info.id == question && !row.summary.pending_questions.is_empty()
            })
        })
    };
    fixture.wait("both waiting decisions", decisions)?;
    let stale = fixture.read(|view| {
        view.thread_rows()
            .unwrap_or_default()
            .iter()
            .filter(|row| row.summary.info.id == permission || row.summary.info.id == question)
            .map(|row| {
                let mut summary = (*row.summary).clone();
                summary.pending_permissions.clear();
                summary.pending_questions.clear();
                EngineEvent::ThreadSummaryChanged { summary }
            })
            .collect()
    });
    fixture.update(|view, window, cx| view.apply_batch(stale, window, cx))?;
    if fixture.read(decisions) {
        return Err("the test did not hide the summaries' decisions".into());
    }
    fixture.update(|view, window, cx| {
        view.apply_batch(vec![EngineEvent::ThreadStreamLagged], window, cx);
    })?;
    fixture.wait("a fresh list and both replayed open threads", |view| {
        view.sidebar_idle()
            && decisions(view)
            && [&permission, &question].into_iter().all(|id| {
                view.snapshot_thread_tab(id)
                    .is_some_and(|tab| !tab.history.recovering())
            })
    })
}

pub(super) fn history_markers(mode: ThemeMode) -> Result<()> {
    let mut call = ToolCall::new(
        ToolCallId::new("shortened"),
        "Read long result",
        ToolKind::Read,
    );
    call.status = ToolStatus::Failed;
    call.content.push(ToolCallContent::Truncated {
        omitted_bytes: None,
        original_bytes: 96_000,
    });
    let config = EngineConfig::default().script_delay_factor(0.).script(
        "history-notices",
        Script::new()
            .emit(Duration::ZERO, ThreadEvent::LogEntryUnreadable)
            .emit(
                Duration::ZERO,
                ThreadEvent::ThreadModelReported {
                    model: "first-model".into(),
                },
            )
            .emit(Duration::ZERO, ThreadEvent::ToolCall(call)),
    );
    let mut fixture = Fixture::with_config(config, size(px(960.), px(660.)), mode)?;
    let id = fixture.start("history-notices", None)?;
    fixture.prompt("Review previous work")?;
    fixture.wait("reported model and completed turn", |view| {
        scenes::ended(view)
            && view
                .active_tab()
                .is_some_and(|tab| tab.copy.borrow().model() == Some("first-model"))
    })?;
    let mut summary = fixture
        .read(|view| {
            view.thread_rows()?
                .iter()
                .find(|row| {
                    row.summary.info.id == id && row.labels().description.contains("first-model")
                })
                .map(|row| (*row.summary).clone())
        })
        .ok_or("the sidebar tooltip did not include the saved model")?;
    summary.model = Some("new-model".into());
    let (tool, seq) = fixture
        .read(|view| {
            let tab = view.active_tab()?;
            let copy = tab.copy.borrow();
            Some((
                copy.items()
                    .iter()
                    .position(|item| matches!(item, Item::Tool(_)))?,
                copy.last_seq()?.next(),
            ))
        })
        .ok_or("no tool result")?;
    fixture.update(|view, window, cx| {
        view.toggle_item(&id, tool, cx);
        view.apply_batch(
            vec![
                EngineEvent::Thread {
                    thread: id.clone(),
                    entry: avcode_events::ThreadLogEntry {
                        seq,
                        time_ms: 0,
                        event: ThreadEvent::ThreadModelReported {
                            model: "new-model".into(),
                        },
                    },
                },
                EngineEvent::ThreadSummaryChanged { summary },
            ],
            window,
            cx,
        );
    })?;
    scenes::scroll_to(&mut fixture, 0)?;
    if !fixture.window(|window, _| {
        window.try_find("history-notice").is_some() && window.try_find("thread-model").is_some()
    })? {
        return Err("the unreadable history row or model label did not render".into());
    }
    if !fixture.read(|view| {
        view.active_tab()
            .is_some_and(|tab| tab.copy.borrow().model() == Some("new-model"))
    }) {
        return Err("the model report did not update the label".into());
    }
    super::capture(&mut fixture, "history-markers", mode)?;
    exported_markers(&mut fixture)
}

/// Copy thread keeps the unreadable-history and shortened-content notes.
fn exported_markers(fixture: &mut Fixture) -> Result<()> {
    let (written, _) = crate::view::thread_copy::worker::written();
    let loaded = fixture.read(|view| view.active_tab().is_some_and(|tab| !tab.history.partial()));
    fixture.window(|window, cx| window.press("cmd-shift-c", cx))?;
    // A thread loaded whole is read from its log too: its loaded
    // conversation is never copied on the window thread for the worker.
    if !loaded || !fixture.read(|view| view.snapshot_copy_reading()) {
        return Err("Copy thread of a loaded thread did not read its log".into());
    }
    fixture.wait("the export to be written", |view| {
        view.snapshot_composer_notice().as_deref() == Some(crate::view::thread_copy::COPIED)
    })?;
    if !fixture.window(|_, cx| {
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .is_some_and(|copy| {
                copy.contains("shortened by") && copy.contains("history couldn’t be read")
            })
    })? {
        return Err("the history export omitted the unreadable or shortened-content note".into());
    }
    match crate::view::thread_copy::worker::written() {
        (worker, 0) if worker > written => Ok(()),
        counts => Err(format!("Copy thread wrote off its worker: {counts:?}").into()),
    }
}

pub(super) fn children(mode: ThemeMode) -> Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(1);
    let path = std::env::temp_dir().join(format!(
        "avcode-snapshot-children-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let result = child_disclosure(&path, mode);
    let _ = std::fs::remove_file(&path);
    result
}

fn child_disclosure(path: &std::path::Path, mode: ThemeMode) -> Result<()> {
    let mut fixture = Fixture::workspace_with_preferences(
        EngineConfig::default().script_delay_factor(0.),
        size(px(960.), px(660.)),
        mode,
        false,
        PreferenceFile::open(path.to_owned()),
    )?;
    let parent = fixture.start("markdown-tour", None)?;
    let child = fixture.start("permission", Some(parent.clone()))?;
    fixture.prompt("Wait for permission")?;
    fixture.wait("child needs permission", |view| {
        view.snapshot_attention_count() == 1
    })?;
    // From the child, the parent's row goes up to it; on the parent it folds.
    fixture.click(format!("sidebar-{parent}"))?;
    fixture.frame()?;
    fixture.click(format!("sidebar-{parent}"))?;
    fixture.frame()?;
    // The preferences are written off the window's thread: wait for them.
    fixture.read(crate::view::WorkspaceView::snapshot_flush_preferences)?;
    let prefs = PreferenceFile::open(path.to_owned());
    if !prefs.value.collapsed_parents.contains(&parent)
        || !fixture.read(|view| {
            view.thread_rows().is_some_and(|rows| {
                rows.iter().any(|row| {
                    row.summary.info.id == parent
                        && row.children_expanded == Some(false)
                        && row.child_needs_attention
                })
            })
        })
        || fixture.window(|window, _| window.try_find(format!("sidebar-{child}")).is_some())?
    {
        return Err("collapsing a parent did not persist or retain child attention".into());
    }
    super::capture(&mut fixture, "collapsed-children", mode)?;
    fixture.click(format!("sidebar-{parent}"))?;
    fixture.frame()?;
    if !fixture.window(|window, _| window.try_find(format!("sidebar-{child}")).is_some())? {
        return Err("expanding a parent did not restore its child".into());
    }
    Ok(())
}
