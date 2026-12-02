# Architecture

Each section says whether it is **decided** (see `adr/`) or **proposed**. Terms are defined in `../CONTEXT.md`.

## Shape

```
App (GPUI)
   |   commands down, engine events up
Engine
   |-- threads (a tree), each with its thread log
   |-- discovery
   |-- delegation service  <----- scripted driver calls delegation tools
   |      ^-- tool server <---- local Unix socket <---- avcode mcp-bridge <---- harness stdio
   |-- drivers
          |-- Claude driver ------ claude        (stream-json over stdio)
          |-- Codex driver ------- codex         (app-server over stdio)
          |-- ACP driver --------- agy acp, and any other ACP harness
          |-- Scripted driver ---- no process; plays a script
```

The app reaches the engine through commands and engine events (ADR 0005). The engine runs inside the app process on its own Tokio runtime (ADR 0007). Harnesses reach its tool server through the local bridge (ADR 0010).

## Workspace layout

**Decided:** one Cargo workspace, split only when a part earns it.

| Crate | Package | Holds | May depend on |
|---|---|---|---|
| `crates/events` | `avcode-events` | Commands, thread events, engine events, ids: plain serializable data | `serde` only. No async runtime, no GPUI, no I/O |
| `crates/storage` | `avcode-storage` | The SQLite file with the list of threads and their thread logs | `avcode-events` |
| `crates/discovery` | `avcode-discovery` | Finding installed harnesses and checking that each is signed in | `avcode-events` |
| `crates/mcp-bridge` | `avcode-mcp-bridge` | The stdio relay and bounded MCP framing | Tokio, JSON and local Unix I/O |
| `crates/engine` | `avcode-engine` | Threads, drivers, delegation and the local tool server | Storage, discovery, events and bridge framing, plus Tokio |
| `crates/app` | `avcode` | The GPUI interface and the `avcode` executable | Engine, events, the bridge role and GPUI |
| `crates/replay-harness` | `avcode-replay-harness` | The test-only executable and the tests that exercise drivers through it | The bridge role, plus the engine in tests |

Dependencies point one way: `app` → `engine` → `storage`, `discovery` → `events`. Storage and discovery know nothing of the engine, so each is built and tested on its own. Shared dependency versions and lint settings live in the root `Cargo.toml`.

A part becomes its own crate when it can be described without the engine's internals, or when people need to work on it at the same time as the engine.

Drivers are modules inside the engine and become their own crates when a second contributor works on one.

## Data flow

**Decided** (ADR 0005, ADR 0007):

```
person acts
   |
App: builds a Command -----------------------------> Engine task
                                                        owns the thread tree, routes by thread id
                                                        |
                                                     Thread task (one per thread)
                                                        owns the thread log and one driver session
                                                        |
                                                     Driver session
                                                        transport:  harness process, lines on stdio
                                                        translator: protocol message -> thread events
                                                        |
App: applies the event  <--- engine event --------- numbered, appended to the thread log, published
     to its copy of the thread, redraws
```

- **Commands are requests.** The app sends a command and applies the resulting thread events or summary changes.
- **Changing a working folder** requires an idle subtree and an absolute, readable directory. The engine retires the thread's idle driver. It saves the new folder, clears the harness session id, and records the folder change and session reset together. Later children use the new folder by default. Saved children keep their folders.
- **Prompt acceptance names the command.** After saving a person's message, `PromptAccepted` carries its thread, request id and sequence. The app clears only the draft associated with that request. Sending a command to a stopped engine returns `EngineStopped` immediately.
- **Archive applies at the engine boundary.** An archived thread refuses new `SendPrompt` commands with the original request id. The routing index is seeded from saved summaries and updated only after an archive change commits. Prompts can be routed even while the writer is busy, and an already running turn and its pending requests can still settle.
- **Stop targets the opening or running turn.** The app can send `CancelTurn` for a known thread and `CancelStartThread` with the original `StartThread` request id before it has a thread id. A stop signal reaches the driver independently of the writer. A stopped opening writes a cancelled turn end without starting the driver. `TurnStopAccepted` confirms a Stop carrying a request id. The turn settles when its records are saved. Once the driver returns, Stop is rejected with `TurnFinishing` until the end is durable. A forced stop retires the driver session before the thread can reopen for another turn.
- **A prompt received during a Stop** is rejected with its request id while the turn is still stopping. Once the driver finishes, the engine can admit a prompt and hold it until the turn end is saved. If the driver session retires, the thread task returns admitted commands to the engine to run on the reopened thread. A pending thread start holds its request id so a second start with that id is rejected.
- **The thread log is the truth for turn history.** A running thread task numbers its events and hands them to the writer for durable append and publication. Opening or resuming a thread replays the log, then continues with live events. The sequence number lets the app detect a gap or a repeat.
- **One writer per thread.** While a thread task is running, it owns its log and driver session. The engine sends ledger changes with parent log entries to that task for numbering. If the parent has no thread task, the store numbers the entries and saves them with the ledger. Ledger changes without log entries go straight to the store.
- **Engine events** are what travels up: a thread event with its thread id and sequence number, or engine-wide news such as a discovery result or a change in the list of threads.
- **A command that cannot be carried out** gets a `CommandRejected` with a typed reason and the supplied request id. `StartThread` and `ListThreads` require an id, and commands targeting an existing thread can supply one.
- **A replay can overlap live delivery.** The app skips entries it already has by sequence number. `ThreadStreamLagged` tells the app to request replay for open threads from their last contiguous sequence. Later live entries can show a gap as well.
- **A driver is two parts.** The transport starts the harness and moves lines. The translator is a pure function from one protocol message, plus the state it keeps for the session, to thread events. Translators are tested by replaying recorded sessions with no process and no network.
- **The scripted driver** plays a script of thread events with timing. Tests use it, and the app can run on it so that interface work spends no subscription.
- **The engine event queue holds up to 512 events.** The app takes at most 128 per batch. When the queue fills during streaming, the engine replaces subsequent live text and thought chunks with a single lag notice until the app receives it. Chunks remain in the log, and command replies, summaries and turn boundaries wait for queue space. Stop and its grace deadline remain independent of publication.
- **Everything in `events` can be serialized.** Nothing crosses the boundary that could not cross a socket.

## Drivers

**Decided** (ADR 0002): Claude Code and Codex are driven through their own protocols; ACP is used for harnesses that speak it themselves.

| Harness | How it is started | Protocol |
|---|---|---|
| Claude Code | `claude -p --input-format stream-json --output-format stream-json --include-partial-messages --verbose --permission-prompt-tool stdio --replay-user-messages --permission-mode <mode>`, with `--session-id <uuid>` for a new thread or `--resume=<saved id>` for a saved one | One JSON object per line; `system/init`, stream events, `assistant`, `user`, `result`, control requests and responses |
| Codex | `codex app-server` | JSON-RPC messages, one per line; `initialize`, then threads and turns |
| Antigravity | `agy acp` | ACP version 1 |
| Other ACP harnesses | Their own ACP command | ACP |

The Claude command line is the one pandacode documents; the Codex and Antigravity handshakes were confirmed on 2026-11-29 with `codex` 0.171 and the Antigravity ACP server 1.5.12. All three are subject to change by their owners.

**Decided**, for every driver that runs a process:

- **One process per thread,** kept between turns. If it has died, the next turn starts a new one that resumes the harness session by its id.
- **The harness is told who is calling.** The Claude driver sets `CLAUDE_CODE_ENTRYPOINT=avcode`.
- **Output is bounded.** A stdout line may use up to 1 MiB before its newline. A turn route may receive up to 32 MiB. Claude applies a separate 32 MiB budget before its first turn attaches. ACP bounds each control exchange separately and gives saved history a larger budget. Retained native activity has its own bounded queue. The driver keeps the last 8 KiB of stderr to classify failures. CRLF frames are accepted. Broken UTF-8 in display strings can be replaced when the rest of the frame is valid JSON. Keys, identifiers, message types and method names must be valid as sent. A complete buffered frame is delivered before the exit is reported, with a deadline when a descendant holds a pipe open.
- **An incomplete stdout line is discarded.** The local log records its size. The driver receives the process exit status and can classify its stderr even when the process died while writing the line.
- **Stopping targets the whole process group.** A cancelled turn first gets the harness's own interrupt. After a grace period the group gets TERM, followed by KILL 120 ms later. The engine holds the leader unreaped until group cleanup to prevent process group ID reuse. Linux also attempts to stop descendants outside the group whose ancestry it can verify at stop time, using process descriptors to avoid signalling a reused PID. On macOS avcode samples the leader’s descendants once a second, resuming unfinished branches between bounded samples. Stop also starts a fresh sweep before signalling. avcode records process start times and rechecks identity before signalling a process outside the group. A descendant reparented before avcode ever observes its ancestry can survive.
- **Silence is reported during a live turn.** After 90 seconds without owned progress, the driver emits a stalled-turn event. A pending permission or question pauses the timer. Progress clears the indication, and only the driver’s normal completion and Stop paths end the turn.
- **The engine knows every group it started.** Shutting the engine down signals them all before it returns. The app shuts down the engine when it quits.
- **Discovery and launch share environment settings.** avcode preserves the selected paths, proxy and certificate settings, locale and supported inherited configuration variables. It removes documented session markers from Claude Code and Codex. The harness owns its login and API key configuration.
- **The error stream is read all the time.** Known diagnostics map to safe guidance for a missing native package or interpreter, an unsupported command, invalid configuration, login or usage limits. Logs contain the failure kind and output size, since raw diagnostics can contain login data.
- **Starting, bounding and stopping a process is one shared module** of the engine. What a driver adds is its harness's command line, handshake and translator.

**Decided**, for the Claude driver:

- avcode chooses the harness session id for a new thread and saves it before the first output is processed, so a crash cannot lose the link between a thread and its harness session.
- If `system/init` reports a replacement session id, the driver saves that id and a session-replacement notice together. The next process resumes the reported id.
- Discovery requires Claude Code 2.1.281 or a later release because the driver needs Claude to echo the prompt id. A signed-in installation with an unparseable version can run and the uncertainty is logged.
- The first message on a new process is an `initialize` control request. Before sending the prompt, the driver checks the reported `current_permission_mode` or asks for a mode acknowledgement. It also checks the later `system/init` report. A wider startup report fails the turn. A confirmed narrower mode becomes the effective mode. A rejected Auto review request or an init without a mode can lead to Accept edits.
- On a live process the driver sends `set_permission_mode` and checks the acknowledgement. During a turn it reports changes from `system/status` to the thread task and restores the mode the task returns. Planning status leaves the permission mode alone. A different mode reported while idle stops the process. A mode change or report while confirming cancellation also retires the process.
- While waiting for a mode acknowledgement, the driver drains the bounded stdout channel and retains frames in wire order within the turn's byte budget. The channel lets the reader slow down when the driver falls behind.
- Every prompt carries an id. An assistant, stream or result frame can name its prompt directly. Untagged output belongs to the prompt after the matching start or user replay. A competing start suspends attribution of untagged output, and a result from a background wake cannot end the person's turn.
- Claude Code marks native subagent frames with `parent_tool_use_id`. The driver keeps separate streams for their text, thoughts, tool calls and results, including nested work. It uses `Agent` and `Task` tool calls for titles and tool links, matches early task notices once it learns their tool id, and uses the background task roster to keep a launched subagent running until a terminal notice. When a known background subagent finishes between turns, the next turn on the same process records its completion against the existing subagent.
- A permission request the harness withdraws, such as when a subagent is stopped, is resolved as cancelled. A request with a blocked path includes that path and gets a fresh decision. An `AskUserQuestion` control request goes to the person through the question seam.
- The driver reports the root model and preserves the latest real request's context estimate when Claude emits a synthetic error message. Typed provider failures give safe sign-in, model, usage-limit or retry guidance. A rate-limit notice alone leaves the turn running. If a successful result extends the answer already streamed, the driver adds the missing suffix.
- An unknown result subtype with `is_error: false`, `stop_reason: end_turn` and no provider failure completes the turn. The driver logs the unknown subtype's presence.
- The thread shows provider retries and context compaction as status cards. Retry reports update the same card until the turn settles. A compaction boundary confirms completion and can report token counts. The driver keeps the compacted summary out of the answer.
- A command tool's progress frame updates elapsed time on its existing tool call. Finished tools can report edit hunks, terminal details, hosted search results and attachment references. The thread log stores display metadata for attachments. Successful plan tools update the thread plan. A full authoritative assistant snapshot reconciles reply and reasoning blocks in their original positions when their kinds and positions agree. Partial and shifted snapshots can match blocks by text.

The Codex driver identifies as `avcode` and opts out of repeated whole-turn diffs in `initialize`. It requires an app-server user agent with Codex 0.171.0 or later before opening a harness session. This is the oldest release avcode has checked for echoing the root turn id. It saves the id from `thread/start` before sending a prompt and resumes by id with history excluded. It checks the folder, sandbox settings, approval policy and reviewer in both replies and in settings reports during a turn. A narrower mode reported by the harness is recorded by the thread task. The driver stops a process that reported different settings, and retries only when the person's prompt has yet to be accepted. An archived harness session or one open in another Codex process keeps its saved id.

Each `turn/start` carries a fresh root turn id. Codex returns that id when it creates the turn, or the existing root id when it adds the prompt to work already running. If the ids differ, the driver stops the process, discards the buffered output and asks the person to resend. Automatic goal continuation is disabled. A quiet turn stays open and can be stopped. `turn/completed` confirms the root interrupt. avcode retries only Codex's specific turn registration error within the interrupt deadline. It retires the process after Stop or a mode change that interrupts a turn so a queued turn or native subagent cannot keep running into the person's next prompt.

The Codex driver identifies native subagents from collaboration tool calls, native activity items and thread-start announcements whose ancestry reaches the active root. A native activity item names the child by thread id, so its start and completion can have different item ids. Before the turn-start reply, all queued frames share the turn's output budget. Once the reply confirms the turn, the driver holds up to 128 notifications or 1 MiB while it establishes ancestry. Each linked child turn has its own text, tool calls and outcome while the root turn is open.

Native subagent permission requests and questions can be answered from the active parent turn once the child is linked. The driver matches `serverRequest/resolved` by the originating Codex thread and the request id. When a known request does not belong to the confirmed turn, including between turns, avcode declines it and records the kind of request without its content. A standalone MCP request can omit the turn id on an attached root. avcode presents it once the turn is confirmed. An asynchronous agent message with choices shows the question and choices in the turn where Codex asked it.

Command permissions use the one-time decisions Codex offers. Rejecting an `accept` and `cancel` menu also stops the turn because that is what `cancel` means to Codex. A command escalation has its own tool call. Exact command input and scope accompany its summary, including when the permission target is a host. A file change that asks for a folder grant names the original patch tool and carries the extra folder as its permission target. avcode declines a file or command approval when the driver cannot establish what it refers to. Requests for additional permissions can continue within the current permission mode. Codex's permission grants would apply to at least the rest of the turn, so the driver replies with an empty grant. Command grants in avcode cover the exact command and its working folder, within the size limit and only when the request describes an ordinary command without escalation. Each allowed command receives a one-time answer from the driver.

Codex associates chunks with their answer item. A completed snapshot adds a missing suffix or issues a correction for that item when the prefix changed. Separate answer items have a paragraph break. Raw reasoning waits for the item's final summary sections. Plan drafts stream separately from the turn checklist. Command output keeps a 16 KiB plain-text tail, with terminal color escapes removed and carriage-return progress replaced.  File changes retain their original patches. Each complete hunk contributes its own before and after text, preserving the line endings on each side. The patch supplies the hunk locations and operation kind.

The driver records retrying rate limits, model reroutes and MCP startup failures as information in the turn. It records typed usage windows with reset timestamps in milliseconds and keeps account metadata out of the log. MCP startup failures appear once per server until it reports ready or the process reopens. A terminal provider error ends the turn with safe guidance, including when it accompanies a normal completion status. Raw provider diagnostics stay out of the thread log and are classified without logging their contents.

The ACP driver identifies as `avcode`, declines file system and terminal requests, leaves sign-in to the harness CLI, and saves the harness session id before sending a prompt. It prefers `session/resume` and tries advertised `session/load` after a missing session, an explicit load suggestion, or a method-not-found reply. Both top-level and nested load capability declarations are supported. With `session/load`, the driver discards old activity before the reply and gives it a separate 128 MiB budget and 15 seconds between recognized updates from the requested session. A verified root configuration update can supply permission mode information missing from a sparse reopen result. A missing harness session or unavailable reopen methods lead to a new harness session and a reset in the thread log. Other reopen failures keep the saved id. An unreadable saved session gets the same guidance whether the harness reports it during reopen or on a later prompt. A malformed frame without a method that carries the exact pending prompt id ends that prompt, even when the reply fields are missing. A callback with a method keeps its own routing.

The driver requires the harness to advertise and confirm a mode at or below the thread's requested mode. A configuration reply confirming a known narrower mode records a fallback. A contradictory announcement while a mode request is pending fails the exchange. Model changes and queued root configuration updates are checked against the held permission mode before sending a prompt. A queue that cannot be drained within the final verification budget fails the turn before dispatch. An unknown mode announcement during a prompt goes through the thread task and the driver restores the thread's mode. Permission requests still go through the thread task while a mode reply is pending. The driver offers one-time options and no thread grants because ACP names a tool call without identifying an exact command, fetch host or MCP tool. Antigravity's native choices use the same callback. A recognized native single-choice request goes through the question seam. A selected answer returns the opaque option ID on the original request. Unsupported shapes, foreign requests and secret questions are declined. The separate ACP v1 elicitation method goes to the person through the question seam. When a prompt completes while a mode reply is pending, the driver waits for the reply before reusing the process. Cancellation gives the harness the engine's grace period less the time reserved for process-group shutdown.

For ACP v1, avcode advertises subagent support. It routes child activity and permission requests once a `subagent_update` establishes ancestry to the thread's harness session. Announcements during `session/resume` carry current state. Announcements in `session/load` history establish ancestry only.

The driver keeps an 8 KiB tail of Antigravity command output and retains it when the exit code arrives separately. The number of earlier bytes omitted is a separate terminal omission item. An update can establish a tool row when its start was absent. Terminal references without inline output show that output is unavailable. Native checklist snapshots replace the turn plan. The driver combines streamed context usage with final prompt token counts. Explicit prompt failures get a safe detail, and unsupported JSON-RPC batches and malformed callbacks get an invalid-request response.

## Thread events

**Proposed:** avcode's own event model follows the shape of ACP session updates, because ACP already names what a chat needs and ACP harnesses then need almost no translation.

| Thread event | Carries |
|---|---|
| Person's message | What the person wrote; it opens a turn |
| Turn context | The working folder and last verified model at the turn opening |
| Message chunk | A piece of the harness's answer, as markdown text |
| Message item, thought item | The identity for subsequent answer or reasoning chunks |
| Message corrected, thought corrected | Replacement text for an addressed item. A continuation appends to that replacement |
| Model refusal retried | The answer items the harness withdrew before trying again. Continuation entries carry further items for the same retry notice |
| Thought chunk | A piece of the harness's reasoning |
| Tool call, tool call update | Id, title, kind, status, content, affected locations, raw input and output |
| Permission mode changed | The mode asked for, the effective mode and what caused the change |
| Permission request | The tool call, options and optional grant, native subagent id and reported target |
| Permission resolved | The answer or cancellation, and whether the person, the mode or a grant answered |
| Question declined | avcode's reason, the harness's display name, the parsed host for a link when available and the native subagent when present |
| Plan | The harness's list of steps and their state |
| Proposed plan chunk | One piece of the draft plan attached to a tool call |
| Subagent | A native subagent's id, work state, optional title, immediate native parent and spawning tool call |
| Native subagent entry | The subagent's id, owning turn's opening sequence when known, and addressed text or reasoning activity, a tool call or update, or plan activity |
| Native timeline gap | The affected subagent and the cause of missing activity |
| Usage | Token counts and context figures the harness reports |
| Usage limits | Reported account windows with percentages and reset times when available |
| Turn progress | Whether the open turn has gone quiet |
| Model reported | The model in use for the thread |
| Reasoning level reported | The reasoning level in use, or one the harness accepted |
| Model choice changed | The person's model and reasoning level for the next turn; written by the engine |
| Model choice refused | The model or level the harness did not take, and a typed reason |
| Turn end | Why the turn stopped, a typed failure when known and the origin of a person-initiated child stop |

The engine writes opening messages, turn context, model choices, permission mode changes, requests and resolutions for permissions and questions, and the turn end. Every turn has the same frame whatever the driver does and has exactly one turn end. Mode changes can also appear outside a turn.

**Decided:** the types in `events` only grow. Saved thread logs are read by later versions of avcode and harnesses add things weekly, so a field or variant is added and never renamed or removed, every enum that is read back has an unknown variant, unknown fields are ignored, and tests pin the exact JSON.

Tool call kinds: read, edit, delete, move, search, execute, think, fetch, switch mode, other. Statuses are pending, in progress, completed, failed, stopped, declined and unresolved. Text diffs can carry the file operation and a supplied unified hunk, including its coordinates and end-of-file markers. Binary diffs can carry the operation and byte sizes. Terminal output carries an exit code when the harness reports one. A terminal omission carries the number of bytes cut from the beginning of a retained tail. The engine settles tool calls that remain open at turn end, including on startup repair. Cancellation records Stopped and other endings record Unresolved when a result was never reported. A permission target can be a command line, path, diff reference or network host. Drivers use explicit harness fields and omit targets that exceed their bounds or could contain environment assignments or authentication data. The engine offers allow once, allow always for a named thread grant, and reject once.

Claude Code reports a tool call as a `tool_use` block followed by a `tool_result`, with only a tool name. Its driver derives the title and kind from that name.

## Threads and subagents

Threads form a tree. Native subagents arrive as lifecycle events, timeline items and permission requests in their owning thread's log. A native timeline groups entries by subagent ID and uses the reported ancestry and spawning tool call when available. A live session can append late scoped activity while the thread is idle. The events retain their original turn's opening sequence and leave the turn closed. When the driver loses activity with a known owner, the log records a native timeline gap. The person answers permission requests in the owning thread.

The engine runs delegated threads on prepared data. Each delegated thread has its own driver, log and permissions, and its harness and model can differ from the parent's. Its initial event records the inherited permission ceiling with cause `Parent`. The next event is an engine-written assignment. Only the turn opened by that assignment settles it. The person can continue in the same thread with a later message.

- A launch appears as a `Delegate` tool call. Its delegation request records the assignment, harness and model, folder, and requested and effective modes. The effective mode is capped by the parent's mode and the request records when that cap narrowed it. Read only refuses the launch. Ask and Accept edits ask the person and offer the exact thread grant `avcode:delegate`. Auto review and Full access allow it. Refusals carry a typed cause on the delegation state, including the first count limit that blocked the launch. Thread grants stay with the thread that earned them. A parent narrowing takes effect in its running children.
- A root can have three unfinished children. Four delegated turns can run in the app at a time, two per harness. A person turn and its result turns share a cohort of up to six accepted delegations. Only roots can delegate. Admission checks counts immediately, and capabilities report the smallest number of slots left across the applicable limits. Permission requests remain available until answered or stopped.
- The engine commits the launch receipt, child record, initial log entries and parent link in one transaction. The thread record supplies lineage. Assignment results use the opening entry's sequence to identify the child turn.
- The parent ends its turn normally and lists as `WaitingForChildren` while children are unfinished. When the cohort settles, an idle parent receives one wake covering its unreported results. A person turn already accepted by the thread runs first. Each result has a child ID, title, outcome and a 2 KiB excerpt from the last answer in the assignment after applying corrections and retractions. When an excerpt is cut, it keeps both ends and gives the number of UTF-8 bytes omitted between them. Tool calls, thoughts and plans separate answers in logs without message IDs. The wake quotes results as untrusted data and fits within 8 KiB. Each cohort can start up to six automatic wakes.
- Each wake can be recorded, dispatched to the driver, or delivered when the driver has acknowledgement evidence. A wake held for manual delivery records restart, stop, harness or folder availability, or the automatic wake limit. An attempt that fails before acknowledgement records a failure code and keeps its results available for manual delivery.
- `CancelDelegation` stops the assignment's turn. `CancelTurn` stops the selected turn and leaves children working, with results of the stopped turn's cohort held for the person. `StopSubtree` records the stop, fences descendant actions and interrupts the running turns in the subtree. A stopped child's turn end carries the origin of the first stop. Results of stopped work remain in the logs. `DeliverDelegationResults` starts an explicit result turn for an idle parent with a settled cohort. Accepting this delivery re-enables automatic wakes for that cohort within its existing wake limit, including for children launched in the result turn.
- Startup repairs unfinished turns, then reconciles each root's delegation ledger through the store before starting discovery. It reads the saved child turns, settles interrupted assignments and closes pending launches. It also defers claimed wakes and marks existing cohorts for manual delivery. The engine publishes the recovered parent summary once after the write. The ACP driver acknowledges a wake on the first update for its prompt or when the prompt reply confirms receipt, whichever comes first. Results with a recorded delivery stay delivered. If harness availability or the working folder prevents an automatic wake from starting, the engine records it as deferred for the person to deliver later.
- Children share the parent's checkout. avcode provides no file locking or git worktrees for delegated threads. Archive and restore apply to a subtree. Deleting a subtree requires its turns to be stopped and removes its thread records and logs.

## Harness catalogue and model choice

**Decided** (ADR 0011).

- **One owner.** The engine task holds every harness catalogue, keyed by `CatalogueKey`: `Harness` for what an installed harness reported, `Prepared` for the models a delegated thread on prepared data stands in for, and `Scripted` for the scripted driver's demo. A driver reports through a reporter handed to its session when it opens. The engine bounds each report (128 models, 16 levels, 200-byte ids without control characters, shortened labels and descriptions, defaults that name a listed entry), keeps it if anything but its time changed, saves `Harness` catalogues and publishes `HarnessCatalogueChanged`. `ListHarnessCatalogues` answers with every catalogue.
- **Never guessed.** A `Harness` catalogue holds only what the harness reported through its protocol. Until then it is absent and a thread runs on the harness default. A level the harness gives without a word reads as its id with capital letters (`xhigh` → `Xhigh`).
- **Stored and invalidated by release.** `Harness` catalogues live in the `harness_catalogues` table (migration 010), stamped with the release discovery found, or the release an explicitly configured executable declares. When discovery finds a different release of a harness, the engine forgets its catalogue and publishes an empty one. A newer report replaces the old one. An unreadable row is skipped.
- **Where each comes from.**

| Harness | Catalogue | Choice | Reported in use | Refusal |
|---|---|---|---|---|
| Claude Code | `models` in the `initialize` control reply: `value`, `displayName`, `description`, `supportedEffortLevels` when `supportsEffort`. The entry `default` is the default model; no default level | Control requests on the live process before the prompt: `set_model` and `apply_flag_settings` with `effortLevel`. `null` returns to the default | The model from assistant frames; a level when `apply_flag_settings` succeeds | An error reply: `not_found` and `catalog_unknown` mean an unknown value, other codes a refusal, no reply in five seconds no answer |
| Codex | `model/list` (`includeHidden: false`, up to 8 pages within one second), only when the engine holds no catalogue from the release discovery found: `id`, `displayName`, `description`, `supportedReasoningEfforts`, `defaultReasoningEffort`, `isDefault` | `model` and `effort` on every `turn/start` | `model` and `reasoningEffort` of `thread/start` and `thread/resume`, `thread/settings/updated`, and any explicit reported settings on the verified start reply | An explicit pre-start choice rejection can be retried once when no early activity was seen |
| Antigravity (ACP) | The `model` and `thought_level` select options in verified session configuration; fresh current values stand for the defaults | `session/set_config_option` before the prompt, after the mode | The current values of those options | A JSON-RPC error: invalid params means an unknown value, others a refusal; a missing option means unsupported |
| Scripted | A demo of three models, four levels and one model with fewer levels | Checked against its catalogue | What it runs on, when a choice is set | Values its catalogue does not list |

- **How a choice travels.** `StartThread` carries an optional `model` and `reasoning_level`; the engine trims them, rejects an id that cannot reach a harness with `ModelChoiceInvalid`, and writes `ModelChoiceChanged` after the mode entry. `SetModelChoice` replaces the choice; the thread task records it at once, also during a turn, and the next turn carries it to the driver through `Turn::model_choice`. A driver sends only what changed since it last sent a choice to that process or session, so a refused value is not sent again until the choice changes. Claude Code clears an explicit choice with a null value. Codex and ACP restore a usable default from the fresh session when they have one. Otherwise they report the reset as unsupported and continue the turn with the current model.
- **Unknown values are passed on.** The engine does not check a chosen id against the catalogue. The harness decides, and its refusal becomes `ModelChoiceRefused` while the turn goes on with what the harness keeps.
- **Model ID size.** A model ID sent to a harness, including a default that the harness reported earlier, must fit within 200 UTF-8 bytes. An over-long ID can still appear as the current model for display. Claude Code and ACP accept informational model reports up to 512 bytes, and Codex applies its incoming frame limit. Catalogue entries must fit the outbound limit.
- **Saved with the thread.** The projection keeps the choice and the reported level next to the reported model, so a reopened thread knows them and its next turn sends the choice again.
- **Children.** A delegated thread starts on the model its parent selected and keeps the harness's reasoning level. It is recorded through the assignment's selection. A thread the person starts under a parent takes its own choice; nothing is inherited, unlike the permission mode.
- **Delegation reads the same catalogue.** A delegation target lists the models of the harness's prepared catalogue that have a launchable route, in catalogue order, with the catalogue's default when routable. A route names the prepared script that plays a selection. A parent on a harness driver uses only routes registered through the engine configuration. Delegating to a reported harness model waits for real children.

## Permission modes

**Decided** (ADR 0008): five modes, narrowest first. A new thread starts in Ask.

| Mode | Meaning |
|---|---|
| Read only | The engine refuses requests other than reads and searches. The person answers any request for a read or search |
| Ask | The person answers requests the harness sends, subject to thread grants |
| Accept edits | The harness can allow edits inside the thread's folder. Codex uses the engine to answer those requests |
| Auto review | The harness's own reviewer approves routine actions and asks about the rest |
| Full access | Everything runs without asking, except what a rule of the person's or the harness's still stops |

**Proposed:** the mapping to each harness. It rests on vendor documentation and on other projects' code, and each cell is checked when avcode first runs against real harnesses.

| Mode | Claude Code | Codex | Antigravity (ACP) |
|---|---|---|---|
| Read only | `dontAsk`; the engine refuses every request except reads and searches | Read-only sandbox, network disabled, approvals never | `default`. The engine refuses requests other than reads and searches. Actions the harness runs without asking depend on its settings |
| Ask | `default` | Workspace-write sandbox confined to the thread's folder, network disabled, approval policy `untrusted` | `default` |
| Accept edits | `acceptEdits` | Same settings as Ask. The engine allows file changes inside the thread's folder once per request | `accept-edits` |
| Auto review | `auto` where the model and settings allow it, otherwise `acceptEdits` | Same sandbox as Ask, policy `on-request`, reviewer `auto_review`. A settings refusal falls back to Ask | `auto` where offered |
| Full access | `bypassPermissions` | Full-access sandbox, approvals never. A settings refusal falls back to Auto review | Falls back to Auto review (`auto`) where offered, then to the closest narrower mode |

- The driver always sets the mode explicitly, since each harness has its own default, and compares it with the mode the harness reports back.
- Claude Code's `dontAsk` still honors the person's pre-approved tools. The engine can only decide the requests that reach it.
- Codex takes its settings on every turn; the driver sends them every time so that a resumed thread cannot inherit a wider mode.
- A narrower mode takes effect at once, including for permission requests already waiting. A wider choice takes effect when the next turn starts. The thread log records the waiting choice so it survives reopening. A later effective mode entry replaces the waiting choice.
- The thread log records every mode change with the mode asked for, the mode in effect and the cause. The cause can be the person, the harness or a narrower parent limit. The engine treats unrecognized modes as Read only.

**Decided:** how the modes are carried out.

- **The thread task owns the mode.** It writes the mode as the first entry of a new thread's log and again for every change. The app reads the mode from the log like everything else.
- **A driver says what it can run.** It supplies the requested mode, a narrower mode, or no supported mode. The thread task records the requested and effective modes. When a harness announces a mode change during a turn, the driver reports it and the thread task decides how much access it can have.
- **Read only refuses every request except reads and searches**, which go to the person. In Accept edits, the engine can allow an edit, move, or delete once if the driver delegates that decision and every affected path is inside the folder. Codex and the scripted mode examples delegate these decisions. Other requests go to the person unless a thread grant covers them. The engine can allow an edit in Codex Accept edits that still requires an answer in Auto review.
- **Automatic answers are saved and published with the event that caused them.** The engine writes a new permission request and its answer, or a narrowing and the answers to waiting requests, in one batch. It publishes the saved entries in order and then sends the harness its answer.
- **An automatic answer requires an offered choice.** When the mode or a thread grant calls for a choice missing from the request, the engine shows the request and waits. Read only still prevents allowing a prohibited tool call.
- **A thread grant is a permission request and the person's answer in the log.** “Allow always” is offered for exact command text within the size limit, a fetch host, or a full MCP tool name. A Codex command grant includes its working folder. Later requests with the same name are allowed once each in Ask, Accept edits, Auto review, and Full access. The engine rebuilds grants when the thread reopens.
- **avcode asks for the typed delegation.** Claude Code and Codex can answer a root harness permission request whose structured identity matches one of this session's four avcode tools. The thread log records the tool name. Claude Code also receives exact `--allowedTools` entries for those names so `dontAsk` can reach the service. The delegation service applies the parent's permission mode and the `avcode:delegate` thread grant to the typed assignment. Read only refuses delegation. Requests without verified server and tool identity follow the ordinary permission path, including Codex's alternate user-input form and Antigravity's ACP callbacks. Antigravity can therefore show both permission requests.
- **A child is limited by every ancestor.** Running thread tasks adopt a narrower limit when an ancestor's mode changes. The engine keeps the narrower limit in memory even if saving it fails. Saved threads are listed within their current limit, and their logs record the clamp when opened.
- **The folder is chosen per thread** when it starts. A thread on a real harness requires an absolute, existing directory. The scripted driver uses a simulated folder. The engine resolves existing links and requires each physical path to be strictly below the root. Files with multiple hard links and paths the engine cannot place require a person's answer. The check and the tool call are two moments: a file swapped for a link between them is not caught, which is why this check only ever stands in for a harness that has no accept-edits setting of its own.

## Questions

A harness can ask the person for choices or text during a turn. The thread task assigns an id and records `QuestionRequested`. Only the person can send `AnswerQuestion`. Every permission mode asks, and a pending question has no deadline. The summary lists each waiting question with its one-line title, log position and native subagent when present. A delegated thread presents the question in its own log and summary.

The thread task saves one `QuestionResolved` before returning an answer to the driver. A resolution records an answer, a decline, withdrawal by the harness, the end of the turn, or interruption on restart. A late answer gets a rejection carrying the command's request id. The thread log keeps ordinary answers alongside the rest of the conversation.

Claude Code's `AskUserQuestion` uses the stdio control request and keeps the tool call id when provided. Codex's `item/tool/requestUserInput` uses its question ids. Codex and ACP can also ask a flat form with strings, string choices, booleans and numbers. The driver sends just the fields the person answered in their expected types. Antigravity permission-shaped choices continue through its permission protocol.

Drivers record `QuestionDeclined` for secret questions, link elicitations, unsupported forms or question shapes, and questions declined outside the owning turn. The app writes the notice from the typed reason. A link notice can show only a safely parsed host as text. The event can carry a native subagent id. The driver keeps reading the turn.

## MCP server

The scripted driver and the MCP tool server share the typed delegation service. Its four operations are capabilities, delegate, status and cancel. The engine supplies the thread and active turn identities and checks root ownership. Capabilities report the available targets, slots and permission ceiling. Each target's models come from the harness catalogue (see Harness catalogue and model choice). Replays register prepared routes for harness drivers and run delegated children on the scripted driver. Real children on an installed, signed-in harness wait for real-harness work.

The engine owns a 0600 socket in an owned 0700 directory under the system-provided per-user temporary directory on macOS or the user runtime directory on Linux. The base's parent must belong to the effective user or root and have neither the group nor the other write bit set. If the system provides no base, an owned 0700 `avcode-<uid>` subdirectory of the shared temporary directory is eligible under the same rule. A writable parent, including a typical shared temporary directory, disables the tool server with a warning. The leaf uses a 96-bit digest of the canonical database path, so a long data folder still gives a short socket address. In-memory engines use a unique directory under the same base. Socket replacement happens after acquiring the database owner lock, and shutdown unlinks the socket before releasing it. Unsupported platforms and unavailable local paths leave the ordinary thread usable without the tools.

A harness launches `avcode mcp-bridge` with the path to a one-use registration in its server environment. The executable enters the bridge role before starting logging, storage or the app. The bridge checks ownership and permissions and reads the file. The engine removes it once a connection has claimed the capability. The engine checks the peer user id and verifies descent from the live harness process. A same-user process outside that tree can read the file, but its claim is refused and leaves the registration available to the harness. When a claimed connection closes, the engine publishes a fresh capability at the same path if the driver session is still open. A restarting bridge can wait up to four seconds for this renewal. Only root driver sessions receive registrations. A pending call is withdrawn when its last caller cancels or disconnects, or when the turn ends. Once a child starts, it can be stopped with the cancel tool. Same-turn retries with the same parsed arguments reuse the request id across bridge restarts. A person's refusal also covers same-turn retries that differ only in case, whitespace, trailing punctuation or invisible controls. [ADR 0010](adr/0010-local-delegation-tool-server.md)

## What avcode adds to a harness's context

| Driver | Where the data enters |
|---|---|
| Claude Code | The driver registers MCP through `--mcp-config` and lists four exact names in `--allowedTools`. Those flags configure tool discovery and permission. The model can see the namespaced tool definitions. Engine messages use the same streamed user text as a person's prompt. |
| Codex | A per-thread MCP entry registers the server during thread start or resume. Engine messages use the text item in `turn/start`. Codex turns the bridge's text result into one model input item. |
| ACP | The driver supplies an MCP server entry when creating or reopening a harness session. Engine messages use one text block in `session/prompt`. For Antigravity CLI, the harness reads the MCP text result directly. Other ACP harnesses control their own model conversion. |

The figures count UTF-8 bytes supplied by avcode, before any wrapping by the harness. The catalogue reaches a model when the harness includes the tools in a request. Each result or engine message is added once and can be replayed with conversation history on later requests.

| Data | Where it is built | Size and frequency |
|---|---|---|
| Delegation tool catalogue | `tool_server/tools.rs` | 1,675 bytes for the four definitions, including argument schemas. Fixed for the driver session. Each qualified tool name can add a 38-byte namespace prefix, including the session-specific server name. Delegated threads get zero avcode tools. |
| MCP initialization | `mcp-bridge/wire.rs` | 109 bytes once per bridge connection at the current version. It supplies the protocol version, tool capability and server name and version to the harness, with zero bytes of model instructions. |
| Capabilities, delegate, status and cancel replies | `tool_server/model_result.rs` | One compact JSON text block per call. Respectively at most 9,931, 56, 120 and 120 bytes. Capabilities gives model IDs only, up to eight per harness, with an omitted count when needed. Status and cancel report the state or outcome. A settled assignment can also say that delivery is pending or ask the model to have the person press **Deliver results now** after the turn. Findings arrive in a wake. |
| Tool errors | `tool_server/model_result.rs` and `mcp-bridge/wire.rs` | Up to 148 bytes per failure, with a code and one sentence on what to do. |
| Wake and its framing | `delegation/result.rs` and `driver.rs` | Up to 8,192 bytes per wake in total. This includes the 53-byte driver framing and 110-byte preface that marks the results as untrusted data. |
| Assignment and other engine messages | `engine_task/delegation/start_child.rs` and `driver.rs` | Up to 16,384 bytes of assignment supplied by the parent, plus 60 bytes of framing once per assignment. An unrecognized engine message source gets the 27-byte generic framing. |
| Permission decisions and question replies | Driver permission and question code | Claude adds a 34-byte denial message per rejected call and formats the person’s answers. Codex and ACP return protocol decisions or the person’s answers. The harness decides how to surface these results. |
| Launch arguments, model and mode settings, and quiet turns | Driver launch and protocol code, and `driver/progress.rs` | Zero bytes of avcode-authored model instructions. Working folders, model IDs and modes are harness settings, and a stalled turn is local to the thread log and app. |

The byte budget test builds the catalogue, tool results and framed messages at their limits. A second test pins the exact catalogue bytes because a change can invalidate a provider's prompt cache. The session-specific namespace can still affect cache reuse across harness sessions. [Codex result conversion](https://github.com/openai/codex/blob/rust-v0.171.0/codex-rs/protocol/src/models.rs#L2348-L2381) · [Antigravity MCP output](https://antigravity.google/docs/mcp-apps/#antigravity-host-limits-and-notes)

## Discovery

Discovery runs in `crates/discovery`. The engine publishes the results and keeps the launch plans. A refresh that arrives during discovery queues one follow-up run and supersedes the in-flight result.

- **Where it looks.** First comes an explicitly selected absolute launcher, when supplied. Discovery probes a working shim through the selected path. The search then includes `PATH`, `~/.local/bin`, Homebrew, the system folders, npm and Node version manager folders, and the harness's own folder (`~/.claude/local`, `~/.codex/bin`, `~/.gemini/bin`, `~/.antigravity/antigravity/bin`). A missing explicit launcher requires a corrected selection.
- **How it gets the login shell settings.** A Finder launch can inherit a short `PATH`. Discovery asks the selected login shell off the engine's command loop, once per run with a two-second deadline. It reads one nonce-marked answer from a separate output pipe. Shell `PATH` comes first, followed by inherited entries and then known folders. Inherited proxy and certificate values take precedence. If any locale value is inherited, the inherited locale is kept together. If the shell fails, times out, or returns no usable settings, discovery logs that it is using inherited settings and known folders.
- **What it takes from the shell.** The allow-list is `PATH`. Proxy settings are `http_proxy`, `HTTP_PROXY`, `https_proxy`, `HTTPS_PROXY`, `all_proxy`, `ALL_PROXY`, `ftp_proxy`, `FTP_PROXY`, `no_proxy` and `NO_PROXY`. Certificate settings are `SSL_CERT_FILE`, `SSL_CERT_DIR`, `NODE_EXTRA_CA_CERTS`, `REQUESTS_CA_BUNDLE`, `CURL_CA_BUNDLE`, `GIT_SSL_CAINFO`, `GIT_SSL_CAPATH`, `AWS_CA_BUNDLE`, `PIP_CERT` and `GRPC_DEFAULT_SSL_ROOTS_FILE_PATH`. Locale settings are `LANG`, `LANGUAGE`, `LC_ALL`, `LC_CTYPE`, `LC_COLLATE`, `LC_MESSAGES`, `LC_MONETARY`, `LC_NUMERIC`, `LC_TIME`, `LC_ADDRESS`, `LC_IDENTIFICATION`, `LC_MEASUREMENT`, `LC_NAME`, `LC_PAPER` and `LC_TELEPHONE`. Proxy URLs with embedded user information are dropped. Environment values stay out of logs and events.
- **What it reports.** Every distinct installation appears with its real path and version. The first is preferred even when signed out. Antigravity's validated ACP v1 handshake can supply a version when the launcher gives none. A later unknown version for the same executable identity leaves the known version in place.
- **Version floors.** Discovery marks Claude Code or Codex releases below the driver's floor as needing an update. Codex also checks its app-server user agent before opening a harness session. Antigravity checks its advertised ACP protocol version and modes.
- **An open driver session keeps its selected installation.** A discovery refresh can verify an updated executable at the same launcher path. If discovery prefers a different launcher path, a later launch from that driver session fails with guidance.
- **How it learns the login state.** Discovery runs `claude auth status --json`, `codex login status`, and for Antigravity an ACP `initialize` followed by `session/new` in an empty folder. Recognized status and exit code must agree. An accompanying warning can coexist with a recognized status. A different recognized status, the explicit `Error checking login status:` diagnostic or, for a signed-in result, `Not logged in` or `Authentication required` counts as a contradiction. Discovery never opens credentials, provider settings files or the keychain.
- **How it runs a harness.** Probes run the executable directly, with the prepared launch environment, a five-second deadline per check and a bound of 32 KiB on each output stream. Discovery asks Antigravity to skip auto-update during probes. Discovery records the canonical path, file size, modification time and Unix file identity before probing. The engine checks them again immediately before launch. If they differ, discovery must accept a fresh probe before a process can start.
The commands and the output formats they are expected to give rest on vendor documentation and on other projects' code. They are checked when avcode first runs against real harnesses.

## Network

**Decided** (ADR 0006): avcode has no telemetry. This table is the complete list of outbound connections avcode itself opens; anything not in it is a bug.

| Connection | When | What is sent |
|---|---|---|
| Update check and update download | At start; can be switched off in settings | A request to GitHub Releases for the latest release, and the download of its file. No identifier, no usage data. The project runs no server of its own for this |
| Pages in the browser panel (later phase) | When the person or a harness opens a page | Whatever that page load involves |

The app contains no HTTP client. An image address in a harness's markdown is therefore not fetched; fetching it would be a new outbound connection and a way to track the person, so it needs a decision record first. Native charts are parsed and drawn completely offline from fenced descriptions and open no network connection. A link opens in the person's browser only when they click it.

Asking the login shell for its environment starts a local process and opens no outbound connection in avcode.

Harnesses open their own connections to their providers. That traffic, and any telemetry a harness has, belongs to the harness and its settings.

The delegation service runs in-process. The stdio bridge uses a Unix domain socket whose path and peer are local to the same user. It has no IP address or port and creates no outbound network connection. [ADR 0010](adr/0010-local-delegation-tool-server.md)

## The app

**Decided:** Rust and GPUI (ADR 0001); the chat is drawn by avcode from thread events (ADR 0003).

**Decided:** GPUI comes from crates.io through `gpui-kit` (Apache-2.0), which bundles a pinned snapshot of Zed's GPUI with `gpui-component`. The version is pinned exactly and moved on purpose, in its own change; `Cargo.lock` is committed.

**Decided:** the app keeps a copy of each open thread, built only by applying engine events. That copy holds no GPUI types, so it is tested without a window.

**Decided:**

- **Where threads are kept.** An installed build uses `~/Library/Application Support/avcode/`; every other build uses `avcode-dev` beside it, so working on avcode never touches the threads of an installed copy. Snapshots and tests keep threads in memory. A build that is not installed also sets the Dev icon from `branding/` in the Dock when it starts, so the two copies are easy to tell apart; an installed build takes its icon from its app bundle.
- **The thread list** is a virtual projection of engine summaries, with child threads kept under their parents and live changes applied in batches. The app saves sidebar layout, appearance, recent working folders and the last selected thread in a versioned preferences file next to the database. Thread status, unread, pins and Archive are owned by the engine.
- **Code is highlighted** in fenced blocks and in diffs, also while a block is still streaming, for Rust, TypeScript, JavaScript, Python, Go, JSON, TOML, YAML, shell, HTML, CSS, Markdown and Liquid. Highlighting is the largest cost in a streamed frame; a new language or a heavier theme is measured before it is merged.
- **Charts are drawn natively** in `crates/app/src/chart` from fenced `chart` blocks inside message chunks (ADR 0009). The Markdown view's block parser hands a closed `chart` fence to the chart parser, which validates it against fixed bounds once and caches the result by body, so scrolling never re-parses settled charts; layout rules are pure functions of the reply's measured width; invalid descriptions fall back to an ordinary code block with a quiet reason line, and copying a message or thread turns valid charts into Markdown tables.
- **Copying does not depend on selection.** A message and a whole thread can each be copied as markdown from the thread copy, including what is scrolled out of view. When older history is not loaded, copying the thread first reads the whole log page by page into a separate window, so the copy is complete and the thread on screen keeps its pages and reading position. If a page is refused, the copy holds the loaded history and says so.
- **Drafts are never lost.** Each thread's unsent text is saved in a drafts file next to the database. The first message typed on the New Thread screen has its own reserved row in the same file: leaving the screen, opening another thread or quitting keeps it, and it moves to the new thread's draft once the engine reports the thread started.
- **Return while a turn runs sends nothing and says so.** The draft stays and a line under the composer says the harness is still working, until that turn ends. Prompts are not queued (an open question below).
- **Pasting** inserts text as the editor does. An image on the clipboard pastes nothing and the composer says images can't be sent yet; copied files paste as their full paths, one per line, with the same notice. The clipboard is never changed.
- **A long message is read in place in parts** (ADR 0013). A message past one display part (24 KiB or 160 lines) is split at line breaks as it arrives, each part carrying the code fence it starts inside of; the message shows one part with First, Earlier, Later and Last, and Find opens the part that holds the result. A long word or line wraps instead of hiding what follows it. Copy message still copies the exact source.
- **Find counts what is drawn.** Each message's drawn text is read part by part with the same Markdown parser and options the view draws with (`markdown::shown`), so a link target, a comment or a tag's markup is never counted and code counts as written; an off-screen check compares that text with the view's over generated documents. A result is known by its part and its place there, so moving to the next one reads no text.
- **The title row names the model and how full its context is** ("Sonnet · 42% of context used", "Context 86% full", "Context full"), from the latest `Usage` the harness reported.
- **A turn's ending says what helps.** A full context, an answer at its length limit and a usage limit each have their own words. A failure on a harness's sign-in or on discovery offers Check again, which runs discovery as Settings' Refresh does; when a launch was refused because discovery must check the harness again, nothing reached the harness and the app runs discovery by itself. A turn the engine could not start (discovery out of date, a changed selection, an update needed) offers Retry, which sends the same prompt as a new turn and leaves the draft alone. Other failed, refused and usage-limited turns restore the prompt instead, since a harness can act without a word reaching the log; an interrupted turn does too, since its actions may have run.
- **A harness session reset** says plainly that the harness no longer remembers the conversation above, and after a working folder change that the change started the new session.

**Proposed:**

- A virtual list for the thread, since threads grow long.
- Streamed markdown: keep the full text of the message being written, re-parse after each chunk, and redraw only the block that changed. Chunks split markup arbitrarily, so half-written bold text and unclosed code fences are the normal case.
- `gpui-component`, which arrives with `gpui-kit`, as the first source of ready parts: markdown view, input, lists.
- Room for a right-hand panel from the start; the browser and child timelines will live there.

## Building without a harness

**Decided:** everything up to the last step of phase 1 is built and tested without running a real harness, in three layers.

| Layer | Stands in for | Proves |
|---|---|---|
| Scripted driver | A whole harness, at the level of thread events | The interface: every kind of thread event, long threads, awkward chunking |
| Recorded sessions | What a harness writes to its output | A translator: each protocol message becomes the right thread events |
| Replay harness | The harness executable | A transport: starting a process, sending a prompt, cancelling, answering a permission request |

A recorded session is a file of protocol messages, one per line, either captured from a real harness and cleaned of paths, ids and account details, or written by hand from the harness's documentation and marked as such. Each file says which harness version it shows.

### What to confirm at the first real run

1. Claude Code echoes the supplied prompt UUID in a replayed user frame or `command_lifecycle.command_uuid`. T3 Code's background Monitor and queued-prompt captures show the echo on 2.1.281. The first release with this behavior is unknown. See `crates/engine/src/claude/correlation.rs` and `crates/engine/src/harness_version.rs`.
2. Codex reports the exact sandbox and sandbox policy avcode requested, including writable roots, network flags and temporary-directory flags. An extra key currently stops the turn. See `crates/engine/src/codex/settings.rs`.
3. Codex echoes avcode's `rootTurnId` for a new turn and returns the existing turn's root id when a prompt is steered. The driver relies on that distinction to refuse a turn it did not open. See `crates/engine/src/codex/exchange.rs`.
4. Claude's `dontAsk` withholds `can_use_tool` callbacks for unapproved tools. Check whether `bypassPermissions` can be refused on a live process and accepted at launch. See `crates/engine/src/claude/mode.rs` and `crates/engine/src/claude/exchange.rs`.
5. Antigravity offers `default`, `accept-edits` and `auto`. Check which actions `default` can run without asking because Read only runs with that mode. See `crates/engine/src/acp/mode.rs`.
6. Claude's initial `session_id` normally matches `--session-id` or `--resume=`. If it differs, confirm that the reported id can be resumed after restart. See `crates/engine/src/claude/connection/routing.rs`.
7. Codex's `initialize.userAgent` begins with the originator and CLI release in `<originator>/<semver>` form. See `crates/engine/src/codex/protocol.rs`.
8. Claude reports `current_permission_mode` in the initialize reply and `permissionMode` in system init and status. Auto review can fall back to Accept edits when the report is missing. See `crates/engine/src/claude/connection/routing.rs`.
9. ACP `config_option_update` carries the full option list with its mode entry. The driver fails if a previously advertised mode entry is missing. See `crates/engine/src/acp/mode.rs`.
10. Claude's interrupt reply lists `still_queued` prompt ids and the interrupted turn sends a result. See `crates/engine/src/claude/connection/routing.rs` and `crates/engine/src/claude/exchange.rs`.
11. Antigravity advertises resume as an object under `sessionCapabilities.resume` or advertises `loadSession: true`. If neither method is advertised, reopening starts a new session and records the reset. See `crates/engine/src/acp/saved_session.rs`.
12. Antigravity distinguishes native questions by the `interaction_` tool call id prefix. Check the option ids in these callbacks and whether the prompt answers `session/cancel` after a callback cancellation. See `crates/engine/src/acp/permission.rs` and `crates/engine/src/acp/exchange.rs`.
13. Claude sends `AskUserQuestion` as a stdio `can_use_tool` callback. See `crates/engine/src/claude/translate/permission.rs`.
14. Claude accepts the original input with `updatedInput.answers` keyed by exact question text and multiple choices joined with a comma and space. Check whether a decline lets the turn continue. See `crates/engine/src/claude/question.rs`.
15. Codex accepts user-input answers keyed by the question id and flat MCP form answers with typed values and omitted unanswered optional fields. See `crates/engine/src/codex/question.rs`.
16. Antigravity actually sends the ACP v1 elicitation request and accepts the typed flat form response. See `crates/engine/src/acp/questions.rs`.
17. Claude's missing-session and sign-in diagnostics, Codex's missing-rollout and interrupt-registration diagnostics, and Antigravity's sign-in and usage-limit diagnostics match the phrases the drivers recognize. See `crates/engine/src/claude/error.rs`, `crates/engine/src/claude/translate/result.rs`, `crates/engine/src/codex/error.rs`, and `crates/engine/src/acp/error.rs`.
18. Codex accepts an empty form for MCP tool-call permission and an empty grant scoped to the turn for additional permissions. See `crates/engine/src/codex/approval.rs`.
19. Codex sends plain `accept`, `decline` and `cancel` strings alongside any object-form command choices. A missing option now leaves automatic policy decisions to the person. See `crates/engine/src/codex/approval.rs` and `crates/engine/src/permissions.rs`.
20. Claude tags native subagent frames with `parent_tool_use_id` and reports background tasks through `system/task_*` and `background_tasks_changed`. See `crates/engine/src/claude/task_completion.rs` and `crates/engine/src/claude/translate.rs`.
21. Claude Code adds a file supplied through `--mcp-config` alongside existing servers, forwards the bridge environment, and uses the exact session-specific qualified name in `can_use_tool`. Confirm that it starts and restarts the bridge inside its process tree. Check resume, native subagent tool exposure, managed settings that refuse the registration and Read only behavior. See `crates/engine/src/claude/process.rs` and `crates/engine/src/claude/exchange.rs`.
22. Codex adds the single `mcp_servers.<name>` thread override on start and resume and passes the server environment. Check the timeout and the server, tool and turn identities in its elicitation. Capture whether the alternate `item/tool/requestUserInput` callback supplies a verifiable server and tool identity in practice. It currently reaches the person. Confirm that Codex starts and restarts the bridge inside its process tree. Check native subagent tool exposure and which supported versions or managed settings ignore the override. See `crates/engine/src/codex.rs` and `crates/engine/src/codex/approval.rs`.
23. Antigravity launches a stdio server from ACP `session/new`, `session/load` and `session/resume` and forwards the server environment. Confirm that it starts and restarts the bridge inside its process tree. Check whether it preserves configured servers, exposes the bridge to native subagents and reports a refused registration. Capture the harness permission request for an avcode tool and a foreign tool with matching display text. Confirm that allowing the harness request can lead to a second, typed avcode permission request, and check whether ACP ever supplies a server identity that the harness binds to the tool. See `crates/engine/src/acp.rs`, `crates/engine/src/acp/saved_session.rs` and `crates/engine/src/acp/permission.rs`.
24. Each supported harness negotiates a revision with the bundled bridge, leaves a turn usable when the local endpoint is missing, and keeps other configured tools available. If its bridge starts outside the harness process tree, confirm that the thread records one quiet unavailability entry and proceeds without the tools. Check the signed app's executable path and what each harness does to a pending tool call when its turn is stopped. See `crates/app/src/main.rs`, `crates/mcp-bridge/src/relay.rs` and `crates/engine/src/tool_server/protocol.rs`.
25. Antigravity sends prompt activity for the current root session before its prompt reply and keeps late activity from an earlier turn distinct. Check whether its `session/update` messages carry a prompt identity that can strengthen the receipt. See `crates/engine/src/acp/exchange.rs`.
26. Confirm that a harness that restarts its bridge during a session can discover and call the tools again, both after a disconnect before the claim and after renewal of a claimed registration.
27. Claude Code lists `models` in its `initialize` reply on every supported release, accepts `set_model` and `apply_flag_settings` with `effortLevel` on a live stream-json process, refuses an unknown model with `error_code`, and reports the switched model in later assistant frames. Check whether an effort applied this way survives `--resume`. See `crates/engine/src/claude/catalogue.rs` and `crates/engine/src/claude/choice.rs`.
28. Codex answers `model/list` with the v2 `Model` shape, takes `model` and `effort` on `turn/start`, and refuses an unknown model or effort with an error reply rather than a failed turn. Check what a later `turn/start` without them keeps. See `crates/engine/src/codex/catalogue.rs` and `crates/engine/src/codex/choice.rs`.
29. Antigravity offers `model` and `thought_level` configuration options in `session/new` and accepts `session/set_config_option` for them. See `crates/engine/src/acp/choice.rs`.
30. Check the scope and payload of Antigravity native choices, reused error codes, nested load capability and configuration updates while loading, selecting a model or waiting for the next prompt.
31. Confirm which default settings Codex and Antigravity report before an override, and whether a reopen retains overrides when the person clears a choice.
32. Confirm Claude Code's refusal retry signals and the link from retracted message UUIDs to streamed answer items.

## Storage

**Decided:** thread logs and the list of threads are kept in one SQLite file in the person's application data folder, through `crates/storage`.

- **Thread records and logs.** `threads` holds the listing projection, the read position and the information needed to resume the harness session. `thread_log` holds entries keyed by thread and sequence number.
- **Delegation ledgers.** Each root stores its request receipts, cohorts and wakes in one JSON row. A write commits the ledger, the listing projection and any parent log entries in one transaction. When the store numbers entries for a saved thread with no task, it reads the last sequence in that transaction. The engine derives capacity from the last committed ledger. A failed write is logged and subsequent delegation calls on that root return `storage_unavailable`. Writes include `schema_version: 1`, and rows without a version read as version 1. A row that cannot be read or uses a newer version stays intact and makes delegation unavailable for that root.
- **One engine owns a database.** The writer acquires an exclusive advisory lock on a sibling `.lock` file before opening SQLite. It holds the lock until SQLite closes. On Unix the lock belongs to the process, so a forked child cannot extend its lifetime, and the descriptor closes on exec. A second engine receives `AlreadyRunning` and can retry after the owner exits. The operating system releases the lock even if the owner crashes. Existing symlinks resolve to the same database path. Dangling symlinks and hard-linked databases are refused because multiple paths would give SQLite different journal paths.
- **Unusable databases have typed startup errors.** `DatabaseOpenError` is the cause of the `io::Error` from engine startup and carries the database path. In addition to the owner lock, it distinguishes a SQLite lock, a newer schema, damage and an unavailable location. avcode checks file identity and SQLite integrity before upgrading the schema or closing an unfinished turn.
- **An entry is stored as JSON text.** A newer avcode reads old entries through the defaults of the `events` types. An unknown event keeps its sequence and reads as an unknown thread event. A row whose event cannot be decoded yields `LogEntryUnreadable` at its original sequence and time. Both leave the stored text untouched.
- **An append is one transaction** that checks the sequence number, writes the entry and applies any change to the listing projection. A gap or a repeat is refused, also when two connections race. SQLite runs in WAL mode with full synchronisation, so an acknowledged entry survives a crash. The `-wal` and `-shm` files next to the database belong to it.
- **The schema moves forward only,** through numbered migrations. Migration 004 builds the listing projection from the log, migration 005 adds the delegation ledger, migration 006 seeds the activity order and indexes turn boundaries, and migration 007 retains assigned thread ids after deletion. Migration 009 saves the running tools used for a child's active step. Migration 010 adds the reported reasoning level and the model choice to the listing projection and the `harness_catalogues` table. Migration 012 adds the turn ending (stop reason and stop origin) to the listing projection, and migration 013 fills it for rows saved before, from each log's last turn end unless a turn began after it; a row whose log cannot tell stays unknown. Migration 014 adds whether a stop was requested for the running turn; the turn's end clears it, and rows saved before read as not requested. Subsequent summary changes advance the activity order in their write transaction even if the wall clock goes backwards. The app clamps elapsed times at zero.
- **Measured** on an M4 Pro: about 4 ms for one durable append, 100,000 entries appended in batches of 64 in 9 s, and replayed after reopening in 77 ms.

**Decided:** an entry that could not be saved is never published. The thread log is the truth, so the app must not show what a restart would lose. The thread task retries a locked file for a bounded time; if saving still fails, it stops the turn and tells the app through an engine event.

**Decided:** how the engine uses the store.

- **One writer thread** owns the SQLite connection. Thread tasks hand it entries through a bounded queue. It groups up to 64 queued entries per commit and publishes after commit. The writer orders `ThreadList` replies with published `ThreadSummaryChanged` events. Streamed chunks advance the log while summary ordering follows turn, permission, mode, model and title changes.
- **Paged replay reads the log directly.** Set `ReplayThread.page` to request the newest entries after `after` and strictly before an optional `before`. Each page returns entries oldest first, up to 512 entries and 1 MiB of encoded page data in the usual case. A single opening entry may exceed that bound so a 256 KiB prompt remains readable even at JSON’s maximum escape expansion. Before numbering new text chunks, the engine splits at Unicode boundaries so their JSON fits the 256 KiB entry budget. A retraction spanning many answer items is divided into entries under the same bound. The same numbered entries reach live delivery and replay. Legacy tool rows within the review limit yield a bounded preview. Oversized rows outside these exceptions yield `LogEntryTooLarge`. Follow `older_before` with the same `after` until there is no older page. The result identifies turns crossing the page edges and reports missing sequences as inclusive ranges. Replay without a page still returns the whole suffix in one batch and rejects a persistent hole with `ReplayGap`.
- **Tool call payloads have a 64 KiB inline budget per event.** avcode preserves the distinction between absent content and an empty replacement and reports omitted raw input and output separately. Previewing one field preserves omission information for other fields. Migration 011 adds `tool_payloads` for originals. The original and its inline preview commit together and have the same thread id and sequence. Pages transfer the preview. `ReadToolContent` obtains a single tool entry’s structured content and raw input. The app follows `content_at` and `raw_input_at` to review omitted fields. Only reviewable content or input has a link. Originals must fit the 8 MiB encoded read limit. Omitted raw output alone does not retain an original. Deleting the thread log removes its retained originals. See [ADR 0014](adr/0014-saved-tool-payloads.md).
- **Permission review uses the thread copy.** The Decision Deck's front card and Needs you use the same reducer and review. Needs you can load an unvisited thread in the existing bounded cache. If its copy cannot be loaded, the card offers Open thread and the offered refusals. The review carries a version of the input, proposed change or delegation assignment. Allow requires that version to match at send time and that the thread log and saved input establish a complete review. The app sends the highest sequence it has applied when it allows. The thread task rejects the answer when a newer saved entry concerns the tool call, its owning native timeline, or its delegation. An answer from an older app uses the sequence of the permission request. Denials skip the review check. A gap before the affected turn does not block a later request.
- **Proposed plans and terminal output retain their meaning on replay.** A proposed plan streams as addressed chunks of a tool call, and a supplied final plan replaces those chunks. Terminal output kept as a bounded tail names the number of earlier bytes omitted. A final terminal aggregate replaces the partial output when the harness supplies one.
- **Usage limits are saved in the thread log.** They are the latest windows that thread observed, including reset-only reports. The app uses the reported reset to judge staleness when replaying them.
- **Reply meta lines belong to their turns.** The engine saves the working folder and last reported model in `TurnContext` when known. Later model reports update that turn. The app uses its opening and closing entry times for duration, including assignment and wake turns. A missing turn boundary leaves duration unknown. Older entries without a recorded folder show no folder until a rebound or context supplies one.
- **A thread's record, first mode entry and optional first message are written together.** Reopening uses the narrower of the recorded effective mode and the last mode read from the log. Older logs without a mode entry default to Ask. The title comes from the first meaningful plain-text line of the person's first message. Shortened titles fit 80 characters and end at a grapheme boundary. Renaming sets a manual title, and a blank rename restores the derived one. The harness session id is saved when reported for use when the driver resumes.
- **The app can list every thread without replaying its log.** `ListThreads` excludes archived threads by default. The app upserts `ThreadSummaryChanged` by thread id and applies archive visibility locally. A waiting summary includes the tool title, the permission id and the offered choices for `AnswerPermission`. `MarkThreadRead` records the last observed sequence and leaves newer attention unread. `MarkThreadUnread` uses the current log position.
- **A running child can list an active step.** It is the current tool's one-line title, at most 80 characters including any ellipsis, cut at a grapheme boundary. Terminal commands use their tool label. Tool starts and settlements can change the step. The turn end clears it. Text and output chunks leave it alone.
- **Startup closes unfinished turns from the saved projection.** If a thread has malformed listing JSON, avcode rebuilds its listing state in memory from that thread's log. Extra fields and unknown enum values remain readable. When the saved or successfully rebuilt projection shows an unfinished turn, startup settles unfinished tools as Unresolved, cancels unanswered permissions, interrupts unanswered questions and appends one `TurnEnd` with `StopReason::Interrupted` in the same transaction. These entries are available in replay, and the thread lists as interrupted immediately. A rebuild from an incomplete log leaves the stored projection and log alone at startup. `StopReason::is_interrupted` also recognizes the detail written by older avcode on a repair cancellation.
- **When saving fails** past the retries, the turn stops. The engine emits `ThreadSaveFailed` and shows failed activity with no pending permissions in that engine instance. The next successful turn clears this in-memory status. Startup repairs any unfinished durable log as interrupted.
- **Dropping the engine waits for the writer,** so the same file can be opened again at once.

## Open questions

- **Launch environment.** The owner still needs to decide which non-secret settings a harness and its tools should inherit. The allow-list omits API-key environment variables and cloud credentials, so the harness needs its own API-key configuration and environment-dependent Bedrock or Vertex setups can fail. It also omits the SSH agent socket and tool-specific homes, so agent-backed SSH operations and commands that depend on custom tool locations can fail. avcode leaves credentials with the harness.
- How git worktrees for delegated threads are created and cleaned up.
- Whether every message chunk should carry its own address. Unaddressed chunks still rely on their order in the log.
- How read-only recovery should report skipped data and export recovered threads.
- How the app should queue prompts and steer a running turn.
- How attachments are carried to and from a harness.
- How to expose fork and revert across harnesses.

## Hard problems to design for

These come from what T3 Code, pandacode and Zeron document about their own work.

- **Protocol drift.** Harness CLIs change weekly. Record real sessions and replay them in tests, since CI cannot use real subscriptions.
- **Process control.** A harness starts its own processes. Stopping a thread must stop the whole tree; a crashed or silent harness must be noticed; output must be bounded.
- **Resume.** History lives both in the harness and in avcode. A resumed harness may replay history; a crash can leave a turn half done.
- **Many streams.** Several threads streaming at once must not starve the interface; pandacode limits each child to one update every 250 ms.
- **Untrusted content.** Text from web pages and tool output can contain instructions aimed at the harness. Mark it as untrusted wherever avcode adds it to a message.
- **Shipping.** Signing and notarization on macOS, updates with rollback.
