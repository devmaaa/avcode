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
use crate::markdown::snapshot_stream::{Probe, probe};
use crate::markdown::stream_replies as replies;
use crate::theme;

const WIDTH: f32 = 560.;

struct Host {
    probe: Probe,
    cold: Option<Entity<TextViewState>>,
}

impl Render for Host {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let background = cx.theme().background;
        let streamed = self.probe.draw(cx);
        let cold = self.cold.as_ref().map(|state| self.probe.cold(state, cx));
        div().size_full().bg(background).p(px(16.)).child(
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
            cx.new(|_| Host { probe, cold: None })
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
    for reply in replies::SHORT {
        check_reply(&mut window, reply).map_err(|error| format!("{reply:?}: {error}"))?;
    }
    check_reply(&mut window, &replies::long())?;
    html_is_drawn_as_written(&mut window)?;
    pictures()?;
    log::info!("markdown stream checks passed");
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
