# AGENTS.md

avcode is a desktop app for controlling coding agents. It runs the Claude Code, Codex and Antigravity CLIs a person already installed and signed in to, and draws its own chat over their event streams. Rust + GPUI, open source.

Status: phase 0 in `docs/direction.md`: the workspace skeleton, then the spike.

## Vocabulary

Use the terms in `CONTEXT.md` in code, docs and commit messages. When a discussion settles a new term, add it there in the same change.

## Rules

- **Account safety first.** avcode launches the unmodified official CLI of each harness and leaves login to that CLI. It names itself `avcode` to every harness. It never reads, stores or forwards credentials, never imitates another client, and never rotates accounts. Read `docs/provider-policies.md` before changing how a harness is found, launched, signed in or identified.
- **No telemetry.** avcode sends no usage data, crash reports or identifiers anywhere and creates no install id. Logs and crash reports stay in local files. Every outbound connection avcode itself opens is listed in `docs/architecture.md`; a new one needs a decision record first (ADR 0006).
- **The engine has no UI.** Engine crates take commands and emit engine events. GPUI appears only in `crates/app`; dependencies point one way, `app` → `engine` → `events`.
- **One event model.** A driver translates its harness's protocol into thread events. The app renders thread events and never sees a harness protocol.
- **Unknown input is normal.** Harness CLIs change weekly. A driver that meets an event or field it does not know logs it and keeps the turn alive.
- **References are for reading.** `references/` holds other projects' code. Borrow from MIT and Apache-2.0 sources with attribution; from GPL sources learn the approach and write our own. Licence of each repo: `references/README.md`.
- **Scope is fixed per phase.** A feature outside the current phase in `docs/direction.md` goes into that file's later phases, not into the code.

## Git

- Commit messages: `type(scope): summary`, imperative, at most 72 characters, one logical change per commit. Types, scopes and examples: `CONTRIBUTING.md`.
- No AI or tool attribution in commits or pull requests: no `Co-Authored-By` for an agent or model, no "Generated with" line.
- Work in the one checkout of this repository. Never create a git worktree for it, and start every agent or delegate in that same checkout.
- Keep machine-specific paths, secrets and anything under `references/` except its `README.md` out of commits.

## Docs (open when the task needs them)

- `docs/direction.md` — what the first version contains and what is deliberately later. Read before proposing or starting a feature.
- `docs/architecture.md` — engine, drivers, thread tree, MCP server, open questions. Read before adding a crate or moving a responsibility.
- `docs/adr/` — why the stack and protocol choices were made. Read before reopening one of them.
- `docs/provider-policies.md` — what each provider's terms say about third-party apps, with dates. Read before touching launch, login or identity, and re-check its sources before a release.
- `CONTRIBUTING.md` — commit, pull request and code provenance rules in full. Read before the first commit or pull request of a session.
- `docs/maintaining.md` — repository settings, triage, releases. Read when asked to triage, review, merge or release.
