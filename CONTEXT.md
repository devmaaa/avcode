# avcode

avcode is a desktop app that lets a person run and supervise several coding agents in one place. This glossary fixes the words the project uses for the things it controls and the things it shows.

## Language

### Who does the work

**Harness**:
A coding agent program with its own agent loop, tools and login, such as Claude Code, Codex or Antigravity. avcode controls harnesses; it is not one.
_Avoid_: agent (for the program), backend, CLI

**Provider**:
The company whose account and models a harness uses: Anthropic, OpenAI, Google.
_Avoid_: vendor, harness

**Subscription login**:
A harness signed in with the person's own consumer or team plan, as opposed to an API key.
_Avoid_: OAuth, account, credentials

**Discovery**:
Finding installed copies of the enabled harnesses and checking whether avcode can use each one.
_Avoid_: setup, detection, onboarding

**Readiness**:
The engine’s current decision about whether avcode can launch a harness, with the selected installation and its release, required release, and sign-in state when known.

**Installation pin**:
The person’s choice to use a particular harness installation at its absolute launcher path.

**Model**:
The language model a harness runs a thread on, named by the id the harness takes back. avcode knows only the models a harness reported.
_Avoid_: LLM, engine

**Reasoning level**:
How long a harness lets its model think, as one of the steps the harness offers, such as Low, Medium, High or Max. Shown with a Pip Meter.
_Avoid_: effort (except when quoting a harness's own field), thinking budget, thought level

**Harness catalogue**:
The models and reasoning levels one harness offers, its defaults and which levels each model takes, exactly as the harness reported them through its protocol. It is empty until the harness reports. A change in the selected file, release or observed sign-in can make the saved choices stale. avcode ships no list of a provider's models.
_Avoid_: model list, model registry

**Model choice**:
The person's choice of model and reasoning level for a thread. Either can be left to the harness default. A change takes effect with the next turn, and what the harness then reports in use is shown as the truth.
_Avoid_: override, model selection (a delegation's harness and model)

### The parts of avcode

**Engine**:
avcode without its interface. It owns threads, drivers and the harness processes.
_Avoid_: core, server, daemon, backend

**App**:
The desktop interface a person uses. It is a client of the engine.
_Avoid_: UI, frontend, client

**Driver**:
The part of the engine that speaks one harness's protocol and turns it into thread events.
_Avoid_: adapter, backend, connector, provider

**Process journal**:
The private file next to the database that records the operating system identity and owning thread of each live harness process. Startup uses it to verify and stop a process lost during a crash.

**Codex diagnostic**:
The owner-run stages that describe and check one Codex install, verify a handshake and allow one explicit turn under a deadline. They use a private folder and save a redacted wire trace.

**Tool server**:
The engine's local MCP endpoint for calling the delegation service during a running turn.

**Bridge**:
The stdio role of the avcode executable that relays MCP messages between a harness and the tool server.

**Session capability**:
The random local value that binds a bridge connection to one driver session and its thread.

**Registration**:
The session-scoped declaration that tells a harness how to start the avcode bridge.

**Command**:
A request the app sends to the engine, such as starting a thread, sending a message or answering a permission request. The engine answers with engine events.
_Avoid_: action, request, call

**Engine event**:
Anything the engine tells the app: a thread event with its thread and sequence number, or engine-wide news such as a discovery result.
_Avoid_: message, notification, update

**Scripted driver**:
A driver that plays a prepared script of thread events instead of running a harness. Used by tests and for interface work.
_Avoid_: mock, fake harness, stub

**Recorded session**:
A file of one harness's protocol messages, one per line, captured from a real run and cleaned, or written by hand. Translators are tested against it.
_Avoid_: fixture, transcript, dump

**Replay harness**:
A stand-in executable that plays a recorded session in place of a real harness, so a driver's transport can be tested without a subscription.
_Avoid_: mock, fake CLI, stub

### Conversations

**Thread**:
One conversation in avcode, bound to one harness and one model. Threads form a tree: a thread may have child threads.
_Avoid_: chat, session, conversation

**Harness session**:
The harness's own record of a conversation, which a thread resumes by its id.
_Avoid_: session (unqualified), thread

**Turn**:
One opening message from the person or engine and everything the harness does until it stops and waits again.
_Avoid_: run, request, step

**Output hold**:
A pause in reading harness stdout while the recorder catches up on translated thread events. Stop and the control writes stay available. Silence deadlines pause until reading resumes.

**Stalled turn**:
An open turn that has received no owned harness progress for 90 seconds and is not waiting for the person. Owned progress clears the indication. Stop remains available.

**Unconfirmed prompt**:
An opening message that may have reached the harness before avcode could verify which prompt the harness took up. The thread records the uncertainty and the person decides whether to send another message.

**Turn context**:
The working folder and last verified model saved with a turn’s opening.

**Answer item**:
The addressed text of one harness reply item. An answer correction replaces its text. A retraction withdraws it before a retry.

**Context compaction**:
A harness replacing parts of its conversation context with a retained summary. It can report when compaction started, its result and the summary it kept.

**Usage limit**:
An account usage window or a reported stop for reaching a limit. A usage window may include a reset time and the percentage used. Token counts and context occupancy are usage figures.

**Thread event**:
One thing that happened in a thread, in avcode's own harness-independent form: a text chunk, a change to a tool call, a permission request, the end of a turn.
_Avoid_: message, update, notification

**Thread log**:
The ordered, numbered record of every thread event in a thread. It is what avcode saves and what a thread is redrawn from.
_Avoid_: history, transcript

**Row frame**:
The independently compressed body of one saved thread event or tool original. Its codec and decoded size let the store verify and read it on its own.

**Store compaction**:
The one SQLite rebuild that returns free pages to the filesystem after a thread store upgrade.

**Projected item**:
The current committed form of one item derived from a thread log, such as an answer segment, a tool call or a question request. It keeps the address where the item first appeared.

**History window**:
The bounded portion of a thread log the app keeps for reading. It loads an adjacent page at either edge. The live tail can advance while the reading position stays further up the log.

**Engine notice**:
A thread log entry about an engine observation that needs the person's attention without starting or ending a turn.

**Thread summary**:
The saved listing information for a thread, including its title, turn activity, pending permissions and questions, and whether it is unread. The app can use it without opening the thread log.

**Thread control facts**:
The saved facts the engine uses to reopen a thread or recover after an interruption, including its permission modes, grants, native ownership and unfinished work. The thread record carries their format version and the last sequence applied.

**Active step**:
The one-line tool title shown while the tool is running in a child thread. A terminal command uses its tool label so the summary carries no shell command or environment values.

**Tool call**:
One action a harness performs during a turn, such as reading a file, editing one or running a command. It has a status and a result.
_Avoid_: tool use, action, function call

**Tool payload**:
The structured content and raw input and output of a tool call or update. A large payload has an inline preview in the thread log and an original saved at the same sequence for review.

**Mend step**:
Making the text received so far of a streaming reply's last block into the Markdown drawn for it: a construct still open at the end draws without the markers that would vanish once it closes. The stored source is never changed.
_Avoid_: repair, fix-up, auto-close

**Chart**:
A native GPUI visual (bar, line, area, pie, donut or stat row) drawn from a small JSON description inside a fenced `chart` block in a harness's reply.
_Avoid_: widget, embed, card

### Control

**Uncertain admission**:
A diagnostic turn may have reached Codex before avcode could confirm the matching root turn reply. Its saved receipt requires the person to review possible work and explicitly authorize another prompt.

**Permission request**:
A harness asking to allow or reject one tool call. The person, the permission mode or a thread grant can answer.
_Avoid_: approval, confirmation, prompt

**Permission description**:
A driver's account of whether a permission request identifies its tool and defines the action, scope and input completely. An undescribed request can still be refused.

**Permission target**:
A command line, path, diff reference or network host reported for a permission request.

**Withheld input**:
The part of a waiting permission request's tool payload that its log entry left out for size. The app reads it back from the saved original before the request can be allowed; until then, and when it cannot be read back, the request can only be refused.

**Waiting limit**:
At most 64 permission requests wait in one thread. One more is refused at once with the harness's refusing answer and recorded; the thread shows one line counting the requests declined in the turn. A delegated launch refused this way tells the parent's model it hit a limit, not that the person declined.

**Allow rule**:
The one decision every way of allowing a permission request asks (the deck card, its shortcuts, Needs you, the send guard): the request can be allowed only when its permission description is complete, its thread copy is current for the request, its input is whole or read back whole, and all of it has been shown in this session at the same version. A scrollable review is shown when it holds the whole input and the person reaches the last row in the current layout. An end jump counts. A delegated launch uses the full assignment. Not knowing counts as not complete. Refusing never asks the rule.

**Question request**:
A harness asking the person for one or more choices or pieces of text. The person answers or declines it. An asynchronous question can stay open between turns on its owning harness connection.

**Question resolution**:
The saved outcome of a question request, including the person's answer when provided.

**Question decline notice**:
The thread entry avcode writes when it declines a harness question before asking the person.

**Permission mode**:
The person's standing choice of how much a thread's harness may do without asking. One of five, narrowest first: Read only, Ask, Accept edits, Auto review, Full access.
_Avoid_: access mode, approval policy, runtime mode

**Effective permission mode**:
The permission mode in force after accounting for what the harness can run and the modes of any ancestor threads.
_Avoid_: selected mode (for a choice waiting to take effect)

**Thread grant**:
A person's Allow in thread answer for an exact command, a fetch host or a full MCP tool name. It covers matching requests already waiting and later matching requests within the thread's permission mode.
_Avoid_: permanent approval, harness rule

### Subagents

**Subagent**:
Either a native subagent or a delegated thread. Say which one whenever the difference matters.

**Native subagent**:
A helper that a harness spawns inside its own harness session. avcode shows it and cannot message it.
_Avoid_: child agent, worker, task

**Native timeline**:
A read-only view of one native subagent's activity, drawn from entries in the owning thread's log.

**Native task link**:
The saved association between a harness task and its native timeline, scoped to the owning harness session. It lets avcode put resumed activity in the same timeline after a reconnect.

**Native timeline gap**:
A log entry identifying a native subagent whose activity is incomplete and the reason avcode could not retain it.

**Delegated thread**:
A child thread that avcode starts because the parent thread's harness asked for it. It may use a different harness and model than its parent.
_Avoid_: worker, task, sub-chat

**Delegation**:
One request by a parent thread to start a child thread and collect the outcome of its initial assignment.

**Assignment**:
The engine-written opening message in a delegated thread and the work of the turn it opens.

**Cohort**:
The delegations accepted during one turn of the person and any result turns that follow from it.

**Wake**:
A turn opened by an engine-written message containing the unreported results of a settled cohort.

**Wake dispatch**:
The stage at which a saved wake may reach the harness. A wake is delivered when the harness acknowledges its input.

**Unconfirmed wake**:
A wake that may have reached the harness before avcode received an acknowledgement. Resending it may give the harness the same results twice.

**Subtree stop**:
A person's command to record and interrupt work in a thread and its descendants together.

**Stop origin**:
The first stop that reached a child turn. It can come from a subtree stop, a cancelled delegation or the person stopping the turn in the child.

**Stop request**:
The fact, in a thread's own log and summary, that a stop reached its running turn, whoever asked for it: the person, the parent's cancel, a subtree stop. The engine writes it once per turn, and the turn's end clears it. The sidebar, the Agents shelf and the Recessed Well read it as Stopping.
_Avoid_: stopping state (the parent's record of a delegation)

**Turn ending**:
How a thread's last turn ended: its stop reason and, when a stop reached it, its stop origin. The thread summary keeps it, so the sidebar, the Agents shelf and the Recessed Well say the same of a delegated thread (Done, Cancelled, Failed, Limit reached, Declined, Interrupted) without opening its parent. An upgrade fills it from the thread log; a summary whose log cannot tell reads as Ended.
_Avoid_: outcome (the parent's record of a delegation), result

**Working folder**:
The directory a thread gives its harness. Rebinding it keeps the thread and log and clears the saved harness session.

### The interface

**Recessed Latch**:
The selected row's look in the sidebar and the Settings window: a sunken well with an inner shadow, no coloured bar.

**Recessed Well**:
The machined inset in a parent thread that shows one cohort of delegated threads: a header with the meter and the count, and a row per delegated thread that opens it.
_Avoid_: cohort card, subagent list

**Harness mark**:
The small glyph of a harness in its brand colour, always beside its name or in a row that names it.
_Avoid_: logo, harness icon

**Press**:
How a button or row answers the pointer and the keyboard: its face fades between rest and hover, and sinks under a press (a button to 96 %, a row to 99 %) with the pressed inset shadow, as the approved prototype's do. The click acts at once; the press only shows it.
_Avoid_: active state, click animation

**Meta line**:
The quiet line above the first reply of a turn: who answered (the model, or the harness while no model is known) and the working folder; hovered, how long the turn took.

**Message part**:
One bounded piece of a long message (at most 24 KiB or 160 lines), shown in place with the way to the message's other parts. A part that starts inside a code fence carries the fence's opening line.
_Avoid_: page (for history pages), chunk (for streamed text)

**Tool strip**:
A closed group of tool calls in the conversation: one rounded line with the terminal mark and the group's summary, which opens in place to the calls it holds.

**Dock**:
The floating composer at the bottom of a thread, with the Decision Deck above it and its quiet lines under it. The thread scrolls at full height behind it.
_Avoid_: input area, footer

**Decision Deck**:
The stack of cards over the composer: every waiting permission request and question request of the thread, and at most one open shelf in front of them. Only the front card takes an answer.
_Avoid_: takeover, queue, modal

**Peek strip**:
The one line a card behind the front one shows above it: what it is and who asks. Choosing it only brings the card to the front.
_Avoid_: tab, banner

**Tucked bar**:
The Decision Deck folded into one bar over the composer, saying how many decisions wait. It never answers; it opens the deck again.
_Avoid_: folded strip, mini card

**Constructor Dock**:
The dock's shelves, one open at a time as the Decision Deck's front card: harness and model, permission mode, agents, and the working folder on the New Thread screen.
_Avoid_: drawer, popover, menu

**Shelf**:
One module of the Constructor Dock, opened by its trigger in the composer's bar.

**Agents shelf**:
The shelf that lists a thread and its delegated threads (a delegated thread lists its parent's), each opening its thread.
_Avoid_: agent picker, subchat list

**Pinned model**:
A model the person starred on the harness shelf, kept with their preferences. The shelf's Pinned tab lists the pinned models of every harness that still reports them.
_Avoid_: favourite, bookmark

**Pip Meter**:
A row of small pips showing a level out of a few, such as reasoning effort, always beside the word for the level.
