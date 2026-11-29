# Provider policies

What each provider's own pages say about a third-party app driving its harness with the person's subscription login. Checked on 2026-11-29. These pages changed several times during 2026: re-read the sources before each release and update this file.

This is a reading of public pages, not legal advice.

## Rules avcode follows

1. Launch only the unmodified official CLI that the person installed.
2. Leave login to that CLI. avcode shows no login screen of its own and never reads, stores or forwards credentials or tokens.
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

Sources: [legal and compliance](https://code.claude.com/docs/en/legal-and-compliance), [Agent SDK with your Claude plan](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan), [Agent SDK overview](https://code.claude.com/docs/en/agent-sdk/overview).

## Google: Antigravity

- Terms, clause 6: "Using third party software, tools, or services to access the Service (e.g. using OpenClaw with Antigravity OAuth) is a breach of this Agreement."
- FAQ: "Wrapping `agy` inside third-party coding agents or applications, or automating account rotation, is not supported under consumer plans."
- FAQ: "we recommend using a Gemini Enterprise or Google AI Studio API key."
- The ACP page describes `agy acp` as the way to "Use Antigravity CLI as the coding agent inside your editor" and names Zed, JetBrains IDEs, Android Studio and Xcode. It publishes no list of approved clients and says nothing about other apps.

Consequence: this is the one harness where a subscription login carries real risk of suspension. avcode uses the official `agy acp` and nothing else, as T3 Code and pandacode do, which gives avcode's users the same exposure as theirs. Whether this ships enabled by default is an open decision in `direction.md`.

Sources: [FAQ](https://antigravity.google/docs/faq), [terms](https://antigravity.google/terms), [ACP page](https://antigravity.google/docs/cli/acp/).

## OpenAI: Codex

- `codex app-server` is the documented interface for building clients.
- The documentation asks clients to identify themselves through `clientInfo.name`, and asks integrations meant for enterprise use to contact OpenAI to be added to a known clients list.
- No rule about blocking accounts for third-party clients was found.

Consequence: lowest risk of the three. Contacting OpenAI about the known clients list is worth doing before a public release.

Source: [Codex app-server](https://developers.openai.com/codex/app-server). The page was read only in part; the two points above are paraphrased, not quoted.
