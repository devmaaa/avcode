//! Find reads the text a message draws from `markdown::shown`; the view
//! draws it with gpui-kit's text view. Over generated documents the two
//! must be the same text, character for character, so Find never counts
//! what is not drawn nor misses what is.

use gpui_kit::base::text::{TextView, TextViewState};
use gpui_kit::component::ThemeMode;
use gpui_kit::{AppContext as _, Context, Entity, IntoElement, Render, Window, px, size};

use crate::snapshots::{Fixture, Result};

const DOCUMENTS: usize = 2000;
const EXTRA: &[&str] = &[
    "Costs $5 with *needle* or $10",
    "> - ![needle](asset.png) \t   needle\n>   continuation",
    "[^needle]: A note\n\n    Its **second** paragraph\n\nSee [^needle].",
    "| a | b |\n|---|---|\n| needle |\n| | needle |",
    "before `code ` needle\n\nİstanbul needle and İSTANBUL NEEDLE",
];
const QUERIES: &[&str] = &["needle", "i", "i\u{307}stanbul", "code", " ", "日本語"];

const INLINE: &[&str] = &[
    "plain words",
    "needle",
    "*emphasis*",
    "**strong needle**",
    "~~gone~~",
    "`code`",
    "`` <!-- needle --> ``",
    "``a ` tick``",
    "[label](https://example.test/(part)needle)",
    "[label](<https://example.test/a b> \"title\")",
    "[ref link][ref]",
    "[missing][nowhere]",
    "<https://auto.test/needle>",
    "<span title=\"needle\">tagged</span>",
    "<!-- hidden needle -->",
    "<b>bold</b>",
    "a\\*escaped\\*",
    "&amp; &lt;entity&gt;",
    "two  spaces",
    "tab\there",
    "İstanbul",
    "日本語",
    "emoji 👩\u{200d}💻",
    "$5 and $10",
    "snake_case_word",
    "a < b > c",
    "![alt needle](image.png)",
];

const BLOCKS: &[&str] = &[
    "# Heading with {}",
    "### {}",
    "- {}\n- {}",
    "1. {}\n2. {}",
    "- {}\n  - {}",
    "> {}",
    "> {}\n>\n> {}",
    "```\ncode <!-- kept --> [a](b) {}\n```",
    "~~~text\n{}\n~~~",
    "    indented {}",
    "| a | b |\n|---|---|\n| {} | {} |",
    "---",
    "[ref]: https://example.test/needle",
    "<!-- block needle -->",
    "{}\n{}",
    "{}  \n{}",
    "{} {}",
];

/// A small deterministic generator, so a failure names a document that can
/// be found again.
struct Seed(u64);

impl Seed {
    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let index = usize::try_from(self.0 >> 33).unwrap_or_default() % from.len();
        from[index]
    }
}

fn document(seed: &mut Seed) -> String {
    let blocks = 1 + seed
        .pick(&["0", "1", "2", "3"])
        .parse::<usize>()
        .unwrap_or_default();
    (0..blocks)
        .map(|_| {
            let mut block = seed.pick(BLOCKS).to_owned();
            while let Some(at) = block.find("{}") {
                let inline = seed.pick(INLINE);
                block.replace_range(at..at + 2, inline);
            }
            block
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub(super) fn shown_text_is_drawn_text() -> Result<()> {
    let mut fixture = Fixture::new(
        "markdown-tour",
        0.,
        size(px(670.), px(440.)),
        ThemeMode::Light,
    )?;
    let mut seed = Seed(17);
    let documents: Vec<String> = (0..DOCUMENTS)
        .map(|_| document(&mut seed))
        .chain(EXTRA.iter().map(|source| (*source).to_owned()))
        .collect();
    let states: Vec<Entity<TextViewState>> = fixture.window(|_, cx| {
        documents
            .iter()
            .map(|text| {
                let given = crate::markdown::literal::source(text);
                cx.new(|cx| TextViewState::markdown(&given, cx))
            })
            .collect()
    })?;
    let mut differing = Vec::new();
    for _ in 0..20 {
        fixture.frame()?;
        differing = fixture.window(|_, cx| {
            documents
                .iter()
                .zip(&states)
                .filter_map(|(text, state)| {
                    let drawn = state.read(cx).rendered_text();
                    let find = crate::markdown::shown::text(text);
                    let given = crate::markdown::literal::source(text);
                    (drawn.source() != given.as_ref()
                        || drawn.as_str() != find
                        || different_positions(drawn.as_str(), &find))
                    .then(|| format!("{text:?}\n  view {:?}\n  find {find:?}", drawn.as_str()))
                })
                .collect()
        })?;
        if differing.is_empty() {
            break;
        }
    }
    for other in differing.iter().skip(1).take(4) {
        log::warn!("also differs: {other}");
    }
    if let Some(first) = differing.first() {
        return Err(format!(
            "Find differs in text or occurrence ranges in {} of {} documents; first:\n{first}",
            differing.len(),
            documents.len()
        )
        .into());
    }
    log::info!(
        "Find matched the text and occurrence ranges of {DOCUMENTS} generated documents and {} edge cases",
        EXTRA.len()
    );
    chart_text_is_drawn_text(&mut fixture)
}

fn different_positions(drawn: &str, find: &str) -> bool {
    let mut source_for_byte = Vec::new();
    for (start, character) in drawn.char_indices() {
        let range = start..start + character.len_utf8();
        let bytes = character.to_lowercase().map(char::len_utf8).sum();
        source_for_byte.extend(std::iter::repeat_n(range, bytes));
    }
    let folded = drawn.to_lowercase();
    QUERIES.iter().any(|query| {
        let ranges = folded.match_indices(query).map(|(start, text)| {
            source_for_byte[start].start..source_for_byte[start + text.len() - 1].end
        });
        let mut count = 0;
        for range in ranges {
            if crate::markdown::drawn::nth(find, query, count) != Some(range) {
                return true;
            }
            count += 1;
        }
        crate::markdown::drawn::nth(find, query, count).is_some()
    })
}

struct ChartDocument(Entity<TextViewState>);

impl Render for ChartDocument {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        TextView::new(&self.0).markdown_extensions(crate::chart::extensions(false).raw_html(false))
    }
}

fn chart_text_is_drawn_text(fixture: &mut Fixture) -> Result<()> {
    let chart = concat!(
        "```chart\n",
        r#"{"kind":"stats","title":"A needle","tiles":[{"label":"Needle","value":2}]}"#,
        "\n```\n",
    );
    let rendered = fixture.cx.open_window(size(px(670.), px(440.)), |_, cx| {
        let given = crate::markdown::literal::source(chart);
        let state = cx.new(|cx| TextViewState::markdown(&given, cx));
        cx.new(|_| ChartDocument(state))
    })?;
    for _ in 0..20 {
        fixture.cx.run_until_parked();
        fixture.cx.update_window(rendered.into(), |_, window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        })?;
    }
    fixture.cx.update(|cx| {
        let doc = rendered.root(cx)?;
        let text = doc.read(cx).0.read(cx).rendered_text();
        let find = crate::markdown::shown::text(chart);
        if !text.as_str().contains("A needle")
            || different_positions(text.as_str(), &find)
            || text.as_str() != find
        {
            return Err("Find differs from the chart's rendered text".into());
        }
        Ok(())
    })
}
