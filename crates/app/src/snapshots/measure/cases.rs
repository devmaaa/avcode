//! Fixed prepared workloads driven through the same event and input paths as the app.

mod children;
mod history;
mod history_check;
mod messages;
mod shell;
mod tools;
mod wells;

use avcode_events::{StopReason, ThreadEvent};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    ElementId, Keystroke, ListState, PlatformInput, ScrollDelta, ScrollEvent, point, px, size,
};

use super::report::Samples;
use crate::snapshots::{Fixture, Result, thread_setup::timeline};

pub(super) const CLOCK: u64 = 1_800_000_000_000;

#[derive(Clone, Copy)]
pub(super) enum Case {
    Tail,
    Reading,
    Oversized,
    Tools,
    Native,
    Delegated,
    Diff,
    Charts,
    History,
    Sidebar,
    Drafts,
    Typing,
    Wells,
}

impl Case {
    pub(super) const ALL: [Self; 13] = [
        Self::Tail,
        Self::Reading,
        Self::Oversized,
        Self::Tools,
        Self::Native,
        Self::Delegated,
        Self::Diff,
        Self::Charts,
        Self::History,
        Self::Sidebar,
        Self::Drafts,
        Self::Typing,
        Self::Wells,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Tail => "stream-tail",
            Self::Reading => "stream-reading",
            Self::Oversized => "oversized",
            Self::Tools => "tool-calls",
            Self::Native => "native-subagents",
            Self::Delegated => "delegated-cohort",
            Self::Diff => "diff",
            Self::Charts => "charts",
            Self::History => "paged-history",
            Self::Sidebar => "thread-list",
            Self::Drafts => "draft-switching",
            Self::Typing => "composer-stream",
            Self::Wells => "recessed-wells",
        }
    }
}

pub(super) fn play(case: Case, mode: ThemeMode, samples: &mut Samples) -> Result<()> {
    if matches!(case, Case::History) {
        return history::play(mode, samples);
    }
    if matches!(case, Case::Wells) {
        return wells::play(mode, samples);
    }
    let mut fixture = Fixture::new("markdown-tour", 0., size(px(1080.), px(760.)), mode)?;
    fixture.wait("thread list", |view| view.sidebar_idle())?;
    fixture.update(|view, _, cx| view.set_snapshot_clock(|| CLOCK, cx))?;
    fixture.frame()?;
    match case {
        Case::Tail | Case::Reading | Case::Typing => messages::stream(&mut fixture, case, samples),
        Case::Oversized => messages::oversized(&mut fixture, samples),
        Case::Tools => tools::calls(&mut fixture, samples),
        Case::Native => children::native(&mut fixture, samples),
        Case::Delegated => children::delegated(&mut fixture, samples),
        Case::Diff => tools::diff(&mut fixture, samples),
        Case::Charts => messages::charts(&mut fixture, samples),
        Case::Sidebar => shell::sidebar(&mut fixture, samples),
        Case::Drafts => shell::drafts(&mut fixture, samples),
        Case::History | Case::Wells => Ok(()),
    }
}

pub(super) fn check_work() -> Result<()> {
    messages::check_reading_work()
}

pub(super) fn check_history() -> Result<()> {
    history_check::check()
}

fn list(fixture: &mut Fixture) -> Result<ListState> {
    fixture
        .read(|view| view.active_tab().map(|tab| tab.list.clone()))
        .ok_or("no list".into())
}

fn prompt(text: &str) -> ThreadEvent {
    ThreadEvent::UserMessage { text: text.into() }
}

fn chunk(text: impl Into<String>) -> ThreadEvent {
    ThreadEvent::MessageChunk { text: text.into() }
}

fn end() -> ThreadEvent {
    ThreadEvent::TurnEnd {
        failure: None,
        stop_origin: None,
        reason: StopReason::Completed,
        detail: None,
    }
}

fn feed(fixture: &mut Fixture, events: impl IntoIterator<Item = ThreadEvent>) -> Result<()> {
    timeline::apply(fixture, events.into_iter().collect())
}

fn wheel(fixture: &mut Fixture, id: impl Into<ElementId>, delta: f32) -> Result<()> {
    fixture.window(|window, cx| {
        let target = window
            .find_all(id)
            .into_iter()
            .find(|target| target.visible())
            .ok_or("scroll target is outside the viewport")?;
        let position = target.bounds().center();
        window.dispatch_event(
            PlatformInput::Scroll(ScrollEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.), px(delta))),
                ..Default::default()
            }),
            cx,
        );
        Ok(())
    })?
}

fn key(fixture: &mut Fixture, name: &str, typed: bool) -> Result<()> {
    fixture.window(|window, cx| {
        let mut keystroke = Keystroke::parse_with_os(name, cx.platform_info().os)?;
        if typed {
            keystroke.key_char = Some(if name == "space" { " " } else { name }.into());
        }
        window.dispatch_keystroke(keystroke, cx);
        Ok(())
    })?
}
