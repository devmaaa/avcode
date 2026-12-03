# Provider policies

What each provider's own pages say about a third-party app driving its harness with the person's subscription login. Checked on 2026-11-29. These pages changed several times during 2026: re-read the sources before each release and update this file.

This is a reading of public pages, not legal advice.

## Rules avcode follows

1. Launch only the unmodified official CLI that the person installed.
2. Leave login to that CLI. avcode shows no login screen of its own and never reads, stores or forwards credentials or tokens. It learns whether a harness is signed in only by running that harness's own status command, never by opening its credential or settings files or the keychain.
3. Identify as `avcode` wherever a protocol asks for a client name. Never present as another client.
4. No automatic switching or pooling of accounts.
5. Offer an API key route beside every subscription login.

T3 Code states in its FAQ that it stays within the terms of each harness and deliberately has no automatic multi-account switcher. avcode takes the same position.

## Anthropic: Claude Code

- "Anthropic does not permit third-party developers to offer Claude.ai login into their own applications, or to route requests through Free, Pro, Max, or Ultra plan credentials on behalf of their users."
- "developers may not collect, store, or intermediate Claude.ai credentials or session tokens"
- The same page says this does not "prevent an end user from signing in to the unmodified Claude Code binary with their own Claude subscription."
- Usage: "Claude Agent SDK, `claude -p`, and third-party app usage still draw from your subscription limits." A change announced for June 15, 2026, which would have moved this usage to a separate monthly credit, was paused. If it returns, it affects which allowance is spent, not whether accounts are blocked.

Consequence: running the person's own `claude` binary directly is the closest fit to the wording. This is one reason avcode does not go through an SDK or an ACP adapter for Claude Code.

Before Claude Code is connected, decide whether to preserve an inherited
`AWS_PROFILE` for Bedrock. Without it, the harness can choose a different AWS
profile from the terminal, with charges going to a different account.

Sources: [legal and compliance](https://code.claude.com/docs/en/legal-and-compliance), [Agent SDK with your Claude plan](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan), [Agent SDK overview](https://code.claude.com/docs/en/agent-sdk/overview).

## Google: Antigravity

- Terms, clause 6: "Using third party software, tools, or services to access the Service (e.g. using OpenClaw with Antigravity OAuth) is a breach of this Agreement."
- FAQ: "Wrapping `agy` inside third-party coding agents or applications, or automating account rotation, is not supported under consumer plans."
- FAQ: "we recommend using a Gemini Enterprise or Google AI Studio API key."
- The ACP page describes `agy acp` as the way to "Use Antigravity CLI as the coding agent inside your editor" and names Zed, JetBrains IDEs, Android Studio and Xcode. It publishes no list of approved clients and says nothing about other apps.

Consequence: this is the one harness where a subscription login carries real risk of suspension. avcode uses the official `agy acp` and nothing else, as T3 Code and pandacode do, which gives avcode's users the same exposure as theirs. Whether this ships enabled by default is an open decision in `direction.md`.

Sources: [FAQ](https://antigravity.google/docs/faq), [terms](https://antigravity.google/terms), [ACP page](https://antigravity.google/docs/cli/acp/).

## OpenAI: Codex

Checked on 2026-12-02.

- `codex app-server` is the documented interface for building clients.
- The documentation asks clients to identify themselves through `clientInfo.name`. Integrations meant for enterprise use are asked to contact OpenAI about inclusion on the known clients list.
- OpenAI says local or open-source applications using app-server authentication may continue and recommends migrating to Sign in with ChatGPT. The app-server authentication route has never been permitted for commercial or hosted services. OpenAI documents Sign in with ChatGPT for those uses.

Sources: [Codex app-server](https://learn.chatgpt.com/docs/app-server), [app-server authentication](https://learn.chatgpt.com/docs/app-server#auth-endpoints), [Sign in with ChatGPT](https://developers.openai.com/siwc).

## Local delegation tools (2026-11-30)

- Claude Code receives an additive stdio server through `--mcp-config` and an avcode-owned temporary file. Its four qualified tool names go in `--allowedTools` so the engine can answer them in Read only. Recheck the CLI flags, managed MCP settings and the permissions documentation before release. [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference), [Claude Code MCP configuration](https://code.claude.com/docs/en/mcp), [Claude Code permissions](https://code.claude.com/docs/en/permissions)
- Codex receives one named `mcp_servers.<name>` override on `thread/start` and `thread/resume`. Recheck the app-server protocol and the stdio configuration and approval fields before release. [Codex app-server](https://developers.openai.com/codex/app-server), [Codex MCP configuration](https://developers.openai.com/codex/mcp)
- Antigravity receives one stdio server declaration in ACP session setup and reopening. Recheck the ACP session setup contract, Antigravity ACP documentation, FAQ and terms before release. [ACP session setup](https://agentclientprotocol.com/protocol/v1/session-setup), [Antigravity ACP](https://antigravity.google/docs/cli/acp/), [FAQ](https://antigravity.google/docs/faq), [Terms](https://antigravity.google/terms)

avcode leaves the person's configuration and servers alone, identifies itself as avcode and leaves provider credentials and login with the official CLI. The bridge gets a path to a private file containing a one-use capability. The engine also checks that the bridge belongs to that driver session's harness process tree. [ADR 0010](adr/0010-local-delegation-tool-server.md)

## Model and reasoning level (2026-11-30)

avcode passes a chosen model and reasoning level per process or per session, through each harness's own protocol, and never edits the person's configuration files. The launch command line is unchanged.

- Claude Code: the `set_model` and `apply_flag_settings` control requests on the running stream-json process, as the Agent SDK's `setModel` and flag settings use them. The models come from the `initialize` reply. Recheck the Agent SDK documentation and the CLI reference before release. [Agent SDK overview](https://code.claude.com/docs/en/agent-sdk/overview), [Claude Code model configuration](https://code.claude.com/docs/en/model-config)
- Codex: `model` and `effort` on `turn/start`; the models come from `model/list`. [Codex app-server](https://developers.openai.com/codex/app-server)
- Antigravity: `session/set_config_option` for the session's `model` and `thought_level` options. [ACP session config options](https://agentclientprotocol.com/protocol/v1/session-config-options), [Antigravity ACP](https://antigravity.google/docs/cli/acp/)

avcode records a refused choice. Codex can reject a request or report a failed or rerouted turn. Which models an account may use stays with the harness and the provider. Codex behavior rechecked on 2026-12-02. [Codex app-server API](https://learn.chatgpt.com/docs/app-server#api-overview)
