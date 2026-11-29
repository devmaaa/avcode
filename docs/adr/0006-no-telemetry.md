---
status: accepted
---

# No telemetry

avcode sends no usage data, analytics, crash reports or identifiers to anyone, and contains no code that could. This is not an opt-out and not an opt-in: the capability is absent. avcode sits next to a person's code, prompts and provider logins, so trust matters more than usage numbers. In November 2026 T3 Code faced a public backlash over telemetry that had been on by default since March without a consent step, and over reading harness sign-in files; avcode does not want to be one setting away from the same position.

In practice:

- No usage events, no analytics library, no remote crash reporting.
- No install, device or account identifier is created.
- Crash reports and logs are written to local files. A person may attach them to an issue themselves.
- Every outbound connection avcode itself opens is listed in `docs/architecture.md`. Adding one requires a new decision record.
- A dependency that reports usage on its own is not accepted.

## Considered options

- **Telemetry on by default with an opt-out** (T3 Code). Gives usage numbers and crash data; rejected for the reason above.
- **Opt-in telemetry.** Honest, but it keeps the sending code in the app and invites a later change of the default.

## Consequences

- The project has no exact user count. Its measure of reach is the download counter GitHub keeps for each release file. Updates are fetched from GitHub Releases, so the downloads of a new version roughly equal the installs that are in use. GitHub does the counting; avcode sends nothing beyond the request for the file, and the project runs no update server that could log who asked.
- Everything else comes from what people choose to tell: issues, discussions, stars, surveys.
- Bugs are harder to find without crash reports, so local logs must be good and easy to attach.
- Harnesses have telemetry of their own, governed by their own settings. avcode neither turns it on nor hides it.
- A future feature that needs a server, such as sync between machines, is a separate opt-in feature that is off by default, and it still carries no analytics.
