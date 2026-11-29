# References

Other projects' repositories, kept here for reading. They are not part of avcode: everything in this folder except this file is ignored by git, and nothing here is built or run.

Clone each one shallow into the folder named below:

```sh
git clone --depth 1 https://github.com/<repository> references/<folder>
```

## Licence rule

- **MIT, Apache-2.0**: code may be borrowed, keeping the attribution notice. avcode itself is MIT; borrowed Apache-2.0 code keeps its Apache notice on the files it came with. pandacode additionally asks forks to credit it.
- **GPL-3.0**: read to learn the approach, then write our own. No copying and no line-by-line rewriting while avcode is not GPL.

## Products to learn from

| Folder | Repository | Licence | Why |
|---|---|---|---|
| `t3code` | pingdotgg/t3code | MIT | Main product model: its own chat over harness protocols, delegation through an MCP server. Electron and web |
| `pandacode` | aicodeking/pandacode | MIT, with an attribution requirement for forks | Rust core that drives Claude Code and Codex directly; discovery; detailed provider notes in `docs/providers.md` |
| `opencode` | anomalyco/opencode | MIT | A harness and its desktop client; speaks ACP itself |

## Native apps close to avcode

| Folder | Repository | Licence | Why |
|---|---|---|---|
| `zeron` | zeronsh/zeron | MIT | Best model for the engine: separate engine process, one harness trait with native and ACP drivers, its own MCP server. Start with `ARCHITECTURE.md`. Its interface left GPUI for its own framework |
| `t3code-gpui` | ajagekarakshay/t3code-gpui | MIT | A GPUI rewrite of T3 Code over ACP; inactive since October 2026 |
| `waku` | egoist/waku | GPL-3.0 | Read only. A GPUI app for coding agents |
| `matou` | icesword0760/matou | GPL-3.0 | Read only. GPUI with an embedded terminal; runs Antigravity |
| `verde` | JonathanRiche/verde | MIT | The same kind of app written entirely in Zig |
| `gooey` | duanebester/gooey | MIT | A Zig UI framework modelled on GPUI |

## What avcode builds on

| Folder | Repository | Licence | Why |
|---|---|---|---|
| `agent-client-protocol` | agentclientprotocol/agent-client-protocol | Apache-2.0 | The ACP specification and schema; protocol pages in `docs/protocol/v1` |
| `acp-rust-sdk` | agentclientprotocol/rust-sdk | Apache-2.0 | Rust crate for ACP, including the client side |
| `claude-agent-acp` | zed-industries/claude-agent-acp | Apache-2.0 | ACP adapter for Claude Code; a Node package, kept for comparison |
| `codex-acp` | agentclientprotocol/codex-acp | Apache-2.0 | ACP adapter for Codex; a Node package, kept for comparison |
| `gpui-component` | longbridge/gpui-component | Apache-2.0 | Ready GPUI parts: markdown view, input, lists, webview |

## Zed (partial clone)

`zed` is zed-industries/zed with only the needed crates checked out:

```sh
git clone --depth 1 --filter=blob:none --sparse https://github.com/zed-industries/zed references/zed
git -C references/zed sparse-checkout set crates/gpui crates/gpui_macros crates/gpui_platform \
  crates/gpui_macos crates/gpui_shared_string crates/gpui_tokio crates/gpui_util \
  crates/acp_thread crates/acp_tools crates/agent_servers crates/agent_ui crates/agent_settings \
  crates/markdown crates/streaming_diff crates/buffer_diff crates/ui crates/ui_input \
  crates/component crates/theme
```

| Crates | Licence | Why |
|---|---|---|
| `gpui`, `gpui_macros`, `gpui_platform`, `gpui_macos`, `gpui_shared_string`, `gpui_tokio`, `gpui_util` | Apache-2.0 | The framework itself |
| `acp_thread`, `acp_tools`, `agent_servers`, `agent_ui`, `agent_settings`, `markdown`, `streaming_diff`, `buffer_diff`, `ui`, `ui_input`, `component`, `theme` | GPL-3.0-or-later | Read only: how Zed draws a chat with an agent over ACP |

Check a crate's licence in its `Cargo.toml` before borrowing from it.
