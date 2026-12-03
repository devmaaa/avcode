//! Off-screen cases for draft input and Markdown.

use avcode_events::{StopReason, ThreadEvent};
use gpui_kit::component::ThemeMode;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{ClipboardItem, EntityInputHandler as _, MouseButton, Pixels, px, size};

use crate::snapshots::{Fixture, Result, thread_setup};

pub(super) fn paste_grow_and_undo() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(900.), px(640.)),
        ThemeMode::Light,
    )?;
    fixture.frame()?;
    let short = composer_height(&mut fixture)?;
    let draft = "日本語 🧪\n".repeat(40);
    fixture.window(|window, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(draft.clone()));
        window.press("cmd-v", cx);
    })?;
    fixture.frame()?;
    let tall = composer_height(&mut fixture)?;
    if tall <= short
        || !fixture.read(|view| {
            view.active_tab()
                .is_some_and(|tab| tab.draft.as_ref() == draft)
        })
    {
        return Err("The composer did not grow and preserve the multiline Unicode paste".into());
    }
    thread_setup::timeline::apply(
        &mut fixture,
        vec![
            ThreadEvent::UserMessage {
                text: "An earlier message".into(),
            },
            ThreadEvent::MessageChunk {
                text: "An answer arrives while editing.".into(),
            },
        ],
    )?;
    fixture.frame()?;
    fixture.window(|window, cx| window.press("cmd-z", cx))?;
    fixture.frame()?;
    if composer_height(&mut fixture)? != short
        || !fixture.read(|view| view.active_tab().is_some_and(|tab| tab.draft.is_empty()))
    {
        return Err("Undo after a streaming redraw did not restore the shorter draft".into());
    }
    Ok(())
}

fn composer_height(fixture: &mut Fixture) -> Result<Pixels> {
    fixture
        .window(|window, _| {
            window
                .try_find("composer-editor")
                .map(|target| target.bounds().size.height)
        })?
        .ok_or_else(|| "the composer editor is outside the viewport".into())
}

pub(super) fn composition_and_limit() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    let input = fixture.read(|view| view.snapshot_composer());
    fixture.window(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_and_mark_text_in_range(None, "にほん", Some(3..3), window, cx);
        });
        window.press("enter", cx);
    })?;
    if fixture.read(|view| view.active_tab().is_some_and(|tab| tab.can_stop())) {
        return Err("Enter sent an uncommitted composition".into());
    }
    fixture.window(|window, cx| {
        input.update(cx, |input, cx| {
            input.replace_text_in_range(None, "日本", window, cx);
        });
        let line = format!("{}\n", "語".repeat(64));
        let oversized = line.repeat(1_400);
        input.update(cx, |input, cx| input.set_value(oversized, window, cx));
        window.press("enter", cx);
    })?;
    if !fixture.read(|view| {
        view.active_tab().is_some_and(|tab| {
            !tab.can_stop()
                && tab.draft.len() > crate::composer::submission::MAX_BYTES
                && tab
                    .notice
                    .as_deref()
                    .is_some_and(|notice| notice.contains("256 KiB"))
        })
    }) {
        return Err("A large rejected prompt did not stay editable".into());
    }
    fixture.window(|window, cx| {
        input.update(cx, |input, cx| input.set_value("日本  ", window, cx));
        window.press("enter", cx);
        window.press("enter", cx);
    })?;
    fixture.wait(
        "one committed prompt including its trailing spaces",
        |view| {
            view.active_tab().is_some_and(|tab| {
                let copy = tab.copy.borrow();
                copy.timeline.prompts().len() == 1
                && copy.items().iter().any(|item| {
                    matches!(item, crate::thread::Item::User { text } if text == "日本  ")
                })
            })
        },
    )
}

pub(super) fn markdown_parity() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    let asynchronous = "A longer paragraph to parse on the background executor.\n\n".repeat(110);
    let cases: &[&[&str]] = &[
        &[
            "[Read][id]\n\nAnother paragraph\n\n",
            "[id]: https://example.invalid/\n",
        ],
        &[
            "[id]: https://example.invalid/\n\nFirst paragraph\n\n",
            "[Read][id]\n",
        ],
        &["<pre>first", "\nsecond</pr", "e>\n\nAfter"],
        &["````text\n```\nfirst\n", "second\n``", "``\n"],
        &["~~~text\r\nNonbreaking\u{a0}space\r\n", "~~", "~\t\r\n"],
        &["1. First\n   ```text\n   content\n", "   ```\n2. Second"],
        &["> Quote\n>\n> ```\n> indented\n", "> text\n> ```"],
        &["```text\nunfinished", " fence"],
        &["| a | b |\n", "|---|---|\n", "| escaped \\| pipe | |\n"],
        &[
            "hello **wor",
            "ld** and [an incomplete link](https://example.invalid/",
            ")",
        ],
        &["Keeping 👩", "\u{200d}💻 and Cafe", "\u{301} together"],
        &[
            "Arabic العربية and `// 中文`\n\n",
            "```text\n\tcol\tvalue\n```",
        ],
        &[&asynchronous, "**Latest", " text**\n"],
    ];
    for &chunks in cases {
        let text = chunks.concat();
        let (streamed, cold) =
            fixture.window(|_, cx| crate::markdown::snapshot_states(chunks, cx))?;
        let mut matched = false;
        for _ in 0..20 {
            fixture.frame()?;
            matched = fixture.window(|_, cx| {
                let actual = streamed.read(cx).rendered_text();
                let expected = cold.read(cx).rendered_text();
                actual.source() == text && actual.as_str() == expected.as_str()
            })?;
            if matched {
                break;
            }
        }
        if !matched {
            return Err(format!("Streamed Markdown diverged from a cold parse: {text:?}").into());
        }
    }
    Ok(())
}

pub(super) fn distinct_code_copy() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(1080.), px(760.)),
        ThemeMode::Light,
    )?;
    for text in ["first fence", "second fence"] {
        thread_setup::timeline::apply(
            &mut fixture,
            vec![
                ThreadEvent::UserMessage {
                    text: "Show one fence.".into(),
                },
                ThreadEvent::MessageChunk {
                    text: format!("```text\n{text}\n```\n"),
                },
                ThreadEvent::TurnEnd {
                    failure: None,
                    stop_origin: None,
                    reason: StopReason::Completed,
                    detail: None,
                },
            ],
        )?;
    }
    fixture.frame()?;
    let copied = fixture.window(|window, cx| {
        window
            .find_all("copy-code")
            .into_iter()
            .filter(|button| button.visible())
            .filter_map(|button| {
                let point = button.bounds().center();
                window.pointer_move(point, None, cx);
                window.pointer_down(point, MouseButton::Left, cx);
                window.pointer_up(point, MouseButton::Left, cx);
                cx.read_from_clipboard().and_then(|item| item.text())
            })
            .collect::<Vec<_>>()
    })?;
    if copied.len() != 2
        || !copied.iter().any(|text| text.trim_end() == "first fence")
        || !copied.iter().any(|text| text.trim_end() == "second fence")
    {
        return Err("The two code-copy controls did not copy distinct fence bodies".into());
    }
    Ok(())
}
