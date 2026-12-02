//! Prepared Deck scenes at each supported inspection size, in both themes.

use std::time::Duration;

use avcode_events::PermissionOptionKind as Choice;
use gpui_kit::component::{ActiveTheme as _, ThemeMode};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use super::review_scroll::{choice_id, read_to_allow};
use crate::composer::deck::Card;
use crate::snapshots::{Fixture, Result, delegations, permission_review, scenes, worst};
use crate::thread::questions::DecisionId;

pub(in crate::snapshots) mod limits;

const SIZES: &[(&str, f32, f32)] = &[
    ("670x440", 670., 440.),
    ("1080x440", 1080., 440.),
    ("1080x760", 1080., 760.),
    ("1280x800", 1280., 800.),
];

const PRIMARY: &[&str] = &[
    "prototype-deck",
    "prototype-deck-tucked",
    "prototype-mode",
    "prototype-shelf",
    "prototype-shelf-pinned",
    "prototype-shelf-filter",
    "prototype-shelf-hover",
    "prototype-shelf-hover-level",
    "permission-pending",
    "permission-multiple",
    "permission-deck",
    "permission-deck-tucked",
    "permission-deck-shelf",
    "permission-allowed",
    "permission-allowed-thread",
    "permission-rejected",
    "delegation-ask-short",
    "delegation-ask-long",
    "delegation-ask-narrowed",
];

const GEOMETRY: &[&str] = &[
    "decision-deck",
    "permission-decision",
    "question-decision",
    "deck-header",
    "deck-choices",
    "question-scrollbox",
    "permission-prev",
    "permission-next",
    "deck-tuck",
    "deck-tucked",
    "composer-editor",
    "composer-draft-viewport",
];

pub(in crate::snapshots) fn check(mut args: impl Iterator<Item = String>) -> Result<()> {
    let size_filter = args.next();
    let scene_filter = args.next();
    let mut failures = Vec::new();
    let mut passed = 0;
    let mut cases = 0;
    let names: Vec<_> = PRIMARY
        .iter()
        .copied()
        .chain(permission_review::SCENES.iter().copied())
        .chain(worst::scene_names())
        .map(str::to_owned)
        .chain(permission_review::input_scenes())
        .filter(|scene| {
            scene_filter
                .as_ref()
                .is_none_or(|wanted| scene.contains(wanted))
        })
        .collect();
    for &(label, width, height) in SIZES
        .iter()
        .filter(|(label, ..)| size_filter.as_ref().is_none_or(|size| size == label))
    {
        for theme in [ThemeMode::Light, ThemeMode::Dark] {
            for with_draft in [false, true] {
                for scene in &names {
                    let name = format!("{scene} {label} {theme:?} draft={with_draft}");
                    cases += 1;
                    let dimensions = size(px(width), px(height));
                    match exercise(scene, dimensions, theme, with_draft) {
                        Ok(result) => {
                            passed += 1;
                            log::info!("PASS {name} {result}");
                        }
                        Err(err) => {
                            log::error!("FAIL {name} {err}");
                            failures.push(name);
                        }
                    }
                }
            }
        }
        if label != "1080x440" {
            for &scene in limits::SCENES.iter().filter(|scene| {
                limits::sized(scene, label)
                    && scene_filter
                        .as_ref()
                        .is_none_or(|wanted| scene.contains(wanted))
            }) {
                let name = format!("{scene} {label}");
                cases += 1;
                match limits::exercise(scene, size(px(width), px(height))) {
                    Ok(()) => {
                        passed += 1;
                        log::info!("PASS {name} bounded request layout");
                    }
                    Err(err) => {
                        log::error!("FAIL {name} {err}");
                        failures.push(name);
                    }
                }
            }
        }
    }
    log::info!("Deck layout matrix: {passed}/{cases} passed.");
    if cases == 0 {
        return Err("no matching deck layout fixtures".into());
    }
    if !failures.is_empty() {
        return Err(format!("{} deck layout cases failed", failures.len()).into());
    }
    Ok(())
}

fn prepare(
    scene: &str,
    dimensions: Size<Pixels>,
    theme: ThemeMode,
    draft: bool,
) -> Result<Fixture> {
    let mut fixture = if scene.starts_with("break-") {
        worst::prepared_scene(scene, dimensions, theme)?
    } else if scene.starts_with("delegation-") {
        delegations::prepare(scene, dimensions, theme)?
    } else if permission_review::SCENES.contains(&scene)
        || scene.starts_with("permission-full-input-")
    {
        permission_review::prepared_scene(scene, dimensions, theme)?
    } else {
        let scene = scenes::named(scene)?
            .into_iter()
            .next()
            .ok_or("no such scene")?;
        let mut fixture = scene.fixture(dimensions, theme)?;
        scene.play(&mut fixture)?;
        fixture
    };
    fixture.update(|view, window, cx| {
        view.snapshot_composer().update(cx, |input, cx| {
            input.set_value(if draft { worst::DRAFT } else { "" }.to_owned(), window, cx);
        });
    })?;
    fixture.permission_ready()?;
    fixture.frame()?;
    fixture.frame()?;
    Ok(fixture)
}

fn exercise(
    scene: &str,
    dimensions: Size<Pixels>,
    theme: ThemeMode,
    draft: bool,
) -> Result<&'static str> {
    let mut fixture = prepare(scene, dimensions, theme, draft)?;
    let active_card = stable(&mut fixture)?;
    if !active_card || fixture.read(|view| view.snapshot_deck_front().1) {
        return Ok("without a front decision");
    }
    if matches!(
        scene,
        "break-worst-launch" | "break-worst-launch-open" | "break-max-deck" | "break-one-launch"
    ) {
        launch_contents(&mut fixture)?;
    }
    if scene == "break-max-deck" && dimensions.height == px(440.) {
        peeks_yield(&mut fixture)?;
    }
    if dimensions.height >= px(760.)
        && matches!(
            scene,
            "break-worst-launch-open"
                | "permission-review-expanded"
                | "permission-full-input-network-expanded"
                | "break-max-question"
        )
    {
        if scene == "break-worst-launch-open" && dimensions.height == px(760.) {
            same_assignment_height(&mut fixture, dimensions)?;
        }
        review_cap(&mut fixture)?;
    }
    let id = match fixture.read(|view| view.snapshot_deck_front().0) {
        Some(Card::Decision(DecisionId::Permission(id))) => id,
        Some(Card::Decision(DecisionId::Question(id))) => {
            fixture.click("question-decline")?;
            fixture.wait("the question refusal", |view| {
                view.active_tab()
                    .is_some_and(|tab| tab.copy.borrow().pending_question(&id).is_none())
            })?;
            return Ok("question");
        }
        _ => return Err("a decision was drawn without a request id".into()),
    };
    let refuse = choice_id(&mut fixture, Choice::RejectOnce);
    let unavailable = matches!(
        scene,
        "delegation-ask-narrowed" | "break-worst-child" | "break-one-child"
    );
    if let Some(allow) = choice_id(&mut fixture, Choice::AllowOnce) {
        if unavailable {
            require_unavailable(&mut fixture, &allow)?;
        } else {
            allow_case(&mut fixture, scene, allow)?;
            if !fixture.read(|view| view.snapshot_permission_sent(&id)) {
                return Err(format!("allow did not send for request {id:?}").into());
            }
        }
    }
    if refuse.is_some() {
        let mut fixture = prepare(scene, dimensions, theme, draft)?;
        let current = fixture
            .read(|view| match view.snapshot_deck_front().0 {
                Some(Card::Decision(DecisionId::Permission(id))) => Some(id),
                _ => None,
            })
            .ok_or("no front request in the refusal fixture")?;
        let refuse = choice_id(&mut fixture, Choice::RejectOnce)
            .ok_or("the intended request lost its refusal")?;
        fixture.click(refuse)?;
        if !fixture.read(|view| view.snapshot_permission_sent(&current)) {
            return Err("refusal did not send for the prepared request".into());
        }
    }
    Ok(if unavailable {
        "unverifiable decision"
    } else {
        "decision"
    })
}

fn allow_case(fixture: &mut Fixture, scene: &str, allow: String) -> Result<()> {
    if matches!(scene, "break-one-deck" | "break-one-launch")
        && fixture.window(|window, _| window.find(allow.clone()).disabled())? == Some(true)
    {
        return Err("the whole request required an extra reading step".into());
    }
    let before = (scene == "break-worst-launch-open")
        .then(|| review_note(fixture, &allow, "Scroll to the end"))
        .transpose()?;
    read_to_allow(fixture, &allow)?;
    stable(fixture)?;
    if scene == "break-worst-launch" {
        launch_contents(fixture)?;
    }
    if let Some(before) = before {
        let after = review_note(
            fixture,
            &allow,
            "Allow in thread covers the rule shown above",
        )?;
        if after.slot != before.slot || after.choice != before.choice {
            return Err(format!("the review note or choices moved: {before:?} → {after:?}").into());
        }
        if after.slot.size.height != before.text_height.max(after.text_height) {
            return Err(format!("the note left unused space: {before:?} → {after:?}").into());
        }
    }
    fixture.click(allow)
}

pub(super) fn launch_contents(fixture: &mut Fixture) -> Result<()> {
    let review = fixture
        .read(|view| {
            let (Some(Card::Decision(DecisionId::Permission(id))), false) =
                view.snapshot_deck_front()
            else {
                return None;
            };
            view.active_tab()?.permission_review(&id)
        })
        .ok_or("the front launch had no review details")?;
    use crate::theme::scale::typography;
    let title = review
        .details
        .title
        .as_deref()
        .ok_or("missing launch title")?;
    let context = review
        .details
        .launch
        .as_ref()
        .ok_or("missing launch context")?;
    let parts = [
        (
            "permission-review-title",
            Some(title),
            typography::LABEL,
            FontWeight::MEDIUM,
        ),
        (
            "permission-review-context",
            Some(context.summary.text.as_str()),
            typography::SMALL,
            FontWeight::NORMAL,
        ),
        (
            "permission-review-narrowing",
            context.narrowing.as_deref(),
            typography::SMALL,
            FontWeight::NORMAL,
        ),
        (
            "permission-review-folder",
            context.folder.as_ref().map(|folder| folder.text.as_str()),
            typography::SMALL,
            FontWeight::NORMAL,
        ),
        (
            "permission-grant-scope",
            review
                .details
                .scope
                .as_ref()
                .map(|scope| scope.text.as_str()),
            typography::CAPTION,
            FontWeight::NORMAL,
        ),
    ];
    fixture.window(|window, cx| {
        for (id, text, style, weight) in parts {
            if let Some(text) = text {
                assert_wrapped(window, cx, id, text, style, weight)?;
            }
        }
        Ok(())
    })?
}

pub(super) fn assert_wrapped(
    window: &Window,
    cx: &App,
    id: &str,
    expected_text: &str,
    style: crate::theme::scale::TextStyle,
    weight: FontWeight,
) -> Result<()> {
    let node = window
        .try_find(id.to_owned())
        .ok_or_else(|| format!("{id} missing from review"))?;
    let bounds = node.bounds();
    let card = window.find("permission-decision").bounds();
    if bounds.left() < card.left() || bounds.right() > card.right() {
        return Err(format!("{id} extends past the card horizontally").into());
    }
    let mut face = font(cx.theme().font_family.clone());
    face.weight = weight;
    let run = TextRun {
        len: expected_text.len(),
        font: face,
        color: hsla(0., 0., 0., 1.),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let lines = window.text_system().shape_text(
        expected_text.to_owned().into(),
        style.size,
        &[run],
        Some(bounds.size.width),
        None,
    )?;
    let scale = window.scale_factor();
    let line_height = px((f32::from(style.line_height) * scale).floor() / scale);
    let expected_height: Pixels = lines.iter().map(|line| line.size(line_height).height).sum();
    if node.label() != Some(expected_text) || bounds.size.height + px(1.) < expected_height {
        return Err(format!(
            "{id} drew {:?}, needs {expected_height:?} for its wrapped text",
            bounds.size.height
        )
        .into());
    }
    Ok(())
}

fn peeks_yield(fixture: &mut Fixture) -> Result<()> {
    fixture.window(|window, _| {
        let stack = window.find("decision-deck");
        let front = window.find("permission-decision");
        if stack.bounds().top() != front.bounds().top()
            || !stack.label().is_some_and(|label| label.contains("38"))
            || window.try_find("permission-next").is_none()
        {
            return Err("the short deck kept its peeks or lost its count and pager".into());
        }
        Ok(())
    })?
}

#[derive(Debug)]
struct NoteGeometry {
    slot: Bounds<Pixels>,
    text_height: Pixels,
    choice: Bounds<Pixels>,
}

fn review_note(fixture: &mut Fixture, allow: &str, words: &str) -> Result<NoteGeometry> {
    let grant =
        choice_id(fixture, Choice::AllowAlways).ok_or("opening the assignment lost its grant")?;
    fixture.window(|window, _| {
        let choice = window.find(allow.to_owned()).bounds();
        let choices = window.find("deck-choices").bounds();
        let Some(note) = window.try_find("deck-permission-note") else {
            let band = choice.top() - choices.top();
            return Err(
                format!("no shared review note in the {band:?} band above the choices").into(),
            );
        };
        let note_bounds = note.bounds();
        let caption = if words == "Scroll to the end" {
            window.try_find("permission-changed").or_else(|| window.try_find("permission-withheld"))
        } else {
            window.try_find("permission-grant-summary")
        };
        let caption = caption.ok_or_else(|| format!("the review slot did not draw {words:?}"))?;
        if !caption.label().is_some_and(|text| text.contains(words))
            || note_bounds.top() != choices.top()
            || caption.bounds().bottom() != note_bounds.bottom()
            || choice.top() - note_bounds.bottom() > px(10.)
        {
            return Err(
                format!("expected {words:?} directly above the choices, saw {:?} at {note_bounds:?} above {choice:?}", caption.label()).into(),
            );
        }
        let grant = window.find(grant);
        if grant.label() != Some("Allow in thread")
            || !grant.description().is_some_and(|hint| hint.contains("rule shown in the review"))
        {
            return Err("the grant control did not point to the scope in the review".into());
        }
        Ok(NoteGeometry {
            slot: note_bounds,
            text_height: caption.bounds().size.height,
            choice,
        })
    })?
}

fn review_cap(fixture: &mut Fixture) -> Result<()> {
    fixture.window(|window, _| {
        let title = window.find("title-bar-main").bounds();
        let composer = window.find("composer-editor").bounds();
        let card = window
            .try_find("permission-decision")
            .unwrap_or_else(|| window.find("question-decision"));
        let body = window
            .try_find("permission-review-scrollbox")
            .unwrap_or_else(|| window.find("question-scrollbox"));
        let viewport = body.bounds().size.height;
        if viewport > px(12. * 21.) || viewport < px(8. * 21.) {
            return Err(
                format!("the open review body is {viewport:?}; expected 8–12 lines").into(),
            );
        }
        let thread = card.bounds().top() - title.bottom();
        if thread < px(100.) || card.bounds().top() >= composer.top() {
            return Err(
                format!("only {thread:?} of the thread is visible above the open card").into(),
            );
        }
        Ok(())
    })?
}

fn same_assignment_height(fixture: &mut Fixture, original: Size<Pixels>) -> Result<()> {
    let height = |fixture: &mut Fixture| {
        fixture.window(|window, _| window.find("permission-decision").bounds().size.height)
    };
    let at_760 = height(fixture)?;
    for dimensions in [
        size(px(1280.), px(800.)),
        size(px(1280.), px(1400.)),
        original,
    ] {
        fixture.window(|window, cx| {
            window.resize(dimensions);
            window.bounds_changed(cx);
        })?;
        fixture.permission_ready()?;
        stable(fixture)?;
        let current = height(fixture)?;
        if current != at_760 {
            return Err(format!(
                "the same open assignment grew from {at_760:?} to {current:?} at {dimensions:?}"
            )
            .into());
        }
        review_cap(fixture)?;
    }
    Ok(())
}

fn require_unavailable(fixture: &mut Fixture, allow: &str) -> Result<()> {
    if !fixture.window(|window, _| {
        window
            .try_find(allow.to_owned())
            .is_some_and(|node| node.disabled() == Some(true))
            && window
                .try_find("permission-withheld")
                .and_then(|node| node.label().map(str::to_owned))
                .is_some_and(|label| label.contains("couldn’t be verified"))
    })? {
        return Err(
            "an intentionally unverifiable fixture did not explain why Allow was off".into(),
        );
    }
    Ok(())
}

fn stable(fixture: &mut Fixture) -> Result<bool> {
    let read = |fixture: &mut Fixture| {
        fixture.window(|window, _| {
            let deck = GEOMETRY
                .iter()
                .map(|&id| window.try_find(id).map(|node| node.bounds()))
                .collect::<Vec<_>>();
            // Needs you can draw a review scrollbox in each request card.
            let reviews = window
                .find_all("permission-review-scrollbox")
                .into_iter()
                .map(|node| node.bounds())
                .collect::<Vec<_>>();
            (deck, reviews)
        })
    };
    let initial = read(fixture)?;
    let first = &initial.0;
    let title =
        fixture.window(|window, _| window.try_find("title-bar-main").map(|node| node.bounds()))?;
    let card = first[1].or(first[2]);
    let deck = first[0];
    let composer = first[10];
    let decision = first[3].is_some() || first[4].is_some();
    if decision {
        let (Some(title), Some(card), Some(deck), Some(composer), Some(header), Some(choices)) =
            (title, card, deck, composer, first[3], first[4])
        else {
            return Err("there was no measured header, card, composer or choice row".into());
        };
        if deck.top() < title.bottom()
            || card.top() < title.bottom()
            || header.top() < card.top()
            || choices.bottom() > composer.top()
            || header.bottom() > choices.top()
            || card.bottom() > composer.top() + crate::theme::scale::deck::TUCK
        {
            return Err(format!("decision outside its room: {title:?} {deck:?} {card:?} {header:?} {choices:?} {composer:?}").into());
        }
    }
    for step in 0..8 {
        if step >= 5 {
            fixture.cx.advance_clock(Duration::from_millis(200));
        }
        fixture.cx.run_until_parked();
        let frames = fixture.window(|window, cx| {
            let callbacks = window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
            callbacks
        })?;
        if read(fixture)? != initial {
            return Err(format!("deck geometry changed without input on frame {step}").into());
        }
        if decision && frames != 0 {
            return Err(
                format!("an idle deck requested {frames} frame callbacks on frame {step}").into(),
            );
        }
    }
    Ok(decision)
}
