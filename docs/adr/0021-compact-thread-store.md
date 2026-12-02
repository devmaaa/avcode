---
status: accepted
---

# Store thread log bodies in independent frames

The original SQLite log stored each body inside its composite key. On 4 KiB
pages this pushed common event sizes onto overflow pages. In 45 prepared
threads the store used 250,771 bytes per turn. Moving the bodies to a rowid
table brought that to 219,340 bytes. Level 1 Zstandard frames brought the
prototype to 77,303 bytes per turn.

Keep the 4 KiB page size, unique thread and sequence key, and indexed turn
boundaries. Save each event body and each tool original in its own frame
when it earns its overhead. Keep the original bytes otherwise. Fetch and
verify one frame at a time. Blocks would make seeking and corruption span
several rows. A trained dictionary would become another dependency for
reading old logs.

The log remains append-only and authoritative. An upgrade preserves exact
body bytes, addresses, clocks, sequence gaps and original ownership. Keep
indexed turn boundaries and tool title facts in the same transaction as
the body. Unknown events and unreadable rows retain their numbered evidence.

Under the data folder owner lock, upgrade the schema in one transaction
and show upgrade progress at startup. Release free pages with a single
SQLite compaction when the filesystem has room for twice the database
size plus 64 MiB. Otherwise SQLite reuses the pages and startup can try
compaction again later.

After checkpoint, the implementation used 8.66 MiB for 50,000 generated
entries, 43.44 MiB for 250,000 and 22.65 MiB for the 45 prepared threads.
The indexed tool titles account for about 1.09 MiB of the prepared file.
On the mixed-thread generated workload, durable append p95 decreased from
279 ms with the rowid layout alone to 225 ms with frames. Batches with an
8 MiB original account for the upper tail. The replay pages, old original
read and restart repair also met their measured p95 budgets.
