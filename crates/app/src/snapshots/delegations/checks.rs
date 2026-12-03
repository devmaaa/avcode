use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size};

use crate::snapshots::{Fixture, Result};
use crate::thread::delegation::CardState;

use super::setup;

pub(crate) fn run() -> Result<()> {
    navigation()?;
    deny()?;
    cancel()?;
    stop_and_deliver()?;
    rejection()?;
    recovered_delivery()?;
    super::agents::check()?;
    log::info!("Delegation checks passed (7 cases).");
    Ok(())
}

fn fixture() -> Result<Fixture> {
    setup::fixture(
        "delegation-checks",
        size(px(1080.), px(760.)),
        ThemeMode::Dark,
    )
}

fn launch(fixture: &mut Fixture) -> Result<()> {
    setup::prompt(fixture)?;
    setup::wait_for_permission(fixture)?;
    setup::wait_for_state(fixture, "storage", CardState::Asked)?;
    fixture.permission_ready()?;
    fixture.click("permission-allow")?;
    setup::waiting(fixture, "storage")
}

fn navigation() -> Result<()> {
    let mut fixture = fixture()?;
    history(&mut fixture)?;
    launch(&mut fixture)?;
    fixture.permission_ready()?;
    if fixture.read(|view| view.snapshot_attention_count()) != 1 {
        return Err("The child's pending permission is missing from Needs you".into());
    }
    let (parent, list) = fixture
        .read(|view| {
            view.active_tab()
                .map(|tab| (tab.info.id.clone(), tab.list.clone()))
        })
        .ok_or("No parent thread")?;
    let item = setup::item(&mut fixture, "storage")?;
    fixture.update(|view, _, cx| view.reveal_conversation_item(&parent, item, false, cx))?;
    fixture.frame()?;
    let anchor = list.logical_scroll_top();
    if anchor.item_ix == 0 {
        return Err("The parent did not scroll before opening its child".into());
    }
    open_with_keyboard(&mut fixture, item)?;
    fixture.wait("the child permission to replay", |view| {
        view.active_tab().is_some_and(|tab| {
            tab.ready()
                && tab.info.parent.as_ref() == Some(&parent)
                && tab.copy.borrow().pending_count() == 1
        })
    })?;
    fixture.frame()?;
    if !fixture.window(|window, _| {
        window
            .try_find("permission-decision")
            .is_some_and(|target| target.focused() == Some(true))
            && window.try_find("composer-dock").is_some()
    })? {
        return Err("Opening the child did not focus the pinned permission in its dock".into());
    }
    fixture.click("title-parent")?;
    fixture.frame()?;
    if anchor != list.logical_scroll_top() {
        return Err("Back to parent changed the reading position".into());
    }
    Ok(())
}

fn history(fixture: &mut Fixture) -> Result<()> {
    for count in 1..=6 {
        fixture.prompt("What did the earlier replay review cover?")?;
        fixture.wait("the earlier replay review", |view| {
            view.active_tab().is_some_and(|tab| {
                tab.copy.borrow().timeline.prompts().len() == count && !tab.can_stop()
            })
        })?;
    }
    Ok(())
}

fn open_with_keyboard(fixture: &mut Fixture, item: usize) -> Result<()> {
    for _ in 0..40 {
        let focused = fixture.window(|window, _| {
            window
                .try_find(("open-delegation", item))
                .is_some_and(|button| button.focused() == Some(true))
        })?;
        if focused {
            return fixture.window(|window, cx| window.press("enter", cx));
        }
        fixture.window(|window, cx| window.press("tab", cx))?;
        fixture.frame()?;
    }
    Err("Tab did not reach the child permission link".into())
}

fn deny() -> Result<()> {
    let mut fixture = fixture()?;
    setup::prompt(&mut fixture)?;
    setup::wait_for_permission(&mut fixture)?;
    fixture.permission_ready()?;
    fixture.click("permission-reject")?;
    setup::wait_for_state(&mut fixture, "storage", CardState::Refused)?;
    if fixture.read(|view| view.snapshot_attention_count()) != 0 {
        return Err("Denied launch left a pending permission in Needs you".into());
    }
    Ok(())
}

fn cancel() -> Result<()> {
    let mut fixture = setup::fixture(
        "delegation-checks",
        size(px(670.), px(440.)),
        ThemeMode::Dark,
    )?;
    fixture.window(|window, _| window.activate_window())?;
    fixture.frame()?;
    launch(&mut fixture)?;
    let item = setup::item(&mut fixture, "storage")?;
    fixture.click(("cancel-delegation", item))?;
    fixture.frame()?;
    setup::wait_for_state(&mut fixture, "storage", CardState::Waiting)?;
    let editor = fixture.read(crate::view::WorkspaceView::snapshot_composer);
    fixture.window(|window, cx| {
        editor.update(cx, |editor, cx| editor.focus(window, cx));
    })?;
    fixture.frame()?;
    fixture.frame()?;
    if fixture.window(|window, _| window.try_find("confirm-cancel-delegation").is_some())? {
        return Err("the in-place cancellation survived leaving its focus".into());
    }
    fixture.click(("cancel-delegation", item))?;
    fixture.frame()?;
    fixture.click("confirm-cancel-delegation")?;
    setup::wait_for_state(&mut fixture, "storage", CardState::Cancelled)?;
    feedback(&mut fixture, "Cancellation request accepted.")
}

fn stop_and_deliver() -> Result<()> {
    let mut fixture = fixture()?;
    launch(&mut fixture)?;
    fixture.click("stop-delegation-subtree")?;
    fixture.frame()?;
    setup::wait_for_state(&mut fixture, "storage", CardState::Waiting)?;
    fixture.click("confirm-subtree-stop")?;
    // Stopped with its parent's work: cancelled, as every surface says.
    setup::wait_for_state(&mut fixture, "storage", CardState::Cancelled)?;
    feedback(&mut fixture, "Stop request accepted.")?;
    setup::wait_for_delivery(&mut fixture)?;
    fixture.click("deliver-delegation-results")?;
    setup::wait_for_wake(&mut fixture)?;
    feedback(&mut fixture, "Delivery request accepted.")
}

fn rejection() -> Result<()> {
    use crate::conversation::delegation::command::Operation;

    let mut fixture = fixture()?;
    fixture.update(|view, _, cx| {
        if let Some(tab) = view.active_tab() {
            let id = tab.info.id.clone();
            view.send_delegation_command(&id, Operation::Deliver, cx);
        }
    })?;
    feedback(
        &mut fixture,
        "Couldn’t deliver the results. Wait for a cohort to finish and the parent to be idle.",
    )?;
    let pending = fixture.read(|view| {
        view.active_tab().is_some_and(|tab| {
            tab.conversation
                .delegation_commands
                .pending(&Operation::Deliver)
        })
    });
    if pending {
        return Err("The rejected delivery left a pending control".into());
    }
    Ok(())
}

fn recovered_delivery() -> Result<()> {
    let mut fixture = super::restart::fixture(size(px(1080.), px(760.)), ThemeMode::Dark)?;
    fixture.click("deliver-delegation-results")?;
    setup::wait_for_wake(&mut fixture)?;
    feedback(&mut fixture, "Delivery request accepted.")
}

fn feedback(fixture: &mut Fixture, text: &str) -> Result<()> {
    fixture.wait(text, |view| {
        view.active_tab().is_some_and(|tab| {
            tab.conversation
                .delegation_commands
                .notice
                .as_ref()
                .is_some_and(|notice| notice.text == text)
        })
    })
}
