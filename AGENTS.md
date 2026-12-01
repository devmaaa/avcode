# AGENTS.md

avcode is a desktop app for controlling coding agents. It runs the Claude Code, Codex and Antigravity CLIs a person already installed and signed in to, and draws its own chat over their event streams. Rust + GPUI, open source.

Status: phase 1 in `docs/direction.md`, steps 1 and 2 (the interface on the scripted driver, the drivers on recorded sessions), plus the start of phase 2 on prepared data: child timelines and delegated threads. Until step 3, never start a real harness (`claude`, `codex`, `agy`), from code, tests or the shell.

## Vocabulary

Use the terms in `CONTEXT.md` in code, docs and commit messages. When a discussion settles a new term, add it there in the same change.

## Rules

- **Account safety first.** avcode launches the unmodified official CLI of each harness and leaves login to that CLI. It names itself `avcode` to every harness. It never reads, stores or forwards credentials, never imitates another client, and never rotates accounts. Read `docs/provider-policies.md` before changing how a harness is found, launched, signed in or identified.
- **No telemetry.** avcode sends no usage data, crash reports or identifiers anywhere and creates no install id. Logs and crash reports stay in local files. Every outbound connection avcode itself opens is listed in `docs/architecture.md`; a new one needs a decision record first (ADR 0006).
- **The engine has no UI.** Engine crates take commands and emit engine events. GPUI appears only in `crates/app`; dependencies point one way, from `app` through `engine` down to `events` (crate table: `docs/architecture.md`).
- **One event model.** A driver translates its harness's protocol into thread events. The app renders thread events and never sees a harness protocol.
- **Unknown input is normal.** Harness CLIs change weekly. A driver that meets an event or field it does not know logs it and keeps the turn alive.
- When borrowing MIT or Apache-2.0 code, keep its attribution. Use GPL sources only to study the approach and write an independent implementation.
- **Pure core, thin shell.** Logic is pure functions over data; tasks, processes and views only move data. One idea per file, one owner per piece of state, no panics outside tests. `scripts/check.sh` must pass before a change is called done.
- **Scope is fixed per phase.** A feature outside the current phase in `docs/direction.md` goes into that file's later phases, not into the code.

## Git

- Commit messages: `type(scope): summary`, imperative, at most 72 characters, one logical change per commit. Types, scopes and examples: `CONTRIBUTING.md`.
- No AI or tool attribution in commits or pull requests: no `Co-Authored-By` for an agent or model, no "Generated with" line.
- Work in the one checkout of this repository. Never create a git worktree for it, and start every agent or delegate in that same checkout.
- Keep machine-specific paths and secrets out of commits.

## Docs (open when the task needs them)

- `docs/direction.md` — what the first version contains and what is deliberately later. Read before proposing or starting a feature.
- `docs/architecture.md` — engine, drivers, thread tree, MCP server, open questions. Read before adding a crate or moving a responsibility.
- `docs/engineering.md` — where code belongs, size limits, error rules, patterns in use, tests, the steps of a change. Read before writing or reviewing code.
- `docs/adr/` — why the stack and protocol choices were made. Read before reopening one of them.
- `docs/provider-policies.md` — what each provider's terms say about third-party apps, with dates. Read before touching launch, login or identity, and re-check its sources before a release.
- `CONTRIBUTING.md` — commit, pull request and code provenance rules in full. Read before the first commit or pull request of a session.
- `docs/maintaining.md` — repository settings, triage, releases. Read when asked to triage, review, merge or release.
