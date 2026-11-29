# Architecture

Each section says whether it is **decided** (see `adr/`) or **proposed**. Terms are defined in `../CONTEXT.md`.

## Shape

```
App (GPUI)
   |   commands down, engine events up
Engine
   |-- threads (a tree), each with its thread log
   |-- discovery
   |-- MCP server  <----- harnesses call back into the engine
   |-- drivers
          |-- Claude driver ------ claude        (stream-json over stdio)
          |-- Codex driver ------- codex         (app-server over stdio)
          |-- ACP driver --------- agy acp, and any other ACP harness
          |-- Scripted driver ---- no process; plays a script
```

**Decided:** the engine has no dependency on GPUI and is reached only through commands and engine events (ADR 0005). In the first version it runs inside the app process on its own Tokio runtime (ADR 0007).

## Workspace layout

**Decided:** one Cargo workspace, split only when a part earns it.

| Crate | Package | Holds | May depend on |
|---|---|---|---|
| `crates/events` | `avcode-events` | Commands, thread events, engine events, ids: plain serializable data | `serde` only. No async runtime, no GPUI, no I/O |
| `crates/engine` | `avcode-engine` | Threads, thread logs, discovery, drivers, MCP server, storage | `avcode-events`, Tokio. Never GPUI |
| `crates/app` | `avcode` | The GPUI interface and the `avcode` executable | Both crates above, GPUI |

Dependencies point one way: `app` → `engine` → `events`. Shared dependency versions and lint settings live in the root `Cargo.toml`.

Drivers are modules inside the engine and become their own crates when a second contributor works on one.

## Data flow

**Decided** (ADR 0005, ADR 0007):

```
person acts
   |
App: builds a Command -----------------------------> Engine task
                                                        owns the thread tree, routes by thread id
                                                        |
                                                     Thread task (one per thread)
                                                        owns the thread log and one driver session
                                                        |
                                                     Driver session
                                                        transport:  harness process, lines on stdio
                                                        translator: protocol message -> thread events
                                                        |
App: applies the event  <--- engine event --------- numbered, appended to the thread log, published
     to its copy of the thread, redraws
```

- **Commands are requests.** The app never changes a thread itself. It sends a command and shows what comes back, so what is on screen is always a replay of thread events.
- **The thread log is the truth.** A thread task gives every thread event the next sequence number, appends it to the thread log, and only then publishes it. Opening or resuming a thread replays the log, then continues with live events. The sequence number lets the app detect a gap or a repeat.
- **One writer per thread.** Only a thread's own task touches its log and its driver session. Tasks talk through channels; there are no shared locks around thread state.
- **Engine events** are what travels up: a thread event with its thread id and sequence number, or engine-wide news such as a discovery result or a change in the list of threads.
- **A driver is two parts.** The transport starts the harness and moves lines. The translator is a pure function from one protocol message, plus the state it keeps for the session, to thread events. Translators are tested by replaying recorded sessions with no process and no network.
- **The scripted driver** plays a script of thread events with timing. Tests use it, and the app can run on it so that interface work spends no subscription.
- **The interface is never flooded.** The app takes everything waiting in the channel and redraws once per frame, however many chunks arrived.
- **Everything in `events` can be serialized.** Nothing crosses the boundary that could not cross a socket.

## Drivers

**Decided** (ADR 0002): Claude Code and Codex are driven through their own protocols; ACP is used for harnesses that speak it themselves.

| Harness | How it is started | Protocol |
|---|---|---|
| Claude Code | `claude -p --input-format stream-json --output-format stream-json --include-partial-messages --verbose --permission-prompt-tool stdio` | One JSON object per line; `system/init`, stream events, `assistant`, `user`, `result` |
| Codex | `codex app-server` | JSON-RPC messages, one per line; `initialize`, then threads and turns |
| Antigravity | `agy acp` | ACP version 1 |
| Other ACP harnesses | Their own ACP command | ACP |

The Claude command line is the one pandacode documents; the Codex and Antigravity handshakes were confirmed on 2026-11-29 with `codex` 0.171 and the Antigravity ACP server 1.5.12. All three are subject to change by their owners.

Reference implementations to read: `references/pandacode/src-tauri/src/providers`, `references/zeron/crates/harness`, and for ACP `references/acp-rust-sdk`.

## Thread events

**Proposed:** avcode's own event model follows the shape of ACP session updates, because ACP already names what a chat needs and ACP harnesses then need almost no translation.

| Thread event | Carries |
|---|---|
| Message chunk | A piece of the harness's answer, as markdown text |
| Thought chunk | A piece of the harness's reasoning |
| Tool call, tool call update | Id, title, kind, status, content, affected locations, raw input and output |
| Permission request | The tool call it concerns and the options offered |
| Plan | The harness's list of steps and their state |
| Subagent | Start, progress and end of a native subagent |
| Usage | Token and limit figures the harness reports |
| Turn end | Why the turn stopped |

Tool call kinds: read, edit, delete, move, search, execute, think, fetch, other. Statuses: pending, in progress, completed, failed. Content is text, a diff or terminal output. Permission options are allow once, allow always, reject once, reject always.

Claude Code reports a tool call as a `tool_use` block followed by a `tool_result`, with only a tool name. Its driver derives the title and kind from that name.

## Threads and subagents

**Proposed:** threads are a tree from the first version, even while only one is shown, because adding parents and children later is far harder than starting with them.

- **Native subagents** arrive inside the parent's stream. Claude Code marks them with an `Agent` tool call and `parent_tool_use_id`; Codex with collaboration tool calls and a child thread notification; ACP with a subagent update. The driver routes them to a read-only child timeline.
- **Delegated threads** are started by the engine when a harness calls the delegation tool on the engine's MCP server. Each is a full thread with its own driver, so a parent on one harness can have children on others. A child never gets a wider permission mode than its parent.
- Codex limits its own native subagents per session through a configuration value. pandacode raises it at launch unless the person set it; avcode should do the same after checking the current setting name.

## MCP server

**Proposed:** the engine hosts one MCP server and passes it to every harness session. It first carries the delegation tools, later the browser tools. It listens on localhost and requires a per-session token, so that other local processes cannot start harnesses in the person's name.

## Discovery

**Proposed:**

- Look for harness executables in `PATH` and in the per-user folders their installers use. An app started from the Finder gets a short `PATH`, so the list of known folders is required, not optional.
- Check the login without spending tokens: `claude auth status --json`, `codex login status`, and for ACP harnesses an `initialize` followed by an empty session.
- Show the path and version found. A found executable is not shown as a working connection until its check passes.

## Network

**Decided** (ADR 0006): avcode has no telemetry. This table is the complete list of outbound connections avcode itself opens; anything not in it is a bug.

| Connection | When | What is sent |
|---|---|---|
| Update check and update download | At start; can be switched off in settings | A request to GitHub Releases for the latest release, and the download of its file. No identifier, no usage data. The project runs no server of its own for this |
| Pages in the browser panel (later phase) | When the person or a harness opens a page | Whatever that page load involves |

Harnesses open their own connections to their providers. That traffic, and any telemetry a harness has, belongs to the harness and its settings.

The engine's MCP server and, if the engine becomes a separate process, the link between app and engine listen on localhost only.

## The app

**Decided:** Rust and GPUI (ADR 0001); the chat is drawn by avcode from thread events (ADR 0003).

**Decided:** GPUI comes from crates.io through `gpui-kit` (Apache-2.0), which bundles a pinned snapshot of Zed's GPUI with `gpui-component`. The version is pinned exactly and moved on purpose, in its own change; `Cargo.lock` is committed.

**Proposed:**

- A virtual list for the thread, since threads grow long.
- Streamed markdown: keep the full text of the message being written, re-parse after each chunk, and redraw only the block that changed. Chunks split markup arbitrarily, so half-written bold text and unclosed code fences are the normal case.
- `gpui-component`, which arrives with `gpui-kit`, as the first source of ready parts: markdown view, input, lists.
- Room for a right-hand panel from the start; the browser and child timelines will live there.

## Storage

**Decided:** thread logs and the list of threads are kept in one SQLite file in the person's application data folder. The skeleton keeps logs in memory; storage arrives in phase 1 behind the same interface.

## Open questions

- The exact set of permission modes and how each maps to each harness.
- How git worktrees for delegated threads are created and cleaned up.

## Hard problems to design for

These come from what T3 Code, pandacode and Zeron document about their own work.

- **Protocol drift.** Harness CLIs change weekly. Record real sessions and replay them in tests, since CI cannot use real subscriptions.
- **Process control.** A harness starts its own processes. Stopping a thread must stop the whole tree; a crashed or silent harness must be noticed; output must be bounded.
- **Resume.** History lives both in the harness and in avcode. A resumed harness may replay history; a crash can leave a turn half done.
- **Many streams.** Several threads streaming at once must not starve the interface; pandacode limits each child to one update every 250 ms.
- **Untrusted content.** Text from web pages and tool output can contain instructions aimed at the harness. Mark it as untrusted wherever avcode adds it to a message.
- **Shipping.** Signing and notarization on macOS, updates with rollback.
