---
status: accepted
---

# Find harnesses at first open and admit them by one readiness result

A person who already installed and signed in to a harness should reach the
composer with that harness selected and nothing to configure. From step 3 an
installed build runs discovery at every start. Prepared and development entry
points keep discovery off unless asked. A discovery failure leaves the window
usable and is shown in Settings.

Search order stays: the login shell's PATH, the inherited PATH, known install
folders, package and Node manager folders, Homebrew and system folders. When
no login shell gives a PATH on macOS, ask `launchctl getenv PATH` once, bounded
like the shell capture. Each capture starts a separate process session so it
can run from a terminal without changing the foreground process group. Aliases
of one file collapse.

The engine publishes one readiness result per harness, taken from the same
decision that admits a launch: ready, signed out, update needed, not installed,
or could not check, with the release, the floor, the sign-in detail and the
path as separate facts. The app draws that result and derives none of its own.
An unknown release that the engine admits is shown as unknown. A release floor
exists only where the protocol cannot establish a requirement; anything a
handshake reports is checked there. There is no upper bound.
Codex admits the released floor and builds of later versions at discovery and
handshake because avcode verifies turn ownership at run time on every turn.

When two installations of one harness exist, the first in search order that is
ready is used; when none is ready, the first in order is shown with its reason.
Settings lists every installation found with its path, release and state, and
the person can pin one. A pin is an absolute path saved in avcode's
preferences, checked like any other candidate, and never written into a
harness's own configuration. When discovery selects a later entry, Settings
and the harness shelf show both its path and the first path in search order.

A New Thread form opened while the first check runs takes the ready harness
when the result arrives, if the person has not chosen one. Its text and folder
stay. Readiness is checked again on Refresh, after a turn fails for a reason
discovery can explain, and when the person returns to the window after copying
a sign-in or update command, at most once per minute. There is no timer while
idle.

The provider and model shown for a thread are what the harness reports. avcode
names no provider on its own evidence, so a harness the person pointed at
another endpoint is labelled by the harness's own report.

Probes run the harness's own version and sign-in status commands, and for an
ACP harness a handshake with an empty session. No probe sends a prompt, opens a
sign-in, reads a credential store or changes harness settings.
