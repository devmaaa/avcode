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
continue without waiting for it; no save runs on the window's thread
except at platform shutdown. A first message requires its start record on
disk; if that save fails or has not answered within 350 ms, the message
stays ready to send. Normal quit saves pending edits. Quitting without
saving requires an explicit choice.

The first database version imports the old flat file once and keeps the
file intact. Its first message has no known folder or parent and can be
restored explicitly. If the store was unreadable at startup, editors
stay available. Reopening saves the current edits and preserves any
conflicting earlier text and its source together in one transaction.
New Thread offers those earlier drafts in the same recovery slot as the
imported first message. A draft never moves to another place by itself.
