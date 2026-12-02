---
status: accepted
---

# Five permission modes, the same on every harness

A thread has one of five permission modes, ordered from narrowest to widest: **Read only**, **Ask**, **Accept edits**, **Auto review**, **Full access**. A new thread starts in Ask. The labels mean the same thing whichever harness the thread runs on, because threads on different harnesses sit side by side and a child thread may never have a wider mode than its parent. Each driver maps the mode to its harness's own settings, and the engine enforces what a harness cannot.

Rules that go with the modes:

- **Narrower, never wider.** When a harness cannot run a mode, the thread falls back to a narrower one and the thread log says which was asked for and which is in effect. If no narrower mode can run, the command is rejected.
- **Read only requires verified enforcement.** Antigravity’s default mode can bypass avcode’s callbacks when harness settings already allow an action. avcode shows Read only as unavailable there. A stored Read only thread cannot send a prompt until an allowed mode is explicitly selected, and a child with a Read only ceiling cannot start on that harness.
- **The harness cannot widen its own mode.** The engine holds a running harness to the thread's effective mode and stops a process whose mode it cannot hold.
- **A wider choice waits for the next turn.** The thread log preserves the waiting choice across restarts. A later effective mode entry replaces it.
- **The engine answers for the mode only where it supplies the policy.** In Read only it refuses requests other than reads and searches. In Accept edits it can allow an edit, move, or delete once when the driver delegates the decision and every affected path is strictly below the working folder. A file with multiple hard links counts as outside. Other requests reach the person unless a thread grant covers them.
- **Allow in thread creates a standing thread grant.** Its control names the exact match: a command within the size limit, a fetch host, or a full MCP tool name. Codex command grants also cover the working folder. In Ask, Accept edits, Auto review, and Full access, the engine answers later matching requests without showing them and immediately answers matching requests already waiting that offer Allow once. The control shows how many other waiting requests it will answer. The harness receives one allow-once answer per matching request.
- **Automatic answers and the events that cause them share one save.** The engine publishes those entries together before answering the harness.
- **Planning is not a permission mode.** It is a separate choice of how the harness works.

## Considered options

- **Passing through each harness's own modes** (Zed). Exact for one harness, but a thread list would mix three vocabularies and "never wider than the parent" would have no meaning across harnesses.
- **Four modes without Read only** (T3 Code). Read only is the mode a person wants for a first look at a strange repository, and Codex enforces it through the operating system.
- **Full access as the default** (T3 Code, pandacode). Faster to a first result, but a person who has not chosen it should not find their files changed. Anthropic and Google both reserve their widest mode for isolated environments.

- **Re-ask for every matching request already waiting.** This would apply two different rules to the same standing grant based on when a request arrived and require another answer for each request the person has already chosen to cover.

## Consequences

- The same label does not reach the same things on every harness. Codex runs commands inside an operating-system sandbox in every mode but Full access; Claude Code has none by default. The interface says what the mode means on the thread's harness.
- The order is total by label and within one harness, not by actual reach across harnesses. A child thread on another harness is limited by label; this is revisited when delegated threads are built.
- The mapping to harness settings rests on documentation and on other projects' code until avcode runs against real harnesses. It lives in `docs/architecture.md`, where it can change without reopening this decision.
- Every mode sits on top of the person's own harness settings, which avcode does not read. "Ask" means "asks, except for what your harness settings already allow".
- The order limits how much access a child can request. A wider mode can still send a request for an action the engine answers in a narrower mode, such as a Codex edit in Auto review.
