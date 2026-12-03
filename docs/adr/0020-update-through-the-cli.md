---
status: accepted
---

# Update a harness through its own update command

A harness below the floor blocks new threads, and typing a command in a
terminal is a real obstacle for some people. avcode offers Update on a harness
card and runs the vendor's documented update command of the selected
installation: `claude update`, `codex update`, `agy update`. The harness or
its package manager finds, downloads and verifies the release. avcode opens no
connection for it, downloads nothing and looks up no release, so it shows no
"new version available" mark; Update is offered when the release is below the
floor and, on request, for any native installation.

Before the command runs, a confirmation shows the exact executable path, the
command and that this installation on the machine will change. Nothing runs
without that confirmation, and never in the background.

The command is offered only where the owner of the installation is
established from its path and layout: the vendor's native installation. For an
installation owned by Homebrew, npm or another manager, and for anything
unrecognised, avcode shows the manager's command to copy and the vendor's
instructions, and runs nothing.

An update never runs while a turn or a live session of that installation
exists in avcode, and no thread of that harness starts until it ends. The
person sees which threads it waits for and can cancel the wait. Ownership and
file identity are checked again immediately before the command.

The command runs with the same filtered environment as a probe, no input, a
time limit, and its bounded output on screen. Afterwards discovery runs again
on that installation. Updated is said only when the same installation reports
a higher release and passes readiness. Exit zero without a higher release is
"not confirmed". A failure shows the output and the command to copy. avcode
restores nothing: the vendor's updater owns its own rollback.

Work running in another terminal on the same installation is outside
avcode's knowledge, and the confirmation says so.

Managed copies of a harness, release lookups by avcode and automatic updates
are not part of this decision. Each needs its own record under ADR 0006.
