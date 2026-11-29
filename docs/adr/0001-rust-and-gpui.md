---
status: accepted
---

# Rust and GPUI for the app

avcode is written in Rust and its interface in GPUI, because the aim is a native, fast app without a bundled browser engine, and because Zed's agent panel shows that this kind of chat can be built on GPUI. The cost is accepted knowingly: GPUI is pre-1.0 with thin documentation, has no hot reload, and the chat (streamed markdown, selection, diffs) must be built by hand where the web gives it for free.

## Considered options

- **Web interface in Electron or Tauri** (T3 Code, pandacode). Fastest to build and has the largest pool of contributors; rejected for the goal of a native app.
- **Zig with Gooey or nanoui.** Faster builds, but no framework there has carried a large app, the language breaks between versions, and the engine could not borrow from pandacode or Zeron.

## Consequences

Zeron began on GPUI and later replaced its interface with its own framework. The spike in `docs/direction.md` exists to find out early whether avcode would hit the same wall, and ADR 0005 keeps the interface replaceable if it does.
