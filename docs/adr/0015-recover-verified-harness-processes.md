---
status: accepted
---

# Recover verified harness processes after a restart

A crash can end the engine while its harness process group still runs. On a
disk-backed engine, save the leader's PID, boot and process start identities,
executable path and owning thread in a private process journal beside the
database. Replace the journal atomically. A normal stop removes its record.
The journal is separate from SQLite so the process launch and teardown path
can update it synchronously while the storage writer continues serving logs.
A database created before this change starts with an empty journal.

After taking the database owner lock and opening SQLite, verify each recorded
leader against the process table. The thread must still exist and the PID
must still be the leader of the recorded process group. Signal a matching
group once and record what happened in its thread log. If the identity does
not match, discard the record and note that an existing saved harness session
may still be held. A restart sends no prompt.

The engine verifies a new live process before it gives the driver its pipes.
The operating system can start the child before avcode writes the first journal
record. A loader that changes its executable or a descendant that leaves the
process group can also leave work avcode cannot verify at restart. An abandoned
group leader cannot be held unreaped by the new engine, so the process identity
check immediately precedes the group signal. No process-group signal is sent
for an observed mismatch.
