//! Scenes that reproduce the approved design's demo content and states, so
//! the app's pictures can be laid over the design's: the same folders,
//! thread titles, times, messages, requests and draft, one scene per state.

use avcode_engine::EngineConfig;
use avcode_events::DriverSpec;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Pixels, Size};

use super::{Fixture, Result, thread_setup::timeline};

mod catalogues;
mod content;
mod sidebar_cases;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scene {
    /// The open thread with the composer closed.
    Closed,
    /// The harness shelf open behind the composer.
    Shelf,
    /// The harness shelf on its Pinned tab.
    ShelfPinned,
    /// The harness shelf narrowed by its filter.
    ShelfFilter,
    /// The pointer over a model row, then over a reasoning level.
    ShelfHover,
    ShelfHoverLevel,
    /// The permission mode shelf open.
    Mode,
    /// Two requests waiting in the Decision Deck, the second peeking behind
    /// the first, a draft in the composer under them.
    Deck,
    /// The same deck tucked into its bar over the composer.
    DeckTucked,
    /// The New Thread screen with the working folder shelf open.
    NewThread,
    /// The Settings window over the open thread.
    Settings,
    /// The directory navigator over the open thread.
    Navigator,
    /// The sidebar hidden.
    Collapsed,
    /// A folder whose only thread is open, the cursor on its header, a
    /// folded folder under it.
    SidebarLone,
    /// The open thread as the last row of a folder before the next one.
    SidebarLast,
    /// One flat list.
    SidebarFlat,
}

pub(super) const SCENES: &[(&str, Scene)] = &[
    ("prototype-closed", Scene::Closed),
    ("prototype-shelf", Scene::Shelf),
    ("prototype-shelf-pinned", Scene::ShelfPinned),
    ("prototype-shelf-filter", Scene::ShelfFilter),
    ("prototype-shelf-hover", Scene::ShelfHover),
    ("prototype-shelf-hover-level", Scene::ShelfHoverLevel),
    ("prototype-mode", Scene::Mode),
    ("prototype-deck", Scene::Deck),
    ("prototype-deck-tucked", Scene::DeckTucked),
    ("prototype-new-thread", Scene::NewThread),
    ("prototype-settings", Scene::Settings),
    ("prototype-navigator", Scene::Navigator),
    ("prototype-collapsed", Scene::Collapsed),
    ("prototype-sidebar-lone", Scene::SidebarLone),
    ("prototype-sidebar-last", Scene::SidebarLast),
    ("prototype-sidebar-flat", Scene::SidebarFlat),
];

impl Scene {
    pub(super) fn fixture(self, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
        // Discovery shown, so the design's harnesses read as installed.
        Fixture::workspace(
            EngineConfig::default().script_delay_factor(0.0),
            dimensions,
            mode,
            true,
        )
    }

    pub(super) fn play(self, fixture: &mut Fixture) -> Result<()> {
        fixture.wait(
            "initial thread listing",
            crate::view::WorkspaceView::sidebar_idle,
        )?;
        fixture.start("markdown-tour", None)?;
        let waiting = matches!(self, Self::Deck | Self::DeckTucked);
        timeline::apply_at(fixture, content::conversation(waiting), content::NOW)?;
        match self.sidebar_case() {
            Some(case) => sidebar_cases::apply(case, fixture)?,
            None => content::sidebar(fixture)?,
        }
        content::discovery(fixture)?;
        catalogues::apply(fixture)?;
        fixture.update(|view, window, cx| {
            view.set_snapshot_driver(DriverSpec::Claude, window, cx);
            view.set_snapshot_clock(|| content::NOW, cx);
        })?;
        if waiting {
            fixture.permission_ready()?;
        }
        self.act(fixture)?;
        fixture.frame()?;
        fixture.frame().map(|_| ())
    }

    fn sidebar_case(self) -> Option<sidebar_cases::Case> {
        match self {
            Self::SidebarLone => Some(sidebar_cases::Case::LoneOpen),
            Self::SidebarLast => Some(sidebar_cases::Case::LastOpen),
            Self::SidebarFlat => Some(sidebar_cases::Case::Flat),
            _ => None,
        }
    }

    fn act(self, fixture: &mut Fixture) -> Result<()> {
        match self {
            Self::Closed | Self::SidebarLast | Self::SidebarFlat => Ok(()),
            // The keyboard cursor on the folder's header, over the latch.
            Self::SidebarLone => press(fixture, &["f6", "up"]),
            Self::Shelf => fixture.click("thread-model"),
            Self::ShelfPinned => {
                fixture.click("thread-model")?;
                fixture.frame()?;
                fixture.click("harness-tab-Pinned")
            }
            Self::ShelfHover | Self::ShelfHoverLevel => {
                fixture.click("thread-model")?;
                fixture.frame()?;
                let target = if self == Self::ShelfHover {
                    "model-claude-claude-haiku-4-5"
                } else {
                    "level-max"
                };
                fixture.window(|window, cx| window.hover(target, cx))
            }
            Self::ShelfFilter => {
                fixture.click("thread-model")?;
                fixture.frame()?;
                fixture.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))?;
                press(fixture, &["o"])?;
                // The design draws the filter at rest, without a caret.
                fixture.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))
            }
            Self::Mode => fixture.click("thread-permission-mode"),
            Self::Deck | Self::DeckTucked => {
                press(fixture, &["escape"])?;
                fixture.window(|window, cx| window.input(content::DRAFT, cx))?;
                fixture.frame()?;
                if self == Self::Deck {
                    fixture.click("deck-tucked")?;
                    fixture.frame()?;
                }
                Ok(())
            }
            Self::NewThread => {
                content::recent_folders(fixture)?;
                press(fixture, &["cmd-n"])?;
                fixture.click("choose-folder")
            }
            Self::Settings => fixture.click("open-settings"),
            Self::Navigator => {
                fixture.click("add-working-folder")?;
                fixture.update(|view, _, cx| {
                    view.snapshot_directories(content::home(), content::HOME_FOLDERS, cx);
                })
            }
            Self::Collapsed => press(fixture, &["cmd-b"]),
        }
    }
}

fn press(fixture: &mut Fixture, keys: &[&str]) -> Result<()> {
    for key in keys {
        fixture.window(|window, cx| window.press(key, cx))?;
        fixture.frame()?;
    }
    Ok(())
}
