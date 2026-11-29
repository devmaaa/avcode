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

**Command**:
A request the app sends to the engine, such as starting a thread, sending a message or answering a permission request. The engine answers with engine events.
_Avoid_: action, request, call

**Engine event**:
Anything the engine tells the app: a thread event with its thread and sequence number, or engine-wide news such as a discovery result.
_Avoid_: message, notification, update

**Scripted driver**:
A driver that plays a prepared script of thread events instead of running a harness. Used by tests and for interface work.
_Avoid_: mock, fake harness, stub

### Conversations

**Thread**:
One conversation in avcode, bound to one harness and one model. Threads form a tree: a thread may have child threads.
_Avoid_: chat, session, conversation

**Harness session**:
The harness's own record of a conversation, which a thread resumes by its id.
_Avoid_: session (unqualified), thread

**Turn**:
One message from the person and everything the harness does until it stops and waits again.
_Avoid_: run, request, step

**Thread event**:
One thing that happened in a thread, in avcode's own harness-independent form: a text chunk, a change to a tool call, a permission request, the end of a turn.
_Avoid_: message, update, notification

**Thread log**:
The ordered, numbered record of every thread event in a thread. It is what avcode saves and what a thread is redrawn from.
_Avoid_: history, transcript

**Tool call**:
One action a harness performs during a turn, such as reading a file, editing one or running a command. It has a status and a result.
_Avoid_: tool use, action, function call

### Control

**Permission request**:
A harness asking the person to allow or reject one tool call.
_Avoid_: approval, confirmation, prompt

**Permission mode**:
The person's standing choice of how much a thread's harness may do without asking.
_Avoid_: access mode, approval policy, runtime mode

### Subagents

**Subagent**:
Either a native subagent or a delegated thread. Say which one whenever the difference matters.

**Native subagent**:
A helper that a harness spawns inside its own harness session. avcode shows it and cannot message it.
_Avoid_: child agent, worker, task

**Delegated thread**:
A child thread that avcode starts because the parent thread's harness asked for it. It may use a different harness and model than its parent.
_Avoid_: worker, task, sub-chat
