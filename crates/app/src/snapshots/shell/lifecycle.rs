//! Verify layout persistence and attention through the real scripted engine.

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use avcode_engine::EngineConfig;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{point, px, size};

use super::{Fixture, Result, press, start_with_prompt, wait_active};
use crate::data::PreferenceFile;
use crate::theme;

pub(super) fn verify() -> Result<()> {
    attention()?;
    resize_and_reopen()?;
    deletion_focus()
}

fn deletion_focus() -> Result<()> {
    let mut fixture = super::regressions::workspace()?;
    let next = start_with_prompt(&mut fixture, "Oldest thread")?;
    let selected = start_with_prompt(&mut fixture, "Thread to delete")?;
    start_with_prompt(&mut fixture, "Newest thread")?;
    fixture.open(&selected)?;
    press(&mut fixture, &["f6", "cmd-backspace"])?;
    fixture.click("confirm-delete")?;
    fixture.wait("selected thread to be deleted", |view| {
        !view.saved_thread(&selected)
    })?;
    if !fixture.window(|window, _| {
        window
            .try_find("thread-sidebar")
            .is_some_and(|list| list.focused() == Some(true))
    })? {
        return Err("deleting the selected thread lost keyboard focus".into());
    }
    press(&mut fixture, &["enter"])?;
    wait_active(&mut fixture, &next)
}

fn attention() -> Result<()> {
    let mut fixture = Fixture::with_config(
        EngineConfig::default().script_delay_factor(0.0),
        size(theme::MIN_WIDTH, theme::MIN_HEIGHT),
        ThemeMode::Dark,
    )?;
    let mut requests = Vec::new();
    for (total, prompt) in ["Prepare the first report", "Prepare the second report"]
        .into_iter()
        .enumerate()
    {
        let id = fixture.start("permission", None)?;
        fixture.prompt(prompt)?;
        fixture.wait("pending permission projected to the shell", |view| {
            view.snapshot_attention_count() == total + 1
        })?;
        let button = fixture
            .read(|view| {
                view.thread_rows()
                    .and_then(|rows| rows.iter().find(|row| row.summary.info.id == id))
                    .and_then(|row| row.summary.pending_permissions.first())
                    .and_then(|request| {
                        request
                            .options
                            .iter()
                            .find(|choice| {
                                choice.kind == avcode_events::PermissionOptionKind::AllowOnce
                            })
                            .map(|choice| format!("answer-{id}-{}-{}", request.id.0, choice.id.0))
                    })
            })
            .ok_or("pending permission did not carry choices")?;
        requests.push(button);
    }
    fixture.click("needs-you")?;
    fixture.wait("permission details", |view| {
        view.snapshot_attention_reviews_ready()
    })?;
    fixture.permission_ready()?;
    if let Some(button) = requests.first() {
        fixture.click(button.clone())?;
    }
    fixture.wait("answered request to disappear from attention", |view| {
        view.snapshot_attention_count() == 1
    })
}

fn resize_and_reopen() -> Result<()> {
    let unique = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("avcode-shell-{unique}"));
    fs::create_dir(&root)?;
    let config = || {
        EngineConfig::default()
            .script_delay_factor(0.0)
            .database_path(root.join("threads.sqlite3"))
    };
    let dims = size(theme::MIN_WIDTH, theme::MIN_HEIGHT);
    let preferences = root.join("preferences");
    let result = (|| {
        let mut first = Fixture::workspace_with_preferences(
            config(),
            dims,
            ThemeMode::Light,
            false,
            PreferenceFile::open(preferences.clone()),
        )?;
        let id = start_with_prompt(&mut first, "Verify preferences restart")?;
        resize(&mut first)?;
        press(&mut first, &["cmd-b"])?;
        // As at quit: the preferences writer finishes before the app goes.
        first.read(crate::view::WorkspaceView::snapshot_flush_preferences)?;
        drop(first);

        let mut reopened = Fixture::workspace_with_preferences(
            config(),
            dims,
            ThemeMode::Light,
            false,
            PreferenceFile::open(preferences.clone()),
        )?;
        wait_active(&mut reopened, &id)?;
        if reopened.window(|window, _| window.try_find("sidebar").is_some())? {
            return Err("sidebar visibility did not survive reopen".into());
        }
        press(&mut reopened, &["cmd-b"])?;
        if reopened
            .read(|view| view.snapshot_sidebar_width())
            .is_none_or(|width| width < 265)
        {
            return Err("dragged sidebar width did not survive reopen".into());
        }
        drop(reopened);
        stale_preferences(&preferences, config(), dims)
    })();
    let cleanup = fs::remove_dir_all(root);
    result.and_then(|()| Ok(cleanup?))
}

fn stale_preferences(
    path: &std::path::Path,
    config: EngineConfig,
    dimensions: gpui_kit::Size<gpui_kit::Pixels>,
) -> Result<()> {
    let mut preferences = PreferenceFile::open(path.to_owned());
    let size = crate::preferences::MAX_WIDTH;
    preferences
        .value
        .apply(crate::preferences::Change::SidebarWidth(size));
    preferences
        .value
        .apply(crate::preferences::Change::Selected(Some(
            avcode_events::ThreadId::new("deleted"),
        )));
    preferences.save_and_wait()?;
    let mut fixture = Fixture::workspace_with_preferences(
        config,
        dimensions,
        ThemeMode::Light,
        false,
        preferences,
    )?;
    fixture.wait(
        "the reopened thread list",
        crate::view::WorkspaceView::sidebar_idle,
    )?;
    fixture.read(crate::view::WorkspaceView::snapshot_flush_preferences)?;
    if fixture.read(|view| view.active_tab().is_some())
        || PreferenceFile::open(path.to_owned())
            .value
            .last_thread
            .is_some()
    {
        return Err("a deleted remembered thread was retained as the active thread".into());
    }
    let (width, pixel) = fixture.window(|window, _| {
        let width = window
            .try_find("sidebar")
            .map(|node| node.bounds().size.width);
        (width, theme::scale::border::hairline(window.scale_factor()))
    })?;
    let width = width.ok_or("the restored sidebar is missing")?;
    let limit = dimensions.width * theme::SIDEBAR_MAX_SHARE;
    if (width - limit).abs() > pixel {
        return Err(
            format!("the restored sidebar measured {width:?}, with a cap of {limit:?}").into(),
        );
    }
    Ok(())
}

fn resize(fixture: &mut Fixture) -> Result<()> {
    fixture.frame()?;
    fixture.window(|window, cx| {
        let handle = window
            .try_find("sidebar-resize")
            .ok_or("the sidebar resize handle is missing")?
            .bounds();
        let origin = point(
            handle.origin.x + handle.size.width / 2.,
            handle.origin.y + px(75.),
        );
        window.drag(origin, point(px(272.), origin.y), cx);
        Ok::<_, Box<dyn std::error::Error>>(())
    })??;
    fixture.wait("sidebar drag to save its width", |view| {
        view.snapshot_sidebar_width()
            .is_some_and(|width| width >= 265)
    })
}
