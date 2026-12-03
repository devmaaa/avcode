---
status: accepted
---

# The harness catalogue and the model choice

The approved composer design lets the person pick a model and a reasoning level per harness. Each harness can list its models and take a choice, but each does it differently, and model names change faster than avcode releases. The delegation service already had its own list of prepared targets.

## Decision

1. The engine keeps one set of harness catalogues, keyed by an installed harness, a prepared stand-in for a harness, or the scripted driver. A catalogue for an installed harness holds only what that harness reported through its protocol: avcode ships no list of a provider's models, and before a report the app offers the harness default.
2. Drivers report through a reporter handed to their session. The engine bounds the report, saves catalogues of installed harnesses in SQLite stamped with the release, and publishes changes as engine events. Discovery finding a different release drops the saved catalogue.
3. A driver asks for a catalogue only when the harness does not volunteer one and the engine holds none from the current release (Codex `model/list`). Claude Code's `initialize` reply and an ACP session's configuration options are read as they arrive.
4. The model choice is a thread log entry written by the engine. It takes effect with the next turn. Each driver passes it the way its harness's own protocol does: Claude Code's `set_model` and `apply_flag_settings` control requests on the live process, Codex's `turn/start` fields, ACP's `session/set_config_option`. A refusal becomes a thread event and the turn goes on.
5. The engine does not check a chosen id against the catalogue: the harness is the judge, and an id it has not listed yet still reaches it. Ids that cannot be passed to a process are rejected.
6. Delegation targets are computed from the prepared catalogues and the routes the engine can launch. Their wire shape is unchanged.

## Considered options

- **A shipped list of models per provider.** Wrong within weeks, and a guess presented as fact.
- **Claude Code's `--model` and `--effort` launch flags.** Documented, but they act only at launch: a change mid-thread would need a new process, and an unknown model fails the first request instead of being refused. The control requests serve the first turn and every later change the same way.
- **Editing a harness's configuration file to set its model.** Changes the person's other sessions and outlives avcode. Not done.
- **Asking every harness for its catalogue on every launch.** Costs a request per process and churns the replay protocol; a release-stamped saved catalogue is enough.
- **Keeping the delegation catalogue separate.** Two lists of the same models would drift.

## Consequences

- A fresh installation offers only the harness default until each harness has run once.
- A warm Codex or ACP session returns to a value verified in fresh configuration before any override. If a default was not established, the driver reports that the reset is unsupported. A start acknowledgement alone does not confirm the selected model.
- The request shapes for Claude Code's control requests, Codex's `model/list` and ACP's configuration options are confirmed at the first real run (architecture, items 27 to 29).
