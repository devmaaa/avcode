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
Finding the harnesses already installed on the machine and checking that each is signed in, without asking the person for anything.
_Avoid_: setup, detection, onboarding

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

**Thread event**:
One thing that happened in a thread, in avcode's own harness-independent form: a text chunk, a change to a tool call, a permission request, the end of a turn.
_Avoid_: message, update, notification

**Thread log**:
The ordered, numbered record of every thread event in a thread. It is what avcode saves and what a thread is redrawn from.
_Avoid_: history, transcript

**Thread summary**:
The saved listing information for a thread, including its title, turn activity, pending permissions and questions, and whether it is unread. The app can use it without opening the thread log.

**Active step**:
The one-line tool title shown while the tool is running in a child thread. A terminal command uses its tool label so the summary carries no shell command or environment values.

**Tool call**:
One action a harness performs during a turn, such as reading a file, editing one or running a command. It has a status and a result.
_Avoid_: tool use, action, function call

**Chart**:
A native GPUI visual (bar, line, area, pie, donut or stat row) drawn from a small JSON description inside a fenced `chart` block in a harness's reply.
_Avoid_: widget, embed, card

### Control

**Permission request**:
A harness asking to allow or reject one tool call. The person, the permission mode or a thread grant can answer.
_Avoid_: approval, confirmation, prompt

**Permission target**:
A command line, path, diff reference or network host reported for a permission request.

**Question request**:
A harness asking the person for one or more choices or pieces of text. The person answers or declines it.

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
A person's "allow always" answer for an exact command, a fetch host or a full MCP tool name. It allows matching requests one at a time within the thread's permission mode.
_Avoid_: permanent approval, harness rule

### Subagents

**Subagent**:
Either a native subagent or a delegated thread. Say which one whenever the difference matters.

**Native subagent**:
A helper that a harness spawns inside its own harness session. avcode shows it and cannot message it.
_Avoid_: child agent, worker, task

**Native timeline**:
A read-only view of one native subagent's activity, drawn from entries in the owning thread's log.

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
The handoff of a recorded wake to the driver. A driver receipt marks delivery after the harness accepts the prompt.

**Subtree stop**:
A person's command to record and interrupt work in a thread and its descendants together.

**Stop origin**:
The first stop that reached a child turn. It can come from a subtree stop, a cancelled delegation or the person stopping the turn in the child.

**Working folder**:
The directory a thread gives its harness. Rebinding it keeps the thread and log and clears the saved harness session.
