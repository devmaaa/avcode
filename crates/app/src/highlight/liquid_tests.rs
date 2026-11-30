use std::time::Instant;

use gpui_kit::base::text::CodeBlock;
use gpui_kit::component::highlighter::HighlightTheme;

use super::liquid::{self, EmbeddedLang, TokenKind};
use super::{CodeColors, is_liquid, style_block, style_language};

const REALISTIC_SECTION: &str = r#"{%- comment -%}
  Featured collection section for the storefront.
  {% comment %}Nested comment stays commented.{% endcomment %}
{%- endcomment -%}
{%- liquid
  # Pick the heading or fall back to the collection title
  assign heading = section.settings.heading | default: collection.title
  assign limit = section.settings.products_to_show | default: 4
-%}
{% # Inline comment about the wrapper %}
<section class="featured {{ section.settings.color_scheme }}" id="section-{{ section.id }}">
  {%- if heading != blank -%}
    <h2 class="featured__heading">{{ heading | escape }}</h2>
  {%- endif -%}
  <ul class="featured__grid">
    {%- for item in collection.products limit: limit offset: 0 reversed -%}
      <li data-available="{{ item.available }}">
        {% render 'product-card', product: item, show_vendor: true %}
        <span>{{ item.price | money_with_currency }}</span>
      </li>
    {%- endfor -%}
  </ul>
  {% raw %}
    <template>{{ raw_placeholder }} {% if ignored %}{% endif %}</template>
  {% endraw %}
</section>

{% style %}
  #section-{{ section.id }} {
    padding-top: {{ section.settings.padding_top }}px;
  }
{% endstyle %}

{% stylesheet %}
  .featured__grid { display: grid; gap: 16px; }
{% endstylesheet %}

{% javascript %}
  const cards = document.querySelectorAll('.featured__grid li');
{% endjavascript %}

{% schema %}
{
  "name": "Featured collection",
  "settings": [
    {
      "type": "text",
      "id": "heading",
      "default": "Featured — €20"
    },
    {
      "type": "range",
      "id": "products_to_show",
      "min": 2,
      "max": 12,
      "default": 4
    },
    {
      "type": "checkbox",
      "id": "show_vendor",
      "default": false
    }
  ]
}
{% endschema %}
"#;

fn token_kind_for(source: &str, needle: &str) -> Option<TokenKind> {
    let offset = source.find(needle)?;
    let scan = liquid::scan(source);
    scan.tokens
        .iter()
        .find(|token| token.range.start <= offset && offset < token.range.end)
        .map(|token| token.kind)
}

fn has_color_at(
    source: &str,
    needle: &str,
    runs: &[(std::ops::Range<usize>, gpui_kit::HighlightStyle)],
) -> bool {
    let Some(offset) = source.find(needle) else {
        return false;
    };
    runs.iter()
        .any(|(range, style)| range.start <= offset && offset < range.end && style.color.is_some())
}

#[test]
fn liquid_tokens_cover_tags_outputs_filters_comments_raw_and_blocks() {
    let scan = liquid::scan(REALISTIC_SECTION);
    let expected = [
        ("{%-", Some(TokenKind::Delimiter)),
        ("Nested comment", Some(TokenKind::Comment)),
        ("# Pick the heading", Some(TokenKind::Comment)),
        ("# Inline comment", Some(TokenKind::Comment)),
        ("assign", Some(TokenKind::Keyword)),
        ("default", Some(TokenKind::Filter)),
        ("escape", Some(TokenKind::Filter)),
        ("money_with_currency", Some(TokenKind::Filter)),
        ("blank", Some(TokenKind::Constant)),
        ("true", Some(TokenKind::Boolean)),
        ("'product-card'", Some(TokenKind::String)),
        ("limit:", Some(TokenKind::Attribute)),
        ("reversed", Some(TokenKind::Keyword)),
        // Inside `{% raw %}`, Liquid-looking markers must not be tokenized as Liquid.
        ("raw_placeholder", None),
        ("ignored", None),
    ];
    for (needle, kind) in expected {
        assert_eq!(token_kind_for(REALISTIC_SECTION, needle), kind, "{needle}");
    }

    let embedded_langs: Vec<EmbeddedLang> = scan.embedded.iter().map(|block| block.lang).collect();
    assert_eq!(
        embedded_langs,
        vec![
            EmbeddedLang::CssWithLiquid,
            EmbeddedLang::Css,
            EmbeddedLang::JavaScript,
            EmbeddedLang::Json,
        ]
    );
}

#[test]
fn liquid_section_highlights_liquid_html_css_js_and_json_in_both_themes() {
    CodeColors::prepare();
    let block = CodeBlock::from_code(REALISTIC_SECTION, Some("liquid"));
    for theme in [
        HighlightTheme::default_light(),
        HighlightTheme::default_dark(),
    ] {
        let runs = style_block(&block, &theme);
        assert!(
            has_color_at(REALISTIC_SECTION, "assign", &runs),
            "Liquid keyword"
        );
        assert!(
            has_color_at(REALISTIC_SECTION, "escape", &runs),
            "Liquid filter"
        );
        assert!(
            has_color_at(REALISTIC_SECTION, "'product-card'", &runs),
            "Liquid string"
        );
        assert!(
            has_color_at(REALISTIC_SECTION, "section", &runs),
            "HTML tag"
        );
        assert!(
            has_color_at(REALISTIC_SECTION, "featured__heading", &runs),
            "HTML attribute string"
        );
        assert!(
            has_color_at(REALISTIC_SECTION, "display", &runs),
            "embedded CSS property"
        );
        assert!(
            has_color_at(REALISTIC_SECTION, "const", &runs),
            "embedded JS keyword"
        );
        assert!(
            has_color_at(REALISTIC_SECTION, "\"Featured collection\"", &runs),
            "schema JSON string"
        );
        assert!(
            has_color_at(REALISTIC_SECTION, "false", &runs),
            "schema JSON boolean"
        );
    }
}

#[test]
fn html_style_and_script_tags_highlight_alongside_liquid() {
    CodeColors::prepare();
    let source = r#"<div class="hero">
  <style>
    .hero { color: {{ section.settings.color }}; padding: 12px; }
  </style>
  <script>
    const enabled = true;
    const title = {{ section.settings.title | json }};
  </script>
</div>"#;
    let theme = HighlightTheme::default_dark();
    let runs = style_language("liquid", source, &theme);
    assert!(has_color_at(source, "div", &runs));
    assert!(has_color_at(source, "padding", &runs));
    assert!(has_color_at(source, "const", &runs));
    assert!(has_color_at(source, "true", &runs));
    assert!(has_color_at(source, "json", &runs));
}

#[test]
fn whitespace_control_ranges_and_doc_comments_highlight() {
    let source = "{%- doc -%}Renders a card{%- enddoc -%}{{- (1..5) | first -}}";
    assert_eq!(
        token_kind_for(source, "Renders a card"),
        Some(TokenKind::DocComment)
    );
    assert_eq!(token_kind_for(source, "{{-"), Some(TokenKind::Delimiter));
    assert_eq!(token_kind_for(source, "-}}"), Some(TokenKind::Delimiter));
    assert_eq!(token_kind_for(source, "1"), Some(TokenKind::Number));
    assert_eq!(token_kind_for(source, ".."), Some(TokenKind::Operator));
    assert_eq!(token_kind_for(source, "5"), Some(TokenKind::Number));
    assert_eq!(token_kind_for(source, "first"), Some(TokenKind::Filter));

    let tight = "{%-comment-%}tight comment{%-endcomment-%}{{-value-}}";
    assert_eq!(token_kind_for(tight, "comment"), Some(TokenKind::Keyword));
    assert_eq!(
        token_kind_for(tight, "tight comment"),
        Some(TokenKind::Comment)
    );
    assert_eq!(
        token_kind_for(tight, "endcomment"),
        Some(TokenKind::Keyword)
    );
    assert_eq!(token_kind_for(tight, "value"), Some(TokenKind::Variable));
    assert_eq!(token_kind_for(tight, "-}}"), Some(TokenKind::Delimiter));
}

#[test]
fn brackets_numbers_capture_form_and_liquid_inner_comments_tokenize() {
    let source = concat!(
        "{% capture badge %}{{ settings['accent'] }} {{ -3.14 }}{% endcapture %}\n",
        "{% form 'product', product, id: form_id %}{% endform %}\n",
        "{% paginate collection.products by 24 %}{% endpaginate %}\n",
        "{% #\n  multiline inline comment\n%}\n",
        "{% liquid\n  comment\n    inside liquid block\n  endcomment\n  echo 'done'\n%}\n",
    );
    assert_eq!(token_kind_for(source, "'accent'"), Some(TokenKind::String));
    assert_eq!(token_kind_for(source, "-3.14"), Some(TokenKind::Number));
    assert_eq!(token_kind_for(source, "capture"), Some(TokenKind::Keyword));
    assert_eq!(token_kind_for(source, "form"), Some(TokenKind::Keyword));
    assert_eq!(token_kind_for(source, "id:"), Some(TokenKind::Attribute));
    assert_eq!(token_kind_for(source, "paginate"), Some(TokenKind::Keyword));
    assert_eq!(token_kind_for(source, "24"), Some(TokenKind::Number));
    assert_eq!(
        token_kind_for(source, "multiline inline comment"),
        Some(TokenKind::Comment)
    );
    assert_eq!(
        token_kind_for(source, "inside liquid block"),
        Some(TokenKind::Comment)
    );
    assert_eq!(token_kind_for(source, "'done'"), Some(TokenKind::String));

    let tricky = "{{}}{{--}}{{%-%}}{%-%}{{ \"{{ inside }}\" }}{% assign s = '{% tag %}' %}";
    let scan = liquid::scan(tricky);
    assert_eq!(
        token_kind_for(tricky, "\"{{ inside }}\""),
        Some(TokenKind::String)
    );
    assert_eq!(
        token_kind_for(tricky, "'{% tag %}'"),
        Some(TokenKind::String)
    );
    assert!(!scan.tokens.is_empty());
}

#[test]
fn incomplete_streaming_prefixes_never_panic_and_stay_valid_and_fast() {
    CodeColors::prepare();
    let sample = concat!(
        "{%- comment -%}日本語コメント{%- endcomment -%}\n",
        "{%- liquid\n  # café note\n  assign label = 'hello — world' | upcase\n-%}\n",
        "<h2 class=\"title {{ section.id }}\">{{ label | escape }}</h2>\n",
        "{% raw %}{{ ignored }}{% endraw %}\n",
        "{% style %}.a { gap: {{ 8 }}px; }{% endstyle %}\n",
        "{% schema %}{\"name\": \"Hero €\"}{% endschema %}\n",
    );
    let theme = HighlightTheme::default_light();
    let started = Instant::now();
    for (idx, _) in sample
        .char_indices()
        .chain(std::iter::once((sample.len(), '\0')))
    {
        let prefix = &sample[..idx];
        let runs = style_language("liquid", prefix, &theme);
        let mut last_end = 0;
        for (range, _) in runs {
            assert!(
                range.start < range.end,
                "empty range at prefix {idx}: {range:?}"
            );
            assert!(
                range.end <= prefix.len(),
                "out of bounds at prefix {idx}: {range:?}"
            );
            assert!(
                range.start >= last_end,
                "overlapping/unsorted at prefix {idx}: {range:?}"
            );
            assert!(
                prefix.is_char_boundary(range.start),
                "start off char boundary at {idx}"
            );
            assert!(
                prefix.is_char_boundary(range.end),
                "end off char boundary at {idx}"
            );
            last_end = range.end;
        }
    }
    assert!(
        started.elapsed().as_secs() < 5,
        "highlighting every byte prefix took {:?}",
        started.elapsed()
    );
}

#[test]
fn language_detection_and_background_thread_diff_highlighting_work() {
    assert!(is_liquid("liquid"));
    assert!(is_liquid("Liquid"));
    assert!(is_liquid("LIQUID"));
    assert!(!is_liquid("html"));

    let source =
        "<p>{{ product.title | escape }}</p>\n{% schema %}{\"name\": \"Card\"}{% endschema %}";
    let theme = HighlightTheme::default_dark();
    let runs = std::thread::spawn(move || style_language("LIQUID", source, &theme))
        .join()
        .expect("worker thread should not panic");
    assert!(has_color_at(source, "escape", &runs));
    assert!(has_color_at(source, "\"Card\"", &runs));
}
