# First real Codex run

The owner decides when to cross the phase 1 gate. Start with the checks in `docs/engineering.md` and the prepared Codex replays passing. Use the diagnostic from a foreground terminal. Keep the normal app's harness discovery off for this experiment.

The [write gate unit test](../crates/engine/src/codex/diagnostic/session/client.rs) exercises rejection of a model start during the handshake. The [watchdog unit test](../crates/engine/src/codex/diagnostic/process.rs) exercises the deadline while the protocol caller is still blocked. The [diagnostic replays](../crates/replay-harness/tests/codex_diagnostic.rs) check the refusal when an earlier stage has no saved pass, the outbound traffic of a normal handshake and cleanup of a descendant that ignores TERM.

## Prepare a disposable location

1. Use the official native Codex **0.171.0** binary for this machine. Verify its release asset or package provenance. Choose the absolute path to the native executable. A symlink to that executable is fine. For a package-manager launcher script, locate the native executable it would select and verify that target with the install source. Keep the binary in place through all stages. [Codex 0.171.0 release](https://github.com/openai/codex/releases/tag/rust-v0.171.0)
2. Make a private scratch location outside your projects and their instruction files. Prepare a separate Codex profile there, with the stock OpenAI provider and the login you intend to use. Use the official CLI yourself to establish that login with `CODEX_HOME` pointing at the scratch profile. Keep MCP servers, plugins, hooks, custom endpoints, external-token or gateway sign-in, managed overrides, review models and custom service tiers out of the profile. avcode passes the folder path to Codex. Codex owns sign-in and its profile files. Stop if you cannot verify the profile or the applicable provider scope. [Codex CLI authentication](https://learn.chatgpt.com/docs/auth?surface=cli) and [configuration reference](https://learn.chatgpt.com/docs/config-file/config-reference)
3. Choose a new diagnostic data directory beside that profile. Its parent must already exist. The describe stage creates the diagnostic directory and its empty `work`, `home` and `tmp` subdirectories. Keep `work` empty for the first turn. Use the same paths throughout.

For example, set these variables in the foreground shell, then substitute the absolute paths for your installation. `AVCODE` is the built app executable.

```sh
AVCODE=/absolute/path/to/avcode
CODEX_BINARY=/absolute/path/to/verified/native-codex
SCRATCH="$(mktemp -d)"
CODEX_PROFILE="$SCRATCH/profile"
DIAGNOSTIC="$SCRATCH/diagnostic"
mkdir -m 700 "$CODEX_PROFILE"
```

## Run the stages one at a time

### 1. Describe

```sh
"$AVCODE" codex-diagnostic --binary "$CODEX_BINARY" --data-dir "$DIAGNOSTIC" --codex-home "$CODEX_PROFILE"
```

This is the default when you omit the stage name. It starts no process and costs zero inference. Read the selected and canonical executable paths, the exact argv for the later launches, the working folder and the environment variable names. The child receives fixed values for `PATH` and `LANG`, the prepared `CODEX_HOME` path and scratch directories for `HOME` and `TMPDIR`. Stop if the plan selects a different install or location than you intended.

### 2. Check

```sh
"$AVCODE" codex-diagnostic check --binary "$CODEX_BINARY" --data-dir "$DIAGNOSTIC" --codex-home "$CODEX_PROFILE"
```

This also starts no process and costs zero inference. Confirm the canonical native target and its SHA-256 digest against the install you verified. The check requires an executable file of this machine's architecture owned by you or root. It refuses group/other-writable, set-id and script launchers. The saved identity catches replacement between stages. Stop on an ownership, architecture, digest or provenance discrepancy.

### 3. Handshake

```sh
"$AVCODE" codex-diagnostic handshake --binary "$CODEX_BINARY" --data-dir "$DIAGNOSTIC" --codex-home "$CODEX_PROFILE"
```

This is the first stage that executes the selected binary. It runs bounded `--version` and `login status` probes, then starts `app-server` over stdio. Look for the pinned release, the intended login class, the `avcode/0.171.0` identity and a clean exit after `initialized` and a brief idle interval. The process has a hard zero-turn budget and an eight-second app-server deadline. Each probe has a five-second deadline. Expected inference is zero. Codex may contact the provider for metadata.

Inspect `handshake.ndjson` in the diagnostic directory. A passing trace has only `initialize` and `initialized` as outbound RPCs and ends with exit code zero. Stop on a different Codex home, login, release, client name, unexpected model work, unexpected child process, deadline, or setup failure. If signed out, sign in with the official CLI in the scratch profile and start the stages in a fresh diagnostic directory.

### 4. One turn

Choose a low-cost model and its lowest suitable reasoning level from what Codex offers for that profile. Supply one short, synthetic prompt.

```sh
"$AVCODE" codex-diagnostic one-turn --binary "$CODEX_BINARY" --data-dir "$DIAGNOSTIC" --codex-home "$CODEX_PROFILE" \
  --model "$MODEL" --reasoning "$REASONING" --deadline-seconds 30 \
  --prompt 'Reply only: OK. Do not use tools.'
```

The command checks login again, repeats initialize on the same release, checks the first catalogue page for the chosen pair and opens a fresh thread in Read only. Only after the working folder, sandbox, policy, reviewer and OpenAI model route agree does it send one `turn/start`. The diagnostic uses a separate engine path with no tool server, recovery or wakes. The deadline covers both executable invocations in this stage. At the deadline, the watchdog sends TERM to the process group and escalates to KILL after a short grace period.

Inspect `turn-1.ndjson` and `stages.json`. Look for one completed write of `turn/start`, the same root alias in the request, response and terminal report, a nonempty answer and a clean exit. A single app-server turn can use multiple provider requests and more tokens than the visible prompt and answer. There is no provider-token or dollar cap. Use the numeric counters when Codex reports them and treat missing counts as unknown. A local process kill cannot undo work already admitted by the provider.

## When a stage stops

Read the stage's terminal record and keep the diagnostic directory for review. An `out_attempt` line precedes the write. A `write_complete` line means the complete frame was written. An `admission_confirmed` line requires Codex's matching root reply. An `uncertain` receipt means that Codex may already have accepted the prompt, even when avcode has no reply. Review the scratch profile using the official CLI and check any observed provider usage before deciding what to do. If you explicitly authorize another prompt after that review, invoke `one-turn` with a new deliberate prompt and `--acknowledge-uncertain`. It gets its own trace and leaves the previous receipt in place. The same directory allows only one such replacement attempt. An accepted or completed receipt closes this experiment.

Stop on any permission or question request, tool activity, model reroute, missing acknowledgement, settings mismatch, usage limit, extra turn, failed shutdown or recorder cap. The diagnostic refuses these paths or stops the local group. A failed preflight requires a fresh diagnostic directory before any further experiment. Keep the successful first run focused on one turn. Permission grants, stop mid-turn, resume, long output and MCP exercises are separate owner decisions.

The private trace files are capped at 512 KiB each. Each stage stops at 32 MiB of total wire traffic or a 1 MiB frame. The trace keeps direction, elapsed time, byte lengths, safe protocol literals and aliases for identifiers. Open-ended payloads, including the prompt, response text, paths, unknown fields, raw probe output and stderr, are represented by lengths or aggregate lengths. The recorder never opens the Codex profile or writes arbitrary wire strings. The files still reveal timing, activity and resource use. Review them before sharing. The normal app never enables this recorder.
