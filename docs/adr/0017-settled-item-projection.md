---
status: accepted
---

# Page the thread by projected items

The thread log is the authority. A late tool result, answer correction or cohort update can change an item whose opening is outside the app's history window. The bounded window reduced the work of a 4,563-entry walk from 85,075 to 13,267 reductions. Pages still need to establish the current state of each item they return.

The writer keeps a rebuildable item projection beside the log. A settled item means its current committed version, whether its tool call or message is still active. Each version keeps the opening address. Local reading and recovery leave harness context and wake receipts under their existing rules.

## One writer reducer

Put the pure item reducer in storage next to the summary fold. It takes numbered avcode events and keyed facts and produces edits. SQLite and the in-memory store supply the same fact lookups and item reads. The scenes, snapshots and engine tests use the same in-memory path. The events crate supplies serializable data types.

The reducer establishes source text segments and their corrections, tools and their sparse field updates, permissions, questions, plans, native items and ownership links, delegations and wakes, mode changes, notices and endings. It also establishes turn context and the membership and numeric contributions of folded groups. The app lays out the Meta line, Tool strip and Recessed Well, applies disclosure and Markdown presentation, and formats Find and Copy. The old app reducer is the differential oracle during the change and leaves the production path at cutover.

After append commits, the writer publishes the affected keys and small replacement versions. A streaming change carries the item, version, byte offset and committed text. The app extends a mounted part when its base version and offset match. Otherwise it rereads the mounted item or part. Lag refreshes the mounted keys and tail from a committed watermark. The app never needs to replay skipped chunks to draw the current version. Publication uses the same commit cadence as today's events, with writer batches of up to 64 entries and a measured baseline of about 4 ms per durable append on an M4 Pro. Ordinary streaming waits for no extra commit or read. The added reduction can lengthen the current commit and must pass the latency gate.

At cutover, the architecture's data flow says “The app renders projected items derived from avcode thread events. The writer reduces those events and publishes committed item changes. The app reads pages of items and applies those changes to its bounded view.” Permission review reads the log through the engine.

## Permission review

The Decision Deck, Needs you and the send guard use the same engine-issued review. Item references are hints. Independently establish the current sources from the log for the waiting request, owning scope, tool announcement, effective early updates and latest input-bearing fields. Read those entries and any required ADR 0014 originals. For a delegated launch use the saved request with its complete assignment, target and effective mode. Reconstruct the review from those inputs and check for relevant gaps or unknown entries since the earlier applicable turn or tool opening, including the native scope. A source with the right tool id can still be stale. It must match the independently established source for its field.

Bind the shown version to the thread, request, offered option scope and complete log evidence. When the person allows, the owning task verifies that the request still waits, the option is offered in the current mode, and the version shown whole in this session still matches the evidence from the log. Also check the current set of requests covered by an Allow in thread. Missing or changed evidence, or a missing original, leaves refusal available. A refusal requires neither a review nor a version.

## Storage

The append transaction saves the log, payload originals, summary and ledger changes, then applies item edits under a savepoint. A local projection error rolls back the item edits and marks that thread's projection failed in the authoritative transaction. Durable I/O and commit errors keep the existing append error handling. Publish only after commit.

| Relation | Why it is needed |
| --- | --- |
| `item_heads` | A version, applied sequence and readiness let readers distinguish a complete projection from a partial rebuild. |
| `items` | Indexed direct reads need an opening, slot, scope, kind, turn, last revision, current facts and field sources. Store route keys and early tool updates here, with a null opening before announcement, and store group counts on the anchor item. |
| `item_text_runs` | Chunks can be interleaved with unrelated entries, so an item needs ordered log spans with byte offsets to recover its text without rereading the turn. |
| `item_parts` | A long message must seek the requested ADR 0013 part without starting at its first byte. Store part boundaries and carried fence references. |
| `turns` | A page may need the first reply, attribution, elapsed time, ending and activity anchor from outside its range. |

Seek by thread, timeline, opening and slot. Use a partial unique route index on items and ordered indexes for group membership, important work and native placement. Text families can share an id across segments. Their first segment owns the route and the replacement cutoff. Sources of revised fields point to the log entries that supplied them. Inline at most 1 KiB of variant facts and reference large fields, with no duplicate tool original. Extend contiguous text runs and append part boundaries. A chunk updates small facts and references without rewriting the accumulated body. Restart the part scanner at the last saved boundary using its carried fence. Estimate 2–8 MB on the measured 56 MB of normalized log JSON before measuring. One normal append works on its own bytes and addressed rows, and one finished version edits a bounded item row and its indexes.

Corrections may invalidate carried fence context. A root correction reaches within the open turn. A legacy root fragment outside a framed turn has its own reset-delimited scope. A native correction can reach the end of that native timeline, across root turn boundaries. Persist the dirty cursor and last directly affected position with the edit. The writer advances repair in bounded slices between appends and stops at a reset beyond the edits or when carried state converges beyond them. Affected items report Preparing until checked. Native placement updates the affected branches and their old and new slots. Index unfinished native markers for turn closure.

One projection per thread suffices. A ready head must match the log end and reducer version. An unexpected head, invalid reference or known mismatch disables item reads for that thread. Show numbered log evidence while failed and Preparing while rebuilding. Clear old derived rows in slices and rebuild ascending under the writer, saving progress in the same transaction as each slice. While rebuilding, new appends extend the log. Only mark the projection ready once it reaches the log end in the writer transaction. Migrations add empty tables and indexes. Existing threads prepare on demand. Applied migration files stay as written.

## Control facts first

Extend the existing summary fold independently of item reduction. Reopen uses the log's last sequence, the recorded folder and harness session id, reported model and reasoning level, model choice, logged and waiting permission modes, and current ancestor ceiling. Keep the following keyed facts alongside it.

| Relation | Why it is needed |
| --- | --- |
| `thread_grants` | Exact membership by grant string avoids replaying answered requests or loading all grants. |
| `native_owners` | First owning turn and gap state by native id let the recorder attribute late activity. A saved session reset advances the ownership scope. |
| `open_tools` | Scoped tool ids, status and opening order let restart settle all unfinished work, including native and background tools that the listing's active-step budget can omit. |

Fill missing control facts on the first task open from forward log pages. Later task opens use the summary and keyed reads. For turns interrupted before upgrade, keep the existing suffix recovery once, in bounded pages. Thereafter restart reads only open work and saved decisions, writes their resolutions and ends each interrupted turn once. Save the existing bounded delegation result with a new assignment's ending. If an excerpt is missing, prepare it separately in bounded log slices before reconciling that parent ledger. Startup turn repair can finish without it. Process-journal verification and unconfirmed wake handling stay in engine recovery.

## Reads

- **History and live end.** Seek up to 128 addresses and normally 1 MiB, counting keyed dependencies in the byte budget. Get folded counts without fetching members and page expansion separately. Around an item uses its opening and slot. A raw sequence or an anchor from a different reducer version seeks the nearest opening at or before it. Read the tail with current decision facts, independently of any parked reader. Keep bidirectional splicing and the item, part and pixel anchor. Charge the selected window, live tail and in-flight preparation to the aggregate budget. Evict off-screen running views under pressure. Refusing a decision requires no retained history.
- **Find.** Scan the same drawn text as the page renders. Return a total and positions by item, revision, part and occurrence. Keep bounded in-memory result records and seek or rescan a neighborhood at the same committed sequence when needed. Revalidate the target on reveal. The initial cost follows the searchable text and one bounded page at a time.
- **Copy.** Read forward at one committed sequence and format to a single output buffer, releasing consumed pages. Preserve exact message source, chart conversion, tool previews and omission markers. Charge clipboard preparation and the platform's simultaneous copies to a 32 MiB peak budget. If a full copy will exceed it, say so and keep the current clipboard.

Find and Copy use a read connection that skips migration and integrity checks. The reader stats the WAL file between bounded slices and cancels after 16 MiB of growth, at a 32 MiB file size or after 30 seconds. The writer sets `journal_size_limit` to 16 MiB for WAL reuse after the snapshot releases. An expired snapshot returns a retryable status. An operation publishes one committed snapshot or no result.

## Why this shape

Matou's adjacent seam is enough to join one split tool call. A correction can bypass both ends of a window. pandacode's indexed handoff and restart lookups are useful for fixed dependencies. A tool or answer can have many updates to settle. OpenCode's runner checkpoint separates model context from display history. Earlier display pages still need later item revisions. T3 Code demonstrates indexed items and deferred activity. Referencing long bodies keeps avcode's per-chunk writes bounded.

## Landing the change

Each step is independently checkable and green. Keep the existing durable and off-screen checks in force.

| Step and files | Checks and measurements | Stop if |
| --- | --- | --- |
| 1. Single oracle in app thread, Markdown, Find and Copy | Use one fence reset rule for live, reflow and Copy. Record native openings. Run the generated drawn-text parity check and measure streaming and Copy. | Any difference survives except the pinned oracle fixes. |
| 2. Control facts in storage summary, migrations and engine reopen and recovery | Upgrade the previous schema. Compare grants, modes, native ownership, repair order and wake receipts. Count log reads and peak held bytes on old and ready threads. | A ready ordinary reopen or restart scans thread history, or recovery changes a receipt or safe permission behavior. |
| 3. Storage reducer with the repaired app reducer as oracle | Land slices by item family. Compare facts, order and dependencies at every committed sequence on prepared and generated threads. Count visited facts and source bytes. | A family needs unbounded state or diverges. |
| 4. Projection writes in storage and the in-memory backend, behind existing readers | Test rollback at each derived write, lazy rebuild, restart, corruption and backend parity. Measure append p50/p95, WAL, disk, rebuilds and repair slices. | An item failure loses a log append, or projection does not meet the measured budgets. |
| 5. Item reads and changes through engine and app | Compare both page directions, live lag, anchors, folded counts and corrupted permission sources. Measure cold pages, held bytes and frames. Update the architecture. | Append latency, WAL growth, disk overhead, held bytes or frame time miss the cutover gate. |
| 6. Find and Copy in app controls and storage read snapshots | Compare text, occurrences and Markdown. Test cancellation, stale revisions and clipboard supersession. Measure full scans, peak memory and WAL under live writes. | A wrong match, partial copy, mixed snapshot or unbudgeted platform copy can appear. |
