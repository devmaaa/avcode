//! Prepared replies that cover every construct the view draws, for the
//! checks that cut them into chunks at every place.

/// Short replies: cut at every character boundary.
pub(crate) const SHORT: &[&str] = &[
    "Plain words, then **strong**, *emphasis*, _under_ and ~~struck~~ text.",
    "Inline `code with *stars*` and a [link](https://example.invalid/a_(b)) here.",
    "An autolink <https://example.invalid/x> and www.example.invalid too.",
    "# Title\n\nA paragraph.\n\n## Section\n\nMore text.\n",
    "Setext title\n===\n\nAnd a paragraph\n---\n",
    "- one\n- two **bold**\n  - nested\n\n1. first\n2. second\n",
    "- [ ] open task\n- [x] done task\n",
    "> A quote with `code`\n> continues\n\nAfter it.",
    "```rust\nfn main() {\n    let a = **b;\n}\n```\n\nAfter the fence.",
    "````text\n```\ninner\n```\n````\n",
    "~~~\ntilde fence\n~~~\n",
    "Para\n\n    indented code\n\nNext.",
    "| a | b |\n|---|:--|\n| 1 | **2** |\n| 3 | [x](https://example.invalid) |\n",
    "Text\n\n---\n\nAfter a rule.",
    "Para one.\n\nPara two\n---\n\nAfter * * *\n\n* * *\n\n# Last",
    "Math $x^2$ inline and\n\n$$\ny = mx + b\n$$\n",
    "A note[^1].\n\n[^1]: The note.\n",
    "See [the ref][r].\n\n[r]: https://example.invalid/ref\n",
    "Line with hard break  \nnext and \\* escaped \\_ marks.",
    "<script>alert(1)</script> &amp; &lt;b&gt; &#169; <!-- note -->",
    "<details>\n<summary>More</summary>\n\nHidden **body**.\n</details>\n",
    "- <b>tag</b> &amp; in a list\n\n| <i>x</i> | &copy; |\n|---|---|\n| <br> | &gt; |\n\n> <em>quoted</em> &amp;",
    "Keeping 👩‍💻 and Café, Arabic العربية, 中文 together.",
    "```chart\n{\"kind\":\"bar\",\"labels\":[\"a\"],\"series\":[{\"name\":\"s\",\"values\":[1]}]}\n```\n",
    "Two *a **b** c* nested and ***both*** and `a``b`.",
];

/// A long reply with several code blocks, cut at a deterministic sample.
pub(crate) fn long() -> String {
    let mut text = String::new();
    for index in 0..12 {
        text.push_str(&format!(
            "### Step {index}\n\nThe **recorded sequence** {index} keeps a [stable](https://example.invalid/{index}) order:\n\n- Retry `entry {index}`\n- Check &amp; compare\n\n| Stage | Rows |\n| --- | ---: |\n| Before | {index}0 |\n\n```rust\nfn replay_{index}(entries: &[Entry]) -> bool {{\n    entries.windows(2).all(|p| p[0].seq < p[1].seq)\n}}\n```\n\n"
        ));
    }
    text
}

/// Prepared long blocks fed to the view in the same 48-byte chunks.
pub(crate) fn long_blocks() -> Vec<(&'static str, String)> {
    let line = "word ".repeat(31);
    let rows =
        |prefix: &str| -> String { (0..148).map(|n| format!("{prefix}{n} {line}\n")).collect() };
    let table: String = (0..148).map(|n| format!("| {n} | {line} |\n")).collect();
    let cell = "word ".repeat((24 * 1024 - 40) / 5);
    let quote_blocks = format!("> {line}{line}\n>\n").repeat(75);
    vec![
        (
            "list",
            (0..150).map(|n| format!("- {n} {line}\n")).collect(),
        ),
        ("table", format!("| a | b |\n|---|---|\n{table}")),
        (
            "quote",
            (0..150).map(|n| format!("> {n} {line}\n")).collect(),
        ),
        ("paragraph", "word ".repeat(24 * 1024 / 5)),
        ("list fence", format!("- item\n\n  ```text\n{}", rows("  "))),
        ("quote fence", format!("> ```text\n{}", rows("> "))),
        (
            "nested list",
            format!("> - item\n>   1. heading\n{}", rows(">      - ")),
        ),
        (
            "long table cell",
            format!("| a | b |\n|---|---|\n| 1 | {cell} |\n"),
        ),
        ("quote child blocks", quote_blocks),
    ]
}
