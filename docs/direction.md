# Direction

## What avcode is

A desktop app for controlling coding agents. A person installs avcode, and it finds the harnesses already on the machine (Claude Code, Codex, Antigravity), uses the logins those harnesses already have, and gives one place to talk to them, watch them work and run several at once.

avcode is not a harness. It has no agent loop, no models and no accounts of its own.

## Principles

1. **Works right after install.** Discovery finds installed, signed-in harnesses. Nothing beyond the harness CLIs themselves is required on the machine.
2. **Account safety.** avcode stays inside each provider's written terms, the way T3 Code and pandacode do. Details: `provider-policies.md`.
3. **Its own chat.** avcode draws the conversation from thread events rather than embedding a harness's terminal interface.
4. **Subagents are first class.** Native subagents are shown clearly; delegated threads can mix harnesses and models under one parent.
5. **Native and fast.** Rust and GPUI, no bundled browser engine.
6. **No telemetry.** avcode sends nothing about the person or their usage to anyone. Code and prompts go straight from the machine to the provider.
7. **Open.** MIT licence, decisions written down in the open.

## Phases

Each phase ships before the next one starts. A feature that belongs to a later phase waits for it.

### Phase 0: skeleton and spike

First the skeleton: the workspace from `architecture.md`, with a command travelling from the app to the engine and thread events coming back from the scripted driver into a window. It proves the boundary before any harness is involved.

Then the spike, built on the skeleton: one harness (Claude Code, driven directly) and one streamed answer. Its purpose is to decide whether GPUI is workable for this app before the first version is built. Spike code that turns out well stays; the rest is rewritten.

It must answer four questions:

- Does a long streamed answer with several code blocks render without flicker or stalls?
- Does a thread of a thousand messages scroll smoothly?
- Is selecting and copying text acceptable as GPUI gives it?
- How long does one interface change take from saving the file to seeing it?

### Phase 1: first version

- macOS only.
- Three harnesses: Claude Code, Codex, Antigravity.
- Discovery and a signed-in check for each.
- One thread at a time on screen: streamed markdown, tool call cards, permission requests, permission modes.
- Threads are saved and resumed.

### Phase 2: subagents

- Native subagents shown as child timelines.
- Delegated threads through the engine's MCP server, with any harness and model per child.
- Isolation of children in git worktrees.

### Later, in this order

- Browser panel for the person, then browser tools for harnesses.
- Windows and Linux.
- More harnesses through the generic ACP driver.
- Shopify integration as a visible strength: one-switch Shopify MCP for every harness, theme and app preview in the browser panel, Liquid highlighting.

## Not planned for now

Mobile clients, remote and cloud execution, voice input, automatic switching between accounts, a plugin system. Automatic account switching is excluded on purpose; see `provider-policies.md`.

## Open decisions

- Whether Antigravity on a subscription login ships enabled by default.