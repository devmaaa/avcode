---
status: accepted
---

# Native charts from small fenced descriptions

A harness draws a chart inside its ordinary reply by writing a fenced Markdown block tagged `chart` whose body is one small JSON object carrying data only. The app validates the description against fixed bounds, caches the result per closed fence, and draws the chart with GPUI using the app's own fonts, spacing and theme colours. Unknown fields are ignored; an unsupported kind or an invalid description falls back to the ordinary code block with one quiet line explaining why it was not drawn. Copying a message or a whole thread replaces valid charts with their title and a Markdown data table.

Rules that go with the format:

- **Data only, no styling or code.** The description names a kind (`bar`, `line`, `area`, `pie`, `donut`, `stats`), optional titles and unit, labels and finite numbers (or stat tiles). Series colours come from the active theme in order; URLs and scripts are absent.
- **No new thread event in the first slice.** Because the description travels inside existing message chunks, every driver delivers it, the thread log saves and replays it as plain text, and no wire change is needed. The description shape does not depend on the fenced-block route so a future MCP tool can publish the same payload.
- **Hard bounds enforced at parse time.** At most 16 KiB per block, 12 series, 200 points per series for line and area charts, 40 categories per series for bar charts, 12 slices for pie and donut charts, and 12 tiles for stat rows. Non-finite numbers are refused.
- **Drawn with the pinned library where it is good enough, by hand where it is not.** Bars, lines and areas implement the plot library's `Plot` trait, so hover tracking, the cross band or crosshair, the hover dots and the tooltip come from gpui-component; the marks, axes, grid and labels are painted by avcode so they follow the reply's fonts and a stated layout rule. Pies and donuts use the library's `PieChart`. Stat tiles are plain elements.
- **Layout follows the reply's real width.** The chart asks the layout engine for the column width and derives orientation, label thinning and height from it with pure functions, so a chart and its streaming placeholder have their final height on the first frame.
- **Colour belongs to the theme, judgement to the agent.** Series colours come from a fixed, colour-vision-checked order in light and dark. A stat tile's arrow says which way a value moved; it is coloured only when the description says whether that is good, since a falling build time is good news.
- **No outbound connections.** Charts are laid out and painted entirely offline in GPUI, adding no entry to the network table in `docs/architecture.md` (ADR 0006).

## Considered options

- **Agent-written HTML in a web view** (T3 Code). Offers the widest visual freedom, but looks foreign beside a native GPUI thread, costs the agent hundreds of tokens to write, runs untrusted script, cannot be snapshot-tested through GPUI's headless Metal renderer, and opens a browser egress and lifecycle surface that must be locked down.
- **A full declarative chart grammar such as Vega-Lite.** Expressive, but verbose for models to emit without errors, carries URL-backed data loaders that conflict with offline rendering, and requires either an embedded JavaScript runtime or a large native compiler.
- **An engine MCP tool from day one.** Useful once real harnesses are connected, but requires a new thread event and MCP transport before the visual design is proven. Starting with a fenced block lets the interface and format settle on prepared data without changing `avcode-events`.

## Consequences

- Every chart looks native to the thread in both light and dark themes, renders inside headless snapshots, and stays fast while streaming and scrolling.
- Expressiveness is bounded to the supported kinds. Custom interactive pages cannot be authored by a harness in this slice.
- While a `chart` fence is still open during streaming, the app shows a calm placeholder at an estimated height so raw JSON does not flicker and the thread does not jump when the fence closes.
- Deferred to later phases: an engine MCP tool publishing the same description, telling real harnesses about the `chart` fence (waits for the real-harness step and `docs/provider-policies.md`), more chart kinds, offline Mermaid diagrams, raster image attachments, PNG export, and a sandboxed web view only if a real need for custom HTML pages appears.
