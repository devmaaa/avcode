# Contributing to avcode

Thank you for considering it. This file says how work gets into avcode: what to do before you start, how to shape commits and pull requests, and what a reviewer will look for.

avcode is in phase 0. The Rust workspace contains the app, the engine and their shared event types. Contributions to the current phase include tests for the scripted driver, feedback on the architecture and first-hand experience with harness protocols. See [direction](docs/direction.md) for the scope of the first spike.

## Before you start

1. Read [direction](docs/direction.md). Work is accepted for the current phase; an idea for a later phase is welcome as an issue.
2. For anything larger than a small fix, open an issue first and wait for a reply. It saves you from building something that will not be merged.
3. One issue describes one problem. One pull request solves one issue.

## Workflow

1. Fork the repository and create a branch from `main` named `type/short-description`, for example `fix/codex-resume-id`.
2. Make the change in small commits (rules below).
3. Open a pull request against `main`. Opening it early as a draft is welcome.
4. A maintainer reviews it. Push follow-up commits to the same branch; there is no need to squash them yourself.
5. When it is approved and checks pass, a maintainer squash-merges it. The pull request title becomes the commit on `main`.

## Commits

Format: `type(scope): summary`

- `type` is one of the following.

  | Type | Use it for |
  |---|---|
  | `feat` | Something a user can now do |
  | `fix` | A bug a user could hit |
  | `perf` | Faster or lighter, same behaviour |
  | `refactor` | Code change with no change in behaviour |
  | `test` | Tests only |
  | `docs` | Documents only |
  | `build` | Build system, dependencies |
  | `ci` | Continuous integration |
  | `chore` | Anything else that does not touch behaviour |

- `scope` names the part touched, such as `engine`, `app`, `claude`, `codex`, `acp`, `docs`. Leave it out when no single part fits.
- `summary` is imperative, lower case, without a full stop, and the whole first line is at most 72 characters: `fix(codex): keep the turn alive on unknown items`.
- Add a body only when the reason is not obvious from the change. Write why, not what.
- Mark a breaking change with `!` after the scope and explain it in the body: `feat(engine)!: rename thread events`.
- One logical change per commit. A commit that needs "and" in its summary is two commits.
- No attribution lines for AI tools: no `Co-Authored-By` for an agent or model, no "Generated with" line.

Choose the type by what a user would notice. The types later feed the changelog.

## Pull requests

- The title follows the commit format, because it becomes the commit.
- The description says what changed, why, and how you checked it. Add a screenshot or short recording for anything visible.
- Link the issue it closes.
- Keep it small. Separate a refactor from the feature that needed it; a reviewer can read two short pull requests faster than one long one.
- Update the documents your change makes untrue, in the same pull request.

## Where code comes from

avcode is MIT licensed and learns from many other projects, so every contribution must be clear about its origin.

- Write it yourself, or borrow from a project under MIT or Apache-2.0 and keep its notice. Say in the pull request what you borrowed and from where.
- Do not copy or closely rewrite code from GPL projects, including the GPL crates of Zed. Read them to understand an approach, then write your own.
- Derive harness protocol handling from the vendor's public documentation and from recorded sessions, and name the source.

You are responsible for every line you submit, however it was written. If an AI tool wrote it, read it, run it and understand it before you open the pull request.

## Account safety

avcode must never put a user's provider account at risk. Changes to how a harness is found, launched, signed in or identified get the closest review, and must follow [provider policies](docs/provider-policies.md). A change will be declined if it reads or stores credentials, signs users in through avcode, calls a provider's API with subscription credentials, presents avcode as another client, or switches between accounts automatically.

## No telemetry

avcode sends no usage data, crash reports or identifiers to anyone ([decision](docs/adr/0006-no-telemetry.md)). A change will be declined if it adds analytics, remote crash reporting, an install identifier, or a dependency that reports usage. Any new outbound connection must be listed in [architecture](docs/architecture.md) and needs a decision record first.

## Documents travel with code

- A new project term goes into [CONTEXT.md](CONTEXT.md) in the same pull request.
- A decision that is hard to reverse, surprising without context, and the result of a real trade-off gets a short record in `docs/adr/`.
- A change to how the parts fit together updates [architecture](docs/architecture.md).

## Code

How code is shaped, the limits the checks enforce and the steps of a change are in [docs/engineering.md](docs/engineering.md). Run `scripts/check.sh` before pushing; CI runs the same script.

## Tests

For changes to a harness driver, include a recorded session that reproduces the behaviour. Tests run locally with recorded or scripted events.

## Review

A reviewer checks, in this order: does it belong in the current phase, is it safe for accounts, is it correct, is it tested, is it clear. Expect questions; they are about the change, not about you.

avcode has one maintainer for now. If a week passes without a reply, a polite reminder on the pull request is fine.

## How decisions are made

The maintainer decides, and writes down the reason when the decision is not obvious. Large changes of direction start as an issue, are discussed in the open, and end as a record in `docs/adr/`. As the project grows, regular contributors will be invited to become maintainers.

## Licence

By contributing you agree that your contribution is licensed under the [MIT licence](LICENSE) of this project. There is no contributor agreement to sign.

## Conduct and security

Everyone taking part follows the [code of conduct](CODE_OF_CONDUCT.md). Report a vulnerability privately as described in [SECURITY.md](SECURITY.md), not in a public issue.
