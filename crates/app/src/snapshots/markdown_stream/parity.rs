use std::collections::BTreeSet;

use super::{Result, TextViewState, Window2, literal, probe, replies, snapshot_stream};
use gpui_kit::AppContext as _;

pub(super) fn check(window: &mut Window2) -> Result<()> {
    assert_splits(
        window,
        "byte 15",
        "[x][r&copy;]\n\n> quote\n\n[r&copy;]: /url",
        0..=36,
    )?;
    for n in 0..4 {
        let reply = format!(
            "[label &amp;][r{n}&#169;] and [^n{n}].\n\n> *note*\n\n[r{n}&#169;]: /url-{n}\n\n[^n{n}]: `&lt;` **footnote**."
        );
        assert_splits(window, "generated reference", &reply, 0..=reply.len())?;
    }
    for (label, small) in [
        ("list", "- one\n- **two**\n- three"),
        ("table", "| a | b |\n|---|---|\n| *c* | d |\n| e | f |"),
        ("quote", "> one\n>\n> **two**\n>\n> three"),
        (
            "paragraph",
            "Paragraph with `code` and &copy; before a later definition.",
        ),
        ("list fence", "- item\n\n  ```text\n  **two**\n  ```"),
        ("quote fence", "> ```text\n> **two**\n> ```"),
        (
            "nested list",
            "> - item\n>   1. one\n>      - two\n>      - three",
        ),
    ] {
        let reply = reference(small, "");
        assert_splits(window, label, &reply, 0..=reply.len())?;
    }
    for (label, block) in replies::long_blocks() {
        let closer = match label {
            "list fence" => "\n  ```",
            "quote fence" => "\n> ```",
            _ => "",
        };
        let limit = block.floor_char_boundary(block.len().min(24 * 1024 - 168));
        let reply = reference(&block[..limit], closer);
        if reply.len() <= 4096 {
            return Err(format!("{label} did not exercise deferred final parsing").into());
        }
        let cuts = [
            0,
            15,
            383,
            384,
            385,
            4095,
            4096,
            4097,
            reply.len() - 1,
            reply.len(),
        ];
        assert_splits(
            window,
            label,
            &reply,
            cuts.into_iter().chain((2048..reply.len()).step_by(2048)),
        )?;
    }
    Ok(())
}

fn reference(body: &str, closer: &str) -> String {
    format!(
        "[label &amp;][later] and [^1].\n\n{body}{closer}\n\n[later]: /target\n\n[^1]: &#169; at the end."
    )
}

fn assert_splits(
    window: &mut Window2,
    label: &str,
    reply: &str,
    cuts: impl IntoIterator<Item = usize>,
) -> Result<()> {
    let (cold, destinations) = cold(window, reply)?;
    if !destinations.iter().any(|link| link.starts_with('/')) {
        return Err(format!("{label}: the cold view drew no reference link").into());
    }
    for cut in cuts {
        let cut = reply.floor_char_boundary(cut.min(reply.len()));
        window.host(|host, cx| host.probe = probe(cx))?;
        window.feed(&reply[..cut], true)?;
        window.feed(reply, true)?;
        window.host(|_, cx| snapshot_stream::start(cx))?;
        window.feed(reply, false)?;
        let (streamed, links) =
            window.host(|host, cx| (host.probe.rendered(cx), snapshot_stream::links(cx)))?;
        if streamed != cold || links != destinations {
            return Err(format!(
                "{label} at cut {cut}: streamed text or link destinations differ from cold"
            )
            .into());
        }
    }
    Ok(())
}

fn cold(window: &mut Window2, reply: &str) -> Result<(String, BTreeSet<String>)> {
    window.host(|host, cx| {
        host.probe = probe(cx);
        snapshot_stream::start(cx);
        let display = literal::source(reply);
        host.cold = Some(cx.new(|cx| TextViewState::markdown(&display, cx)));
    })?;
    window.frames()?;
    window.host(|host, cx| {
        let text = host
            .cold
            .take()
            .map(|state| state.read(cx).rendered_text().as_str().to_owned());
        (text.unwrap_or_default(), snapshot_stream::links(cx))
    })
}
