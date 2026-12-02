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

Under the data folder owner lock, check for enough free space for one
copy of the old store and the rebuild, with a 64 MiB margin. Checkpoint WAL
and hold the SQLite write lock while saving the previous store. A foreign
key violation is reported as damage before the rebuild. Save the previous
store beside the database as `<database>.before-upgrade`. Clone the
checkpointed file on APFS where available and use `VACUUM INTO` otherwise.
Write to a temporary name, sync the file, verify its old schema version,
table row counts and SQLite `quick_check`, then rename it exclusively and
sync its directory. The upgrade notice and log give its path.

If an interruption leaves a finished copy while the store is still old,
reuse it only if it still matches the old store. A conflict leaves both
files intact and asks the person to keep the existing copy in another
folder before retrying. The copy stays for the rest of the upgrade process,
including retries in that process. At a later start, avcode checks that the
current store knows every copied thread ID and has reached every copied
log's last sequence before writing any restart repairs. For threads still
present it checks the copied entries and originals against the current log.
Oversized bodies that exceed the comparison budget keep the copy. Migration 017 lets
the used thread ID record keep the last sequence at deletion. Older
deletions with an unknown sequence cannot account for a copied log with
entries. avcode removes a verified copy only after loading the threads and
committing restart repair. If it cannot verify the copy, the startup notice
and log give the kept copy's path. The damaged, unavailable and disk-full
startup messages name any copy still present. A rebuild that runs out of
space rolls back, and avcode truncates its WAL. The retry message gives the
additional space to free.

Rebuild the log and originals in one SQLite transaction. Read byte lengths
before running JSON classification or transferring bodies. Above the
8 MiB review limit, copy exact raw bytes into a zero-filled BLOB using
SQLite's incremental writes. The legacy tables require reading one old
body into memory. Existing partial indexes supply turn boundaries for
rows above the limit. The thread history keeps the numbered size marker.
An original whose frame decodes to invalid JSON is unavailable for review.

Release free pages with a single SQLite compaction when the filesystem
has room for twice the database size plus 64 MiB. Otherwise SQLite reuses
the pages and startup can try compaction again later.

After checkpoint, the implementation used 8.66 MiB for 50,000 generated
entries, 43.44 MiB for 250,000 and 22.65 MiB for the 45 prepared threads.
The indexed tool titles account for about 1.09 MiB of the prepared file.
On the mixed-thread generated workload, durable append p95 decreased from
279 ms with the rowid layout alone to 225 ms with frames. Batches with an
8 MiB original account for the upper tail. The replay pages, old original
read and restart repair also met their measured p95 budgets.
