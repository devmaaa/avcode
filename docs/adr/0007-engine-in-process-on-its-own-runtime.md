---
status: accepted
---

# The engine runs inside the app process, on its own runtime

In the first version the engine is a library the app links, started on a Tokio runtime with its own threads. The app and the engine exchange only the serializable types of the `events` crate over two channels: commands down, engine events up. One process means one file to sign, notarize and update, no leftover background process after the window closes, and no local socket to secure. Tokio is chosen for the engine because child processes, the MCP server and the ACP SDK all build on it, and because GPUI's executor belongs to the app and must not leak into the engine (ADR 0005).

## Considered options

- **A separate engine process from the start** (Zeron, T3 Code). Threads survive the window closing and a second interface can attach. It adds process supervision, a local protocol, version skew between the two halves and a second signed executable before there is anything to run.
- **The engine on GPUI's executor.** One runtime fewer, but the engine would depend on GPUI.

## Consequences

- Closing the app stops every harness. Threads resume from their saved log on the next start.
- Nothing crosses the boundary that could not cross a socket: no shared memory, no callbacks, no GPUI types. Moving the engine into its own process later replaces the two channels and nothing else.
- The app never blocks on the engine. It sends a command and returns; the result arrives as an engine event.
