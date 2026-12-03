//! The harness shelf's content off-screen, on the scripted driver's demo
//! catalogue: choosing a model and seeing the harness confirm it, a model
//! with fewer levels, the filter and Esc, pins across a restart, a refusal,
//! and a harness that has reported nothing.

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use avcode_engine::EngineConfig;
use avcode_events::{CatalogueKey, EngineEvent, HarnessCatalogue, ModelChoice};
use gpui_kit::component::ThemeMode;
use gpui_kit::{px, size};

use super::{expect, open_shelf, press};
use crate::composer::dock::shelf::Shelf;
use crate::data::PreferenceFile;
use crate::snapshots::{Fixture, Result, scenes};

const DEEP: &str = "model-demos-prepared-deep";
const QUICK: &str = "model-demos-prepared-quick";
const BALANCED: &str = "model-demos-prepared-balanced";

pub(super) fn check() -> Result<()> {
    choosing()?;
    rapid_picks()?;
    fewer_levels()?;
    filter()?;
    pins_across_restart()?;
    refusal()?;
    empty_catalogue()?;
    log::info!("Harness shelf content passed");
    Ok(())
}

/// A demo thread after one turn, with its harness shelf open.
fn thread_with_shelf(fixture: &mut Fixture) -> Result<()> {
    fixture.prompt("Summarize the notes.")?;
    fixture.wait("the turn to end", scenes::ended)?;
    fixture.wait("the demo catalogue", |view| {
        view.snapshot_has_catalogue(&CatalogueKey::Scripted)
    })?;
    fixture.click("thread-model")?;
    fixture.frame()?;
    Ok(())
}

fn new_fixture() -> Result<Fixture> {
    Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )
}

fn choice(model: Option<&str>, level: Option<&str>) -> ModelChoice {
    ModelChoice {
        model: model.map(str::to_owned),
        reasoning_level: level.map(str::to_owned),
    }
}

/// The harness default is checked; choosing Deep records it with Deep's
/// own level, says it takes effect with the next turn, and after that turn
/// the control reads what the harness reported.
fn choosing() -> Result<()> {
    let mut fixture = new_fixture()?;
    thread_with_shelf(&mut fixture)?;
    expect(
        &mut fixture,
        &[DEEP, BALANCED, QUICK, "level-max"],
        &[],
        "the demo models",
    )?;
    let checked = fixture.read(|view| view.snapshot_shelf_row_ids());
    if checked.first().map(|id| id.as_ref()) != Some(DEEP) {
        return Err(format!("the models are not in the catalogue's order: {checked:?}").into());
    }
    fixture.click(DEEP)?;
    let wanted = choice(Some("prepared-deep"), Some("high"));
    fixture.wait("the recorded choice", |view| {
        !view.snapshot_model_pick_pending() && view.snapshot_choice().as_ref() == Some(&wanted)
    })?;
    let note = fixture.read(|view| view.snapshot_model_note());
    if note != Some(("Deep · High takes effect with the next turn.".into(), false)) {
        return Err(format!("the waiting choice was not said in words: {note:?}").into());
    }
    expect(
        &mut fixture,
        &["harness-shelf-waiting", "harness-shelf"],
        &["harness-shelf-notice"],
        "the shelf's footer saying when the choice applies",
    )?;
    press(&mut fixture, &["escape"])?;
    fixture.prompt("Again, on the deep model.")?;
    fixture.wait("the second turn to end", scenes::ended)?;
    fixture.wait("the reported model", |view| {
        view.snapshot_model_control() == (Some("Deep".into()), Some("High".into()))
    })?;
    if fixture.read(|view| view.snapshot_model_note()).is_some() {
        return Err("a confirmed choice still read as waiting".into());
    }
    log::info!("Choosing a model passed");
    Ok(())
}

fn rapid_picks() -> Result<()> {
    use crate::composer::dock::harness_tab::HarnessTab;
    let mut fixture = new_fixture()?;
    thread_with_shelf(&mut fixture)?;
    fixture.click(DEEP)?;
    fixture.wait("the saved Deep choice", |view| {
        view.snapshot_choice() == Some(choice(Some("prepared-deep"), Some("high")))
    })?;
    fixture.update(|view, _, cx| {
        view.snapshot_pick_model(HarnessTab::Demos, "prepared-balanced", cx);
        view.snapshot_pick_model(HarnessTab::Demos, "prepared-deep", cx);
    })?;
    fixture.wait("both rapid picks to settle", |view| {
        !view.snapshot_model_pick_pending()
    })?;
    press(&mut fixture, &["escape"])?;
    reports_choice(&mut fixture, "Return to Deep.", ("Deep", "High"))?;
    fixture.click("thread-model")?;
    fixture.update(|view, _, cx| {
        view.snapshot_pick_model(HarnessTab::Demos, "prepared-balanced", cx);
        view.pick_level("max", cx);
    })?;
    fixture.wait("Balanced with the latest level", |view| {
        !view.snapshot_model_pick_pending()
            && view.snapshot_choice() == Some(choice(Some("prepared-balanced"), Some("max")))
    })?;
    press(&mut fixture, &["escape"])?;
    reports_choice(
        &mut fixture,
        "Use the latest model choice.",
        ("Balanced", "Max"),
    )?;
    log::info!("Rapid model and reasoning-level picks passed");
    Ok(())
}

fn reports_choice(fixture: &mut Fixture, prompt: &str, expected: (&str, &str)) -> Result<()> {
    fixture.prompt(prompt)?;
    fixture.wait(prompt, |view| {
        scenes::ended(view)
            && view.active_tab().is_some_and(|tab| {
                let copy = tab.copy.borrow();
                copy.timeline
                    .prompts()
                    .last()
                    .and_then(|&index| copy.items().get(index))
                    .is_some_and(
                        |item| matches!(item, crate::thread::Item::User { text } if text == prompt),
                    )
            })
    })?;
    let (model, level) = fixture.read(|view| view.snapshot_model_control());
    if (model.as_deref(), level.as_deref()) != (Some(expected.0), Some(expected.1)) {
        return Err(format!(
            "the turn reported {model:?} · {level:?}, expected {} · {}",
            expected.0, expected.1
        )
        .into());
    }
    Ok(())
}

/// Max on the default model, then Quick: Quick takes only Low and Medium,
/// so the meter shows those two and the choice falls back to Quick's Low.
fn fewer_levels() -> Result<()> {
    let mut fixture = new_fixture()?;
    thread_with_shelf(&mut fixture)?;
    fixture.click("level-max")?;
    fixture.wait("the level alone", |view| {
        view.snapshot_choice() == Some(choice(None, Some("max")))
    })?;
    fixture.click(QUICK)?;
    fixture.wait("Quick at its own level", |view| {
        view.snapshot_choice() == Some(choice(Some("prepared-quick"), Some("low")))
    })?;
    fixture.frame()?;
    let levels = fixture.read(|view| view.snapshot_levels());
    if levels != ["low", "medium"] {
        return Err(format!("Quick's meter showed {levels:?}").into());
    }
    expect(
        &mut fixture,
        &["level-low", "level-medium"],
        &["level-high", "level-max"],
        "Quick's two levels",
    )?;
    // ⌥↓ steps to the next level Quick takes.
    fixture.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))?;
    press(&mut fixture, &["alt-down"])?;
    fixture.wait("the next level", |view| {
        view.snapshot_choice() == Some(choice(Some("prepared-quick"), Some("medium")))
    })?;
    log::info!("A model with fewer levels passed");
    Ok(())
}

/// Typing on the shelf filters it; no match says so; Esc clears the filter
/// first and closes the shelf second.
fn filter() -> Result<()> {
    let mut fixture = new_fixture()?;
    thread_with_shelf(&mut fixture)?;
    fixture.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))?;
    press(&mut fixture, &["q", "u"])?;
    let ids = fixture.read(|view| view.snapshot_shelf_row_ids());
    if ids.iter().map(|id| id.as_ref()).collect::<Vec<_>>() != [QUICK] {
        return Err(format!("“qu” left {ids:?}").into());
    }
    press(&mut fixture, &["enter"])?;
    fixture.wait("the filtered pick", |view| {
        view.snapshot_choice()
            .is_some_and(|choice| choice.model.as_deref() == Some("prepared-quick"))
    })?;
    press(&mut fixture, &["z"])?;
    expect(
        &mut fixture,
        &["harness-models-empty", "harness-filter"],
        &[QUICK],
        "a filter with no match",
    )?;
    press(&mut fixture, &["escape"])?;
    expect(
        &mut fixture,
        &[DEEP, QUICK],
        &["harness-models-empty"],
        "Esc clearing the filter",
    )?;
    if open_shelf(&mut fixture) != Some(Shelf::Harness) {
        return Err("the first Esc closed the shelf instead of clearing the filter".into());
    }
    press(&mut fixture, &["escape"])?;
    if open_shelf(&mut fixture).is_some() {
        return Err("the second Esc did not close the shelf".into());
    }
    log::info!("The filter passed");
    Ok(())
}

/// A pin is the person's own preference: it survives the window closing,
/// and Pinned lists it; ⌘D unpins the highlighted model.
fn pins_across_restart() -> Result<()> {
    let unique = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let root = std::env::temp_dir().join(format!("avcode-pins-{unique}"));
    fs::create_dir(&root)?;
    let path = root.join("preferences");
    let open = || {
        let mut fixture = Fixture::workspace_with_preferences(
            EngineConfig::default().script_delay_factor(0.0),
            size(px(1080.), px(760.)),
            ThemeMode::Dark,
            false,
            PreferenceFile::open(path.clone()),
        )?;
        fixture.start("markdown-tour", None)?;
        thread_with_shelf(&mut fixture)?;
        Result::Ok(fixture)
    };
    let result = (|| -> Result<()> {
        let mut first = open()?;
        first.click("harness-tab-Pinned")?;
        first.frame()?;
        expect(
            &mut first,
            &["harness-models-empty"],
            &[QUICK],
            "Pinned before a pin",
        )?;
        first.click("harness-tab-Demos")?;
        first.frame()?;
        // The star shows on the highlighted row.
        first.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))?;
        press(&mut first, &["down", "down", "down"])?;
        first.click(format!("{QUICK}-pin"))?;
        first.frame()?;
        if !first
            .read(|view| view.snapshot_pins())
            .contains(&("demos".to_owned(), "prepared-quick".to_owned()))
        {
            return Err("the star did not pin Quick".into());
        }
        // As at quit: the preferences writer finishes before the app goes.
        first.read(crate::view::WorkspaceView::snapshot_flush_preferences)?;
        drop(first);
        let mut reopened = open()?;
        reopened.click("harness-tab-Pinned")?;
        reopened.frame()?;
        expect(&mut reopened, &[QUICK], &[DEEP], "Pinned after reopening")?;
        reopened.update(|view, window, cx| view.snapshot_focus_shelf(window, cx))?;
        press(&mut reopened, &["down", "cmd-d"])?;
        expect(
            &mut reopened,
            &["harness-models-empty"],
            &[QUICK],
            "⌘D unpinning",
        )?;
        reopened.read(crate::view::WorkspaceView::snapshot_flush_preferences)?;
        Ok(())
    })();
    let cleanup = fs::remove_dir_all(&root);
    result?;
    cleanup?;
    log::info!("Pins across a restart passed");
    Ok(())
}

/// A value the harness does not list is refused: the dock says so in words
/// with its mark, and the thread takes the next message.
fn refusal() -> Result<()> {
    let mut fixture = new_fixture()?;
    thread_with_shelf(&mut fixture)?;
    press(&mut fixture, &["escape"])?;
    if !fixture.update(|view, _, _| view.snapshot_set_choice(choice(Some("not-listed"), None)))? {
        return Err("the choice did not reach the engine".into());
    }
    fixture.prompt("Try the unlisted model.")?;
    fixture.wait("the refusal", |view| {
        view.snapshot_model_note()
            .is_some_and(|(_, refusal)| refusal)
    })?;
    fixture.wait("the turn to end", scenes::ended)?;
    let note = fixture.read(|view| view.snapshot_model_note());
    let expected = "Demo doesn’t know not-listed. It goes on with its own; choose another.";
    if note.as_ref().map(|(text, _)| text.as_str()) != Some(expected) {
        return Err(format!("the refusal read {note:?}").into());
    }
    expect(
        &mut fixture,
        &["model-note", "composer-editor"],
        &[],
        "the refusal under the composer",
    )?;
    fixture.prompt("And another message.")?;
    fixture.wait("the thread to answer again", scenes::ended)?;
    log::info!("A refusal passed");
    Ok(())
}

/// A harness that has reported nothing keeps the harness default: one row,
/// the meter unlit, nothing invented.
fn empty_catalogue() -> Result<()> {
    let mut fixture = new_fixture()?;
    thread_with_shelf(&mut fixture)?;
    fixture.update(|view, window, cx| {
        view.snapshot_engine_event(
            EngineEvent::HarnessCatalogueChanged {
                catalogue: HarnessCatalogue::empty(CatalogueKey::Scripted),
            },
            window,
            cx,
        );
    })?;
    fixture.frame()?;
    expect(
        &mut fixture,
        &["thread-model-row", "reasoning-meter"],
        &[DEEP, "level-low"],
        "an empty catalogue",
    )?;
    log::info!("An empty catalogue passed");
    Ok(())
}
