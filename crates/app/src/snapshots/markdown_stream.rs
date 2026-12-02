//! Off-screen checks for a reply drawn while it streams, and for HTML in a
//! reply. Each prepared reply is fed in chunks through the views a
//! conversation row uses; at every state the finished blocks' view and the
//! tail's view must lay out exactly as one text view of the same text,
//! and once the reply ends they must be that text view. Pictures of the
//! streaming moments and the HTML replies go to `markdown-stream/` under
//! the target folder.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::base::text::TextViewState;
use gpui_kit::component::{ActiveTheme as _, ThemeMode, v_flex};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use super::Result;
use crate::markdown::literal;
use crate::markdown::snapshot_stream::{self, Probe, probe};
use crate::markdown::stream_replies as replies;
use crate::theme;

const WIDTH: f32 = 560.;

struct Host {
    probe: Probe,
    cold: Option<Entity<TextViewState>>,
    enable_raw_html: bool,
    tool: Option<String>,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let body = div().size_full().bg(background).p(px(16.));
        if let Some(tool) = &self.tool {
            return body
                .child(div().w(px(WIDTH)).child(crate::markdown::tool_text(
                    "literal-tool-output",
                    tool,
                    None,
                    window,
                    cx,
                )))
                .into_any_element();
        }
        let streamed = self.probe.draw(window, cx);
        let cold = self.cold.as_ref().map(|state| {
            let view = self.probe.cold(state, cx);
            if self.enable_raw_html {
                view.markdown_raw_html(true)
            } else {
                view
            }
        });
        body.child(
            v_flex()
                .w(px(WIDTH))
                .child(div().id("streamed").test_support().child(streamed))
                .children(cold.map(|cold| {
                    div()
                        .id("cold")
                        .test_support()
                        .absolute()
                        .left(px(WIDTH + 64.))
                        .w(px(WIDTH))
                        .child(cold)
                })),
        )
        .into_any_element()
    }
}

struct Window2 {
    cx: HeadlessAppContext,
    window: WindowHandle<Host>,
    heights: HashMap<String, Pixels>,
}

impl Window2 {
    fn open(mode: ThemeMode) -> Result<Self> {
        let mut cx = HeadlessAppContext::with_platform(
            platform::current_platform(true).text_system(),
            Arc::new(crate::assets::AppAssets),
            platform::current_headless_renderer,
        );
        cx.update(|cx| {
            init(cx);
            theme::install(mode, cx);
            cx.set_reduce_motion(true);
        });
        let window = cx.open_window(size(px(2. * WIDTH + 128.), px(900.)), |_, cx| {
            let probe = probe(cx);
            cx.new(|_| Host {
                probe,
                cold: None,
                enable_raw_html: false,
                tool: None,
            })
        })?;
        Ok(Self {
            cx,
            window,
            heights: HashMap::new(),
        })
    }

    fn frame(&mut self) -> Result<()> {
        self.cx.run_until_parked();
        self.cx.update_window(self.window.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        })?;
        Ok(())
    }

    /// Draws until every text view has parsed what it was given, and once
    /// more so the drawn layout is the parsed one.
    fn frames(&mut self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            self.frame()?;
            let current = self.host(|host, cx| {
                host.probe.current(cx)
                    && host
                        .cold
                        .as_ref()
                        .is_none_or(|cold| !cold.read(cx).rendered_text().source().is_empty())
            })?;
            if current {
                return self.frame();
            }
            if Instant::now() >= deadline {
                return Err("a text view never finished parsing".into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn host<R>(&mut self, run: impl FnOnce(&mut Host, &mut Context<Host>) -> R) -> Result<R> {
        let window = self.window;
        Ok(self
            .cx
            .update(|cx| window.update(cx, |host, _, cx| run(host, cx)))?)
    }

    fn height(&mut self, id: &str) -> Result<Pixels> {
        Ok(self.cx.update_window(self.window.into(), |_, window, _| {
            window
                .try_find(id.to_owned())
                .map(|node| node.bounds().size.height)
                .ok_or_else(|| format!("{id} is not drawn"))
        })??)
    }

    /// Feeds `text` and returns the text handed to the views.
    fn feed(&mut self, text: &str, streaming: bool) -> Result<String> {
        self.host(|host, cx| host.probe.update(text, streaming, cx))?;
        self.frames()?;
        self.host(|host, cx| host.probe.display(cx))
    }

    /// The height of one cold text view of `display`.
    fn cold_height(&mut self, display: &str) -> Result<Pixels> {
        if let Some(&height) = self.heights.get(display) {
            return Ok(height);
        }
        let display_owned = display.to_owned();
        self.host(|host, cx| {
            host.cold = Some(cx.new(|cx| TextViewState::markdown(&display_owned, cx)));
        })?;
        self.frames()?;
        let height = self.height("cold")?;
        self.host(|host, _| host.cold = None)?;
        self.heights.insert(display.to_owned(), height);
        Ok(height)
    }

    fn same_as_one_view(&mut self, display: &str, label: &str) -> Result<()> {
        let streamed = self.height("streamed")?;
        let cold = self.cold_height(display)?;
        if (streamed - cold).abs() > px(0.5) {
            return Err(format!(
                "{label}: the streaming views drew {streamed:?} high, one view of the same text {cold:?}: {display:?}"
            )
            .into());
        }
        Ok(())
    }

    fn save(&mut self, path: &Path) -> Result<()> {
        Ok(self.cx.capture_screenshot(self.window.into())?.save(path)?)
    }
}

/// Every cut point of `reply` for the short replies, a fixed sample for
/// the long one.
fn cuts(reply: &str) -> Vec<usize> {
    if reply.len() < 400 {
        return (1..=reply.len())
            .filter(|&at| reply.is_char_boundary(at))
            .collect();
    }
    let mut cuts = Vec::new();
    let mut state = 0x9e37_79b9_u32;
    let mut at = 0;
    while at < reply.len() {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        at = (at + 1 + (state % 96) as usize).min(reply.len());
        while !reply.is_char_boundary(at) {
            at += 1;
        }
        cuts.push(at);
    }
    cuts
}

fn check_reply(window: &mut Window2, reply: &str) -> Result<()> {
    window.host(|host, cx| host.probe = probe(cx))?;
    let mut last = String::new();
    for cut in cuts(reply) {
        let display = window.feed(&reply[..cut], true)?;
        if display != last {
            window.same_as_one_view(&display, &format!("cut at {cut}"))?;
            last = display;
        }
    }
    let display = window.feed(reply, false)?;
    let whole = literal::source(reply);
    if display != whole {
        return Err(format!("the ended reply hands the view {display:?}, not {whole:?}").into());
    }
    window.same_as_one_view(&display, "ended")
}

/// The streaming views lay out as one text view at every state.
pub(super) fn check() -> Result<()> {
    let mut window = Window2::open(ThemeMode::Light)?;
    final_cuts(&mut window)?;
    bounded_work(&mut window)?;
    raw_html_is_disabled(&mut window)?;
    for reply in replies::SHORT {
        check_reply(&mut window, reply).map_err(|error| format!("{reply:?}: {error}"))?;
    }
    check_reply(&mut window, &replies::long())?;
    html_is_drawn_as_written(&mut window)?;
    tool_html_is_literal(&mut window)?;
    pictures()?;
    log::info!("markdown stream checks passed");
    Ok(())
}

fn tool_html_is_literal(window: &mut Window2) -> Result<()> {
    let source = "<a title=\"**attribute**\">tool</a> <!-- `comment` --> &#169;\n\n";
    for extra in [0, 160] {
        let written = format!("{source}{}", "next\n".repeat(extra));
        let escaped = literal::source(&written);
        window.host(|host, _| host.tool = Some(written.clone()))?;
        window.frame()?;
        let actual = window.cx.capture_screenshot(window.window.into())?;
        window.host(|host, _| host.tool = Some(escaped.into_owned()))?;
        window.frame()?;
        let expected = window.cx.capture_screenshot(window.window.into())?;
        window.host(|host, _| host.tool = None)?;
        if actual != expected {
            return Err(
                format!("tool Markdown with {extra} added lines changed literal HTML").into(),
            );
        }
    }
    Ok(())
}

fn bounded_work(window: &mut Window2) -> Result<()> {
    let fence = format!("\x60\x60\x60text\n{}", "a".repeat(24 * 1024 - 8));
    let heading = "# Heading with &amp; and several words in it.\n\n";
    for (label, reply, stride) in [
        ("open fence", fence, 48),
        ("headings", heading.repeat(1_000), heading.len()),
    ] {
        window.host(|host, cx| {
            host.probe = probe(cx);
            snapshot_stream::start(cx);
        })?;
        let mut max_layouts = 0;
        let mut layouts = 0;
        for at in (stride..=reply.len()).step_by(stride) {
            window.feed(&reply[..at], true)?;
            let total = window.host(|_, cx| snapshot_stream::work(cx).layouts)?;
            max_layouts = max_layouts.max(total - layouts);
            layouts = total;
        }
        let work = window.host(|_, cx| snapshot_stream::work(cx))?;
        let bytes = reply.len();
        log::info!(
            "{label}: {bytes} source bytes, {work:?}, at most {max_layouts} layout requests per chunk"
        );
        if work.stream_parse > 5 * bytes
            || work.view_input > 9 * bytes
            || work.layout > 20 * bytes
            || max_layouts > 16
        {
            return Err(format!("{label}: repeated work for {bytes} bytes: {work:?}").into());
        }
    }
    Ok(())
}

fn raw_html_is_disabled(window: &mut Window2) -> Result<()> {
    let written = "Before <b>raw tag</b> <!-- raw comment --> after.";
    for raw_html in [false, true] {
        window.host(|host, cx| {
            host.probe = probe(cx);
            host.enable_raw_html = raw_html;
            // The input reaches decoration unescaped so it exercises the guard.
            host.cold = Some(cx.new(|cx| TextViewState::markdown(written, cx)));
        })?;
        window.frames()?;
        let drawn = window.host(|host, cx| {
            host.enable_raw_html = false;
            host.cold
                .take()
                .map(|cold| cold.read(cx).rendered_text().as_str().to_owned())
        })?;
        let literal = drawn.as_deref().map(str::trim_end) == Some(written);
        if literal == raw_html {
            return Err(
                format!("raw HTML override {raw_html} drew {drawn:?} for {written:?}").into(),
            );
        }
    }
    Ok(())
}

fn final_cuts(window: &mut Window2) -> Result<()> {
    for reply in std::iter::once("[x][r&copy;]\n\n> quote\n\n[r&copy;]: /url".to_owned())
        .chain((0..4).map(|n| format!(
            "[label &amp;][r{n}&#169;] and [^n{n}].\n\n> *note*\n\n[r{n}&#169;]: /url-{n}\n\n[^n{n}]: \x60&lt;\x60 **footnote**."
        )))
    {
        window.host(|host, cx| host.probe = probe(cx))?;
        window.host(|host, cx| {
            snapshot_stream::start(cx);
            let display = literal::source(&reply);
            host.cold = Some(cx.new(|cx| TextViewState::markdown(&display, cx)));
        })?;
        window.frames()?;
        let (cold, cold_links) = window.host(|host, cx| {
            let text = host.cold.as_ref().map(|state| state.read(cx).rendered_text().as_str().to_owned());
            host.cold = None;
            (text.unwrap_or_default(), snapshot_stream::links(cx))
        })?;
        if !cold_links.iter().any(|link| link.starts_with('/')) {
            return Err(format!("the cold view drew {cold:?} with {cold_links:?} for {reply:?}").into());
        }
        for cut in 0..=reply.len() {
            if !reply.is_char_boundary(cut) {
                continue;
            }
            window.host(|host, cx| host.probe = probe(cx))?;
            window.feed(&reply[..cut], true)?;
            window.feed(&reply, true)?;
            window.host(|_, cx| snapshot_stream::start(cx))?;
            window.feed(&reply, false)?;
            let (streamed, links) = window.host(|host, cx| {
                (host.probe.rendered(cx), snapshot_stream::links(cx))
            })?;
            if streamed != cold || links != cold_links {
                return Err(format!(
                    "cut {cut} of {reply:?} drew {streamed:?} and {links:?}; cold drew {cold:?} and {cold_links:?}"
                ).into());
            }
        }
    }
    Ok(())
}

/// A tag, a comment or a character reference outside code is drawn
/// character for character, in prose and inside a list, a table cell and
/// a quote; the text Find reads is the same.
fn html_is_drawn_as_written(window: &mut Window2) -> Result<()> {
    for &(reply, written) in &[
        (
            "<script>alert(1)</script> &amp; &lt;b&gt; &#169; <!-- note -->\n\n<details>\n<summary>More</summary>\n\nHidden body.\n</details>\n",
            &[
                "<script>alert(1)</script> &amp; &lt;b&gt; &#169; <!-- note -->",
                "<details> <summary>More</summary>",
                "</details>",
            ][..],
        ),
        (
            "- <b>tag</b> &amp; in a list\n\n| <i>x</i> | &copy; |\n|---|---|\n| <br> | &gt; |\n\n> <em>quoted</em> &amp; <!-- c -->\n",
            &[
                "<b>tag</b> &amp; in a list",
                "<i>x</i> &copy;",
                "<br> &gt;",
                "<em>quoted</em> &amp; <!-- c -->",
            ][..],
        ),
        (
            "<!-- **comment** --> and **ordinary emphasis**\n\n> <a title=\"**quote**\">x</a>\n\n- <i title=\"_list_\">y</i>\n\n| <s title=\"`table`\">z</s> | &copy; |\n| --- | --- |",
            &[
                "<!-- **comment** --> and ordinary emphasis",
                "<a title=\"**quote**\">x</a>",
                "<i title=\"_list_\">y</i>",
                "<s title=\"`table`\">z</s> &copy;",
            ][..],
        ),
    ] {
        window.host(|host, cx| host.probe = probe(cx))?;
        window.feed(reply, false)?;
        let drawn = window.host(|host, cx| host.probe.rendered(cx))?;
        for piece in written {
            if !drawn.contains(piece) {
                return Err(format!("{piece:?} is not drawn as written: {drawn:?}").into());
            }
        }
        let find = crate::markdown::shown::text(reply);
        if find != drawn {
            return Err(format!("Find reads {find:?} where the view draws {drawn:?}").into());
        }
    }
    Ok(())
}

/// Moments of a reply still streaming, and replies holding HTML.
const PICTURES: &[(&str, &str, bool)] = &[
    ("open-strong", "The **recorded seq", true),
    ("open-code-span", "Run `cargo te", true),
    (
        "open-fence",
        "Before.\n\n```rust\nfn main() {\n    let entries = load",
        true,
    ),
    ("closing-fence", "```rust\nlet a = 1;\n``", true),
    (
        "half-link",
        "See [the replay notes](https://example.inv",
        true,
    ),
    ("table-header", "Results:\n\n| Stage | Rows |\n", true),
    (
        "table-one-row",
        "| Stage | Rows |\n|---|---:|\n| Before | 1",
        true,
    ),
    ("list-marker", "Steps:\n\n- First step\n- ", true),
    ("cut-tag", "Use <scri", true),
    (
        "html-tags",
        "<script>alert(1)</script> &amp; &lt;b&gt; &#169; <!-- note -->\n\n<details>\n<summary>More</summary>\n\nHidden **body**.\n</details>\n",
        false,
    ),
    (
        "html-containers",
        "- <b>tag</b> &amp; in a list\n\n| <i>x</i> | &copy; |\n|---|---|\n| <br> | &gt; |\n\n> <em>quoted</em> &amp; <!-- c -->\n",
        false,
    ),
];

fn output() -> Result<PathBuf> {
    let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
    let output = Path::new(&target).join("markdown-stream").join("pictures");
    std::fs::create_dir_all(&output)?;
    Ok(output)
}

fn pictures() -> Result<()> {
    let output = output()?;
    for (label, mode) in [("light", ThemeMode::Light), ("dark", ThemeMode::Dark)] {
        let mut window = Window2::open(mode)?;
        for &(name, text, streaming) in PICTURES {
            window.host(|host, cx| host.probe = probe(cx))?;
            window.feed(text, streaming)?;
            let file = output.join(format!("{name}-{label}.png"));
            window.save(&file)?;
            log::info!("saved {}", file.display());
        }
    }
    Ok(())
}
