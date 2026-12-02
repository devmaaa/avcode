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
8. **Costs the person as few tokens as possible.** This comes first when two goals pull apart. What avcode adds to a harness's context (tool definitions, tool results, wake messages) is small, bounded, kept stable so the provider's prompt cache survives, and held to a budget that a test enforces. Where avcode asks a model for something on the person's behalf (a thread title, a commit message, a pull request text, continuing an interrupted turn), the person can see it and switch it off, it runs on the cheapest model that does it well with a capped input, and it is never repeated. No retry repeats work that already ran.
9. **Light on the machine.** Memory, processor time and wake-ups are budgets checked like tests: bounded per thread and in total, nothing that grows with the length of a session, no work while idle.

## Phases

Each phase ships before the next one starts. A feature that belongs to a later phase waits for it.

One exception, decided by the owner on 2026-11-30: the first two parts of phase 2, child timelines and delegated threads, plus native charts on prepared data (ADR 0009), are built now, on the scripted driver and the replay harness, before step 3 of phase 1. The bar for the conversation, the thread list and orchestration is the level of T3 Code, pandacode and Zeron or better, and all of it can be built and judged on prepared data. Running against real harnesses stays the last step.

### Phase 0: skeleton (done)

The workspace from `architecture.md`, with a command travelling from the app to the engine and thread events coming back from the scripted driver into a window. It proved the boundary before any harness was involved.

### Phase 1: first version

- macOS only.
- Three harnesses: Claude Code, Codex, Antigravity.
- Discovery and a signed-in check for each.
- One thread at a time on screen: streamed markdown, tool call cards, permission requests, permission modes.
- Choosing the model and the reasoning level of a thread, from what each harness reports about itself (approved by the owner with the design of the harness and model shelf on 2026-11-30).
- Mentioning a file or folder with `@` in the composer (asked by the owner on 2026-12-02). Its cost does not depend on the length of the session, and typing never waits for it.
- Threads are saved and resumed.

It is built in this order, and no step needs a subscription until the last:

1. **The interface, on the scripted driver.** Scripts cover every kind of thread event, so the whole conversation view is built and judged on prepared data.
2. **The drivers, on recorded sessions.** Each translator is tested against recorded protocol messages, and each transport against a replay harness.
3. **Real harnesses.** Only when the interface and the drivers are in place is avcode run against the harnesses themselves, one at a time: Codex first, then Claude Code, Antigravity last (decided by the owner on 2026-12-02). The next harness is added only after the previous one has been used for real work and tested on its edge cases. A harness that is not connected yet is never started in any form.

Step 1 also had to answer four questions about GPUI, since the stack is the riskiest choice (ADR 0001). Measured on scripted data, off screen, on an M4 Pro:

| Question | Answer |
|---|---|
| Does a long streamed answer with several code blocks render without flicker or stalls? | Yes, with little room to spare. About 2,100 chunks in under two seconds, with code highlighted as it streams, cost 11.6 ms of frame time at the 95th percentile and 15.5 ms at worst, against a budget of 16 ms |
| Does a thread of a thousand messages scroll smoothly? | Yes. 3.7 ms at the 95th percentile, 4.2 ms at worst; the list draws only the rows on screen |
| Is selecting and copying text acceptable as GPUI gives it? | Partly. Selection works inside an answer and across the rows on screen. It does not reach rows that are scrolled out of view, so the app has its own commands to copy a message or a whole thread as markdown |
| How long does one interface change take from saving the file to seeing it? | About four seconds |

Not yet judged by a person on a real display: how the motion looks, and the system clipboard.

### Phase 2: subagents

- Native subagents shown as child timelines. (Started, on prepared data.)
- Delegated threads on prepared data. The engine handles launch permissions, cross-harness target selection, limits, cancellation, waiting, wakes and restart recovery.
- Connect the delegation service to the harness drivers through the local MCP transport in ADR 0010. Replay coverage uses prepared children. Confirm real-harness registration and installed target selection after the phase 1 gate.

### Later, in this order

- Rich output follow-ons: telling real harnesses about the `chart` fence (waits for step 3 and `docs/provider-policies.md` since it touches how a harness is launched), an engine MCP tool publishing the same chart description, additional chart kinds, offline Mermaid diagrams, raster image attachments, PNG export, and a sandboxed web view only if real demand for custom HTML pages appears.
- Text a model writes for the person: thread titles (the harness's own title where it reports one, a model call only where it does not), commit messages and pull request texts on request, and continuing interrupted turns after a restart. Each waits for step 3, a decision record on how the harness is run for it (`provider-policies.md`), and a measured token cost (principle 8).
- Browser panel for the person, then browser tools for harnesses.
- Windows and Linux.
- More harnesses through the generic ACP driver.
- ZCode as a fourth harness. It offers its own app-server protocol on stdio and no ACP, so it needs a driver of its own, a sign-in check that reads no credentials, and Z.ai's position on third-party hosts. Until then a Z.ai coding plan is reached the way Z.ai documents: the person configures their own Claude Code for it, and avcode shows the provider and model that harness reports.
- Isolation of delegated children in git worktrees.
- Remote access to delegation tools, subject to a separate decision.
- Shopify integration as a visible strength: one-switch Shopify MCP for every harness, theme and app preview in the browser panel, Liquid highlighting.

## Not planned for now

Mobile clients, remote and cloud execution, voice input, automatic switching between accounts, a plugin system. Automatic account switching is excluded on purpose. See `provider-policies.md`.

## Open decisions

- Whether Antigravity on a subscription login ships enabled by default.
