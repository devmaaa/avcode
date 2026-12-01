# avcode

A native desktop app for controlling coding agents.

avcode finds the coding agents already installed on your machine (Claude Code, Codex, Antigravity), uses the logins they already have, and gives you one place to talk to them, watch them work and run several at once. It is written in Rust with GPUI.

avcode is not a coding agent itself. It has no models and no accounts; it runs the official CLI of each agent and draws its own chat over what that CLI reports.

## Status

Early development. The workspace skeleton exists; no harness is connected yet. The plan and the reasoning behind it are in `docs/`.

## What it aims for

- **Works right after install.** Nothing to configure if your agents are already signed in.
- **Safe for your accounts.** Only the official, unmodified CLIs; your credentials are never read or stored. See [provider policies](docs/provider-policies.md).
- **No telemetry.** avcode sends nothing about you or your usage to anyone. See [the decision](docs/adr/0006-no-telemetry.md).
- **Subagents done well.** See what each one is doing, and mix agents and models under one parent.
- **Native and fast.** No bundled browser engine.

## Documents

- [Direction](docs/direction.md): what the first version contains and what comes later.
- [Architecture](docs/architecture.md): how it is meant to be built.
- [Engineering practices](docs/engineering.md): how the code is shaped and checked.
- [Decisions](docs/adr/): why the main choices were made.
- [Vocabulary](CONTEXT.md): the project's terms.
- [Branding](branding/README.md) includes the logo, typeface and app icons.

## Taking part

- [Contributing](CONTRIBUTING.md): how to propose and submit changes.
- [Code of conduct](CODE_OF_CONDUCT.md).
- [Security](SECURITY.md): how to report a vulnerability privately.

## Licence

[MIT](LICENSE).
