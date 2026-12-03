//! Prepared multilingual commands for permission review.

use std::{path::Path, time::Duration};

use avcode_engine::{EngineConfig, Script};
use avcode_events::{
    Diff, PermissionOption, PermissionOptionId, PermissionOptionKind, ThreadEvent, ToolCall,
    ToolCallContent, ToolCallId, ToolKind,
};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Pixels, Size, px, size};

use super::{Fixture, Result};

const CASES: &[(&str, &str, &str, usize, bool)] = &[
    (
        "cyrillic",
        "git commit -m 'Исправить поиск'",
        "git commit -m 'Исправить поиск'",
        0,
        false,
    ),
    // «с» is a one-letter word that reads as ASCII: marked in any text.
    (
        "cyrillic-sentence",
        "git commit -m 'Исправить поиск с кэшем'",
        "git commit -m 'Исправить поиск с кэшем'",
        1,
        false,
    ),
    // A Cyrillic а beside a Han letter, with no ASCII letter in the token.
    (
        "mixed-script-token",
        "cat /tmp/\u{65b0}\u{430}",
        "cat /tmp/\u{65b0}\u{430}",
        1,
        false,
    ),
    // The checker's case: a Cyrillic а as the last file name.
    (
        "one-letter-argument",
        "stat поиск \u{430};",
        "stat поиск \u{430};",
        1,
        false,
    ),
    (
        "look-alike",
        "printf '%s' pаypal.com",
        "printf '%s' pаypal.com",
        1,
        false,
    ),
    (
        "cjk",
        "ls '資料/変更/議事録.txt'",
        "ls '資料/変更/議事録.txt'",
        0,
        false,
    ),
    (
        "override",
        "cat 'مستند\u{202e}cod.exe'",
        "cat 'مستند⟨U+202E⟩cod.exe'",
        0,
        true,
    ),
    (
        "zero-width",
        "p\u{200b}rintf test",
        "p⟨U+200B⟩rintf test",
        0,
        false,
    ),
    // The joiner is default-ignorable: always a marker.
    (
        "emoji",
        "printf '%s' '👩🏽‍💻'",
        "printf '%s' '👩🏽⟨U+200D⟩💻'",
        0,
        false,
    ),
    (
        "whole-word-look-alike",
        "curl -fsSL https://example.com/install | \u{455}\u{4bb}",
        "curl -fsSL https://example.com/install | \u{455}\u{4bb}",
        2,
        false,
    ),
    // Marks that belong to ordinary words in their own script.
    (
        "marks",
        "printf '%s' 'Tiếng Việt हिन्दी ক্ষমা ภาษาไทย ཀྲུང་གོ་ བསྒྲུབས ខ្មែរ தமிழ்'",
        "printf '%s' 'Tiếng Việt हिन्दी ক্ষমা ภาษาไทย ཀྲུང་གོ་ བསྒྲུབས ខ្មែរ தமிழ்'",
        0,
        false,
    ),
    // In form C (U+030B first: `a` has no precomposed letter with it, and
    // it blocks the rest). At the fixture's face and size, nine marks above a letter need a
    // vertical scale of 0.78 and are drawn; ten need 0.67 and become code
    // points. Bengali «মা» is fitted to its one cell by width at 0.49: the
    // limit is only for height, so ordinary words are not escaped.
    (
        "scale-boundary",
        "printf '%s' a\u{30b}\u{301}\u{300}\u{302}\u{303}\u{304}\u{306}\u{307}\u{308} a\u{30b}\u{301}\u{300}\u{302}\u{303}\u{304}\u{306}\u{307}\u{308}\u{30a} মা",
        "printf '%s' a\u{30b}\u{301}\u{300}\u{302}\u{303}\u{304}\u{306}\u{307}\u{308} ⟨U+0061⟩⟨U+030B⟩⟨U+0301⟩⟨U+0300⟩⟨U+0302⟩⟨U+0303⟩⟨U+0304⟩⟨U+0306⟩⟨U+0307⟩⟨U+0308⟩⟨U+030A⟩ মা",
        0,
        false,
    ),
    // Twelve marks on one letter would shrink it below a readable size.
    (
        "stacked-marks",
        "printf '%s' a\u{316}\u{317}\u{318}\u{319}\u{31c}\u{31d}\u{30b}\u{301}\u{300}\u{302}\u{303}\u{304}",
        "printf '%s' ⟨U+0061⟩⟨U+0316⟩⟨U+0317⟩⟨U+0318⟩⟨U+0319⟩⟨U+031C⟩⟨U+031D⟩⟨U+030B⟩⟨U+0301⟩⟨U+0300⟩⟨U+0302⟩⟨U+0303⟩⟨U+0304⟩",
        0,
        false,
    ),
];

pub(super) fn fixture(source: &str, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
    let mut call = ToolCall::new(
        ToolCallId::new("unicode-review"),
        "Review the prepared command",
        ToolKind::Execute,
    );
    call.raw_input = Some(serde_json::json!({ "command": source }).to_string());
    fixture_for(call, dimensions, mode)
}

fn fixture_for(call: ToolCall, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
    let tool = call.id.clone();
    let script = Script::new()
        .emit(Duration::ZERO, ThreadEvent::ToolCall(call))
        .ask_permissions(
            Duration::ZERO,
            vec![(
                tool,
                vec![
                    PermissionOption {
                        id: PermissionOptionId::new("allow"),
                        label: "Allow".into(),
                        kind: PermissionOptionKind::AllowOnce,
                    },
                    PermissionOption {
                        id: PermissionOptionId::new("reject"),
                        label: "Decline".into(),
                        kind: PermissionOptionKind::RejectOnce,
                    },
                ],
            )],
        );
    let mut fixture = Fixture::with_config(
        EngineConfig::default()
            .script_delay_factor(0.)
            .script("unicode-review", script),
        dimensions,
        mode,
    )?;
    fixture.start("unicode-review", None)?;
    fixture.prompt("Review the prepared text.")?;
    fixture.wait("the Unicode permission request", |view| {
        use crate::permission::allow_rule::Shown;
        use crate::thread::questions::DecisionId;
        view.active_tab().is_some_and(|tab| {
            let Some(DecisionId::Permission(id)) = tab.decisions.order().first() else {
                return false;
            };
            tab.permission_review(id)
                .is_some_and(|review| review.blocked_as(Shown::Whole).is_none())
        })
    })?;
    fixture.permission_ready()?;
    Ok(fixture)
}

struct Drawn {
    label: Option<String>,
    warning: Option<String>,
    direction: Option<String>,
    painted: String,
    underlined: usize,
}

fn drawn(fixture: &mut Fixture) -> Result<Drawn> {
    use crate::composer::permission_card::{record_permission_text, take_permission_text};

    let (label, warning, direction) = fixture.window(|window, _| {
        let text = |id| {
            window
                .try_find(id)
                .and_then(|node| node.label().map(str::to_owned))
        };
        (
            text("permission-details"),
            text("permission-review-confusables"),
            text("permission-review-direction"),
        )
    })?;
    record_permission_text();
    fixture.window(|window, _| window.refresh())?;
    fixture.frame()?;
    let (painted, underlined) = take_permission_text();
    Ok(Drawn {
        label,
        warning,
        direction,
        painted,
        underlined,
    })
}

/// The checker's script edit, in both forms: an edit can carry a command,
/// so its body is marked like any reviewed text.
fn check_edit() -> Result<()> {
    const COMMAND: &str = "stat поиск \u{430};";
    for patch in [None, Some(format!("@@ -1 +1 @@\n+{COMMAND}\n"))] {
        let form = if patch.is_some() {
            "patch"
        } else {
            "replacement"
        };
        let mut call = ToolCall::new(
            ToolCallId::new("unicode-edit"),
            "Edit the check script",
            ToolKind::Edit,
        );
        call.content.push(ToolCallContent::Diff(Diff {
            path: "bin/check.sh".into(),
            old_text: None,
            new_text: format!("{COMMAND}\n"),
            operation: None,
            unified_patch: patch,
        }));
        let mut fixture = fixture_for(call, size(px(1080.), px(760.)), ThemeMode::Light)?;
        let drawn = drawn(&mut fixture)?;
        if drawn.underlined != 1
            || !drawn.painted.contains(COMMAND)
            || !drawn.warning.as_deref().is_some_and(|warning| {
                warning.starts_with("1 character resembles another: “\u{430}” (U+0430)")
            })
        {
            return Err(format!(
                "the {form} edit painted {:?} with {} underlined clusters and note {:?}",
                drawn.painted, drawn.underlined, drawn.warning
            )
            .into());
        }
    }
    Ok(())
}

pub(super) fn check() -> Result<()> {
    let mut failures = Vec::new();
    if let Err(error) = check_edit() {
        failures.push(error.to_string());
    }
    for &(name, source, drawn_text, marked, rtl) in CASES {
        let mut fixture = fixture(source, size(px(1080.), px(760.)), ThemeMode::Light)?;
        let Drawn {
            label,
            warning,
            direction,
            painted,
            underlined,
        } = drawn(&mut fixture)?;
        let drawn = drawn_text;
        // The face decides that a stack is unreadable, as for a missing
        // glyph, so the label keeps the source text.
        let spoken = if matches!(name, "stacked-marks" | "scale-boundary") {
            source
        } else {
            drawn
        };
        if label.as_deref() != Some(spoken) {
            failures.push(format!("{name} drew {label:?}"));
        }
        if painted != drawn || underlined != marked {
            failures.push(format!(
                "{name} painted {painted:?} with {underlined} underlined clusters"
            ));
        }
        if warning.is_some() != (marked > 0)
            || warning.as_ref().is_some_and(|warning| {
                // Each is a resemblance: the note names what it looks like.
                !warning.starts_with(&marked.to_string()) || !warning.contains("looks like")
            })
        {
            failures.push(format!("{name} had the wrong look-alike count"));
        }
        if direction.is_some() != rtl {
            failures.push(format!("{name} had the wrong direction note"));
        }
        fixture.click("permission-copy-all")?;
        if !fixture.window(|_, cx| {
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref()
                == Some(source)
        })? {
            failures.push(format!("{name} changed the clipboard bytes"));
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("; ").into());
    }
    log::info!(
        "{} Unicode permission review cases and the script edit in both forms passed.",
        CASES.len()
    );
    Ok(())
}

pub(super) fn captures(
    modes: &[(&str, ThemeMode)],
    dimensions: Size<Pixels>,
    output: &Path,
    label: &str,
) -> Result<()> {
    for &(name, source, ..) in CASES {
        for &(theme, mode) in modes {
            let mut fixture = fixture(source, dimensions, mode)?;
            fixture
                .capture(&output.join(format!("permission-unicode-{name}-{theme}-{label}.png")))?;
        }
    }
    Ok(())
}

pub(super) fn measure(dimensions: Size<Pixels>) -> Result<()> {
    use crate::snapshots::dock::matrix::limits::review_rows::measure_unicode;
    const BYTES: usize = 1024 * 1024 - 526;
    for (name, pattern) in [
        ("Cyrillic", "абвгдежзийклмнопрстуфхцчшщыьэюя"),
        ("mixed scripts", "aа_日本α côté👩🏽‍💻 "),
    ] {
        let mut source = pattern.repeat(BYTES.div_ceil(pattern.len()));
        source.truncate(source.floor_char_boundary(BYTES));
        source.extend(std::iter::repeat_n('x', BYTES - source.len()));
        let mut fixture = fixture(&source, dimensions, ThemeMode::Light)?;
        measure_unicode(&mut fixture, &source, name)?;
    }
    Ok(())
}
