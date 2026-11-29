# Maintaining avcode

The maintainer's side of the project: how the repository is set up, how issues and pull requests are handled, how releases go out. Contributors' rules are in `../CONTRIBUTING.md`.

## Repository settings

Set these once, when the repository is created on GitHub.

- Owner: the maintainer's personal account. Settle the final owner, personal or an organization, before the first release that contains the update check: the address of the releases is built into every shipped copy.
- Public from the first push. Rules for `main`, macOS runners and secret scanning cost nothing on a public repository.
- Commits carry the maintainer's GitHub `noreply` address, with "Block command line pushes that expose my email" switched on.
- Default branch `main`, guarded by a ruleset: changes arrive through pull requests, the CI check must pass, history is linear, no force pushes, no deletion. Required approvals: none while there is one maintainer, one as soon as there are two.
- Merge method: squash only, with the pull request title as the commit message. Delete branches after merge.
- Actions: workflow token read-only by default, approval required before workflows run for a first-time contributor, third-party actions pinned to a commit.
- Secret scanning with push protection, Dependabot alerts and Dependabot security updates: on.
- Private vulnerability reporting: on. `SECURITY.md` depends on it.
- Discussions: on, for questions and ideas, so that issues stay actionable.
- A public contact on the maintainer's profile. `CODE_OF_CONDUCT.md` depends on it.
- Labels: `bug`, `proposal`, `docs`, `good first issue`, `help wanted`, `needs info`, one per harness (`claude`, `codex`, `antigravity`, `acp`), and `account-safety`.
- One milestone per phase of `direction.md`.

## Issues

- Answer a new issue within a few days, even if only to label it and say when it will be looked at.
- A bug needs steps to reproduce. Without them, label `needs info` and close after two weeks of silence.
- A proposal is checked against `direction.md`. In the current phase: discuss and accept or decline with a reason. In a later phase: label and keep. Not planned: say so plainly and close.
- Mark simple, well-described work `good first issue`. It is how new contributors arrive.

## Pull requests

- Review order is in `CONTRIBUTING.md`: phase, account safety, correctness, tests, clarity.
- Anything labelled `account-safety` is read against `provider-policies.md` line by line before merge.
- Ask for a split when a pull request mixes changes. Decline kindly and with a reason when it does not fit.
- Before merging, fix the title so the squashed commit follows the commit format.
- The maintainer's own changes also go through pull requests once others contribute, so the history stays reviewable.

## Releases

- Versions follow semantic versioning. While the version is `0.x`, anything may change between minor versions; say so in the README.
- A release is a tag `vX.Y.Z` on `main` with notes grouped by commit type: features, fixes, the rest.
- Before every release: re-read the sources in `provider-policies.md` and update the file and its date; run the recorded harness sessions against the current CLI versions.
- Before every release: run the build with network monitoring and confirm it opens only the connections listed in `architecture.md`. Review every new dependency for network use.
- macOS builds are signed and notarized. An unsigned build is never published as a release.
- A release is built by a workflow from the tag, never on a maintainer's machine. Signing secrets live in a protected environment that only that workflow and only tags on `main` can use.

## Knowing how avcode is doing

avcode has no telemetry (ADR 0006), so these are the only numbers. Note them at each release to see the trend.

- Downloads per release file, from the GitHub Releases page or API. Downloads of the newest version in its first weeks approximate installs in use.
- Homebrew install counts, once avcode is in the official cask repository.
- Repository traffic (visitors and clones, kept by GitHub for 14 days), stars, forks.
- Issues and discussions opened, and what people say when asked directly.

Never add a server of our own to the update path, and never count requests there.

## Regular upkeep

- Harness CLIs change weekly. When one breaks a driver, the fix comes with a new recorded session.
- Move the pinned GPUI revision deliberately, in its own pull request, never as part of a feature.
- Refresh `references/` when studying a project again; note in `references/README.md` when a reference changes direction or licence.

## Security reports

Acknowledge within a week, confirm or refute, fix in private, release, then publish the advisory and credit the reporter if they wish.

## Growing the team

Invite a contributor to become a maintainer after several good pull requests and reviews. Give write access first to the area they know, and record maintainers in a `MAINTAINERS.md` when there is more than one.
