---
status: accepted
---

# Keep drafts in their own store

The flat file rewrote every unsent prompt when one changed. A separate
SQLite database beside the thread database commits changed drafts together
and keeps editor writes off the thread log's writer. The draft writer
holds the same data folder owner lock as the engine. Another instance
cannot open the store for writing.

The store keeps the text of a thread's draft, or a New Thread draft keyed
by its working folder and parent with its harness, model choice and
permission mode. Sending a first message records the new thread's
identity with the draft before dispatch. The engine saves the thread and
opening together. When that thread appears in the list, the opening
belongs to its log and the New Thread form clears. If the thread is
absent, the first message stays in its form and can be sent.

Typing saves once per batch, at most 300 ms after its first edit, with up
to 50 ms of retries for SQLite contention. A crash can lose an edit that
has yet to commit. A failed save leaves the text in avcode and offers a
retry. Send in an existing thread and navigation start a save attempt and
continue without waiting for it. A first message requires its start record
on disk; if that save fails or has not answered within 350 ms, the message
stays ready to send.

A quit is one tracked operation through two waits of at most 350 ms each,
the drafts' and the preferences'. It ends the app only when the latest
draft revision is saved and no preference that decides what runs (an
installation pin, the harness chosen for a folder) is unsaved, or when the
person chose to quit without saving. Past a bound, on a failed save, or on
a second quit request, the person chooses to keep avcode open, retry, or
quit without saving; the choice names an unsaved preference. Text accepted
while it waits is saved before the app ends. Quitting without saving stops
waiting: it never waits on a writer, what has not started is not written,
and a write the disk is already doing may still land, which the choice
says rather than promising a discard. The menu, ⌘Q and closing the last window all take
this path. The platform's own termination (the Dock's Quit, logout or
restart) cannot be refused by avcode in this GPUI build. There the unsaved
drafts are written at once, before and alongside the store's own save, to
new recovery files beside the store (`drafts.unsaved-…`, synced, readable
only by the person, linked into place so an existing file is never
replaced); both get at most 350 ms, and if the store's save succeeds in
time the files are removed. Every successful open of the store (startup,
Retry, a reopen after a lock) imports every recovery file present, each in
one transaction that also records the file's name, so a file is read
exactly once even if its removal fails. The rows become recovery rows
naming their source and are never written over a live thread, so a file
from another store is still offered as the person's text. A row whose
thread already holds the same text, as when the store's save landed after
the shutdown's deadline, is consumed without an offer, whichever store
wrote the file: that text is already in the thread's composer, so nothing
is lost. Other text, or a thread with no live draft, is offered as before.
The draft store has no name or identifier of its own. A file that cannot be
read or is over the 64 MiB limit both sides use is kept untouched as
`….damaged`, and the window says where it is. A file whose write was cut
short before it was linked (still `….writing`) is read the same way:
imported once when whole, kept and named when partial; a staging copy
beside its linked file shares that file's record and is only removed. A
file whose import fails (no room, a busy store) stays and is told as
waiting, with Retry, which reopens the store and imports it then, with no
restart. The files a shutdown writes are that shutdown's own: if its
writer reopens a failed store meanwhile, it does not import them, so a
draft is not both saved live and offered; they stay for the next start.

Pending changes that decide what runs have one owner, the preferences
writer. It tracks each field (the installation pinned for a harness, the
harness chosen for a working folder) by value: a field is pending only
while its intended value differs from the value known to be on disk,
counting a write already running, and it is compared again after every
write outcome. Putting a field back to its saved value before its write
starts, or using a folder again with the harness already saved for it,
leaves nothing pending, and a queued write equal to the file avcode last
wrote is dropped. A field already right on disk that a running write may
still replace is named apart in the quit choice, which says the running
write may replace it. The writer tells the window when a
write clears a field, so a "Not saved" line follows the file even while
the app is idle. Settings' line and the quit choice read this owner and
name every field that remains. No separate marker file exists. The quit
choice names what is actually unsaved: the drafts, the named settings, or
both. "Quit without saving" cancels the draft writer's queued edits and
the preferences writer's work that has not started, and each checks again
before it touches the disk; the shutdown that follows does not wait on
either, and a value already committed stays.

At a termination avcode cannot refuse, only the drafts are waited for. A
setting changed within moments of such a termination may not be kept:
the next start uses whatever the preferences file holds, and Settings and
New Thread show that value as always. avcode does not announce it. The
case is narrow (the system ending avcode within a fraction of a second of
a deliberate click), and every earlier attempt to report it found new
orderings that made the report false or missing.

Deleting a thread saves the drafts first within the same bound. From
confirmation until the thread list shows the outcome, the composers of the
thread and its children are closed, so nothing typed meanwhile can be
taken by the deletion. A receipt decides nothing alone, because the event
stream can drop a removal while it keeps the receipt: the thread is gone
when its removal arrives or a list no longer has it, and stays when a list
asked for after a refusal still has it. Past the bound with no outcome, the
composer says avcode has not confirmed the deletion and offers Check again,
which asks for a list. A deleted thread's draft is kept in the recovery
slot, and at every full thread list a draft whose thread is gone, or a row
whose kind avcode does not know, moves to the recovery slot: no draft is
erased with its thread or left where nothing shows it.

The first database version imports the old flat file once and keeps the
file intact. Its first message has no known folder or parent and can be
restored explicitly. If the store was unreadable at startup, editors
stay available. Reopening saves the current edits and preserves any
conflicting earlier text and its source together in one transaction.
New Thread offers those earlier drafts in the same recovery slot as the
imported first message. A draft never moves to another place by itself.
