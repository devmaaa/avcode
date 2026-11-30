//! Short, readable code blocks for visual testing of both syntax palettes.

use std::time::Duration;

use avcode_engine::{EngineConfig, Script};

pub(super) const SCENES: &[(&str, &str)] = &[
    (
        "syntax-systems",
        r#"### Reading a thread log

```rust
let newest = log.entries().last();
assert_eq!(newest.map(|entry| entry.seq), Some(42));
```

```python
def latest(records):
    return max(records, key=lambda record: record.sequence)
```

```go
for _, entry := range log {
    fmt.Printf("record %d\n", entry.Seq)
}
```

```bash
printf 'Checking record %s\n' "$sequence"
```"#,
    ),
    (
        "syntax-web",
        r#"### Presenting the latest entry

```typescript
type Entry = { seq: number; title: string };
const entry: Entry = { seq: 42, title: "Review" };
```

```javascript
const label = ({ seq }) => `Record ${seq}`;
```

```html
<output class="sequence">Record 42</output>
```

```css
.sequence { font-variant-numeric: tabular-nums; }
```"#,
    ),
    (
        "syntax-formats",
        r#"### Describing the fixture

```json
{ "sequence": 42, "complete": true }
```

```toml
[fixture]
name = "replay"
```

```yaml
fixture:
  steps: [append, replay]
```

```markdown
## Recorded sequence
- Check **the latest entry**.
```"#,
    ),
    (
        "syntax-long",
        r#"A long replay starts with these checks. Scroll the code to read the rest.

```bash
printf '%s\n' 'This replay line is deliberately long and shows how wrapping works near the edge of a narrow thread.'
echo 01
echo 02
echo 03
echo 04
echo 05
echo 06
echo 07
echo 08
echo 09
echo 10
echo 11
echo 12
echo 13
echo 14
echo 15
echo 16
echo 17
echo 18
echo 19
echo 20
echo 21
echo 22
echo 23
echo 24
```"#,
    ),
    (
        "syntax-liquid",
        r#"### Rendering a storefront section in Liquid

```liquid
{%- comment -%}Featured collection section{%- endcomment -%}
{%- liquid
  # Prefer the section heading over the collection title
  assign heading = section.settings.heading | default: collection.title
  assign limit = section.settings.count | default: 4
-%}
<section class="featured {{ section.settings.scheme }}">
  {%- if heading != blank -%}
    <h2 class="featured__title">{{ heading | escape }}</h2>
  {%- endif -%}
  {%- for product in collection.products limit: limit -%}
    {% render 'product-card', product: product, show_vendor: true %}
  {%- endfor -%}
  {% raw %}<template>{{ raw_placeholder }}</template>{% endraw %}
</section>

{% style %}
  .featured { padding: 16px; gap: {{ section.settings.gap }}px; }
{% endstyle %}

{% schema %}
{
  "name": "Featured collection",
  "settings": [
    { "type": "range", "id": "count", "min": 2, "max": 12, "default": 4 },
    { "type": "checkbox", "id": "show_vendor", "default": false }
  ]
}
{% endschema %}
```"#,
    ),
];

pub(super) fn config(name: &str) -> Option<EngineConfig> {
    let (_, text) = SCENES.iter().find(|&&(scene, _)| scene == name)?;
    Some(EngineConfig::default().script(
        name,
        Script::new().stream_message(Duration::ZERO, text, &[1, 4, 2, 5]),
    ))
}
