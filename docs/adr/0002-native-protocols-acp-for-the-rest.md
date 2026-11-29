---
status: accepted
---

# Native protocols for Claude Code and Codex, ACP for the rest

avcode drives Claude Code through `claude` stream-json and Codex through `codex app-server`, and uses the Agent Client Protocol only for harnesses that speak it themselves, such as Antigravity. Driving everything through ACP would need the Claude and Codex ACP adapters, which are Node packages; that breaks the goal that avcode works right after install with nothing but the harness CLIs present. T3 Code, pandacode and Zeron all made the same split.

ACP still shapes avcode in a second way: the thread event model follows ACP's session updates, so every driver translates into one ACP-like form.

## Considered options

- **ACP for every harness, with adapters fetched on first run** (Zed's approach). One protocol to implement, but it needs Node and a download before the first message, and harness features arrive only when an adapter exposes them.

## Consequences

Three protocols to keep up with instead of one. For Claude Code, running the person's unmodified binary directly is also the closest fit to Anthropic's terms; see `docs/provider-policies.md`.
