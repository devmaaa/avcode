//! Prepared multilingual commands for permission review.

use std::{path::Path, time::Duration};

use avcode_engine::{EngineConfig, Script};
use avcode_events::{
    PermissionOption, PermissionOptionId, PermissionOptionKind, ThreadEvent, ToolCall, ToolCallId,
    ToolKind,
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
    // «с» is a one-letter word inside a Russian sentence.
    (
        "cyrillic-sentence",
        "git commit -m 'Исправить поиск с кэшем'",
        "git commit -m 'Исправить поиск с кэшем'",
        0,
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
    ("emoji", "printf '%s' '👩🏽‍💻'", "printf '%s' '👩🏽‍💻'", 0, false),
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
        "printf '%s' 'Tiếng Việt हिन्दी ক্ষমা ภาษาไทย ཀྲུང་གོ་ བསྒྲུབས ខ្មែរ தமிழ் Vie\u{323}\u{302}t'",
        "printf '%s' 'Tiếng Việt हिन्दी ক্ষমা ภาษาไทย ཀྲུང་གོ་ བསྒྲུབས ខ្មែរ தமிழ் Vie\u{323}\u{302}t'",
        0,
        false,
    ),
    // Twelve marks on one letter would shrink it below a readable size.
    (
        "stacked-marks",
        "printf '%s' a\u{301}\u{316}\u{300}\u{317}\u{302}\u{318}\u{303}\u{319}\u{304}\u{31c}\u{306}\u{31d}",
        "printf '%s' ⟨U+0061⟩⟨U+0301⟩⟨U+0316⟩⟨U+0300⟩⟨U+0317⟩⟨U+0302⟩⟨U+0318⟩⟨U+0303⟩⟨U+0319⟩⟨U+0304⟩⟨U+031C⟩⟨U+0306⟩⟨U+031D⟩",
        0,
        false,
    ),
];

pub(super) fn fixture(source: &str, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Fixture> {
    let tool = ToolCallId::new("unicode-review");
    let mut call = ToolCall::new(
        tool.clone(),
        "Review the prepared command",
        ToolKind::Execute,
    );
    call.raw_input = Some(serde_json::json!({ "command": source }).to_string());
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

pub(super) fn check() -> Result<()> {
    use crate::composer::permission_card::{record_permission_text, take_permission_text};

    let mut failures = Vec::new();
    for &(name, source, drawn, marked, rtl) in CASES {
        let mut fixture = fixture(source, size(px(1080.), px(760.)), ThemeMode::Light)?;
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
        // The face decides that a stack is unreadable, as for a missing
        // glyph, so the label keeps the source text.
        let spoken = if name == "stacked-marks" {
            source
        } else {
            drawn
        };
        if label.as_deref() != Some(spoken) {
            failures.push(format!("{name} drew {label:?}"));
        }
        record_permission_text();
        fixture.window(|window, _| window.refresh())?;
        fixture.frame()?;
        let (painted, underlined) = take_permission_text();
        if painted != drawn || underlined != marked {
            failures.push(format!(
                "{name} painted {painted:?} with {underlined} underlined clusters"
            ));
        }
        if warning.is_some() != (marked > 0)
            || warning.as_ref().is_some_and(|warning| {
                !warning.starts_with(&marked.to_string()) || !warning.contains("(Cyrillic)")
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
    log::info!("{} Unicode permission review cases passed.", CASES.len());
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
