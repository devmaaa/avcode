//! Find reads the text a message draws from `markdown::shown`; the view
//! draws it with gpui-kit's text view. Over generated documents the two
//! must be the same text, character for character, so Find never counts
//! what is not drawn nor misses what is.

use gpui_kit::base::text::TextViewState;
use gpui_kit::component::ThemeMode;
use gpui_kit::{AppContext as _, Entity, px, size};

use crate::snapshots::{Fixture, Result};

const DOCUMENTS: usize = 2000;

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
    let documents: Vec<String> = (0..DOCUMENTS).map(|_| document(&mut seed)).collect();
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
                    (drawn.source() != given.as_ref() || drawn.as_str() != find)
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
            "Find's text differs from the drawn text in {} of {DOCUMENTS} documents; first:\n{first}",
            differing.len()
        )
        .into());
    }
    log::info!("Find read the drawn text of {DOCUMENTS} generated documents");
    Ok(())
}
