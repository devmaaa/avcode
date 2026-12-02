# First real Codex run

The owner decides when to cross the phase 1 gate. Start with the checks in `docs/engineering.md` and the prepared Codex replays passing. Use the diagnostic from a foreground terminal. Keep the normal app's harness discovery off for this experiment.

The [write gate unit test](../crates/engine/src/codex/diagnostic/session/client.rs) exercises rejection of a model start during the handshake. The [watchdog unit test](../crates/engine/src/codex/diagnostic/process.rs) exercises the deadline while the protocol caller is still blocked. The [diagnostic replays](../crates/replay-harness/tests/codex_diagnostic.rs) check the refusal when an earlier stage has no saved pass, the outbound traffic of a normal handshake and cleanup of a descendant that ignores TERM.

## Prepare a disposable location

1. Use any official native Codex release avcode accepts, including a supported build bundled with a provider’s desktop app. Give the diagnostic the absolute path to the native executable that the launcher on `PATH` resolves to or selects. A symlink to the native executable is fine. Verify the target against its install source. A bundled executable can change when the desktop app updates. If the diagnostic reports a changed release or executable, verify the new target and start with Describe in a new diagnostic directory. If avcode refuses the release, use the separate-folder install below. [Which Codex is used](#which-codex-is-used)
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

This is the default when you omit the stage name. It starts no process and costs zero inference. Read the selected and canonical executable paths, the release requirement, the exact argv for the later launches, the working folder and the environment variable names. To require a specific supported release, add `--require-version VERSION` to every stage. The child receives fixed values for `PATH` and `LANG`, the prepared `CODEX_HOME` path and scratch directories for `HOME` and `TMPDIR`. Stop if the plan selects a different install or location than you intended.

### 2. Check

```sh
"$AVCODE" codex-diagnostic check --binary "$CODEX_BINARY" --data-dir "$DIAGNOSTIC" --codex-home "$CODEX_PROFILE"
```

This also starts no process and costs zero inference. Confirm the canonical native target and its SHA-256 digest against the install you verified. The check requires an executable file of this machine's architecture owned by you or root. It refuses group/other-writable, set-id and script launchers. The saved identity catches replacement between stages. Stop on an ownership, architecture, digest or provenance discrepancy.

### 3. Handshake

```sh
"$AVCODE" codex-diagnostic handshake --binary "$CODEX_BINARY" --data-dir "$DIAGNOSTIC" --codex-home "$CODEX_PROFILE"
```

This is the first stage that executes the selected binary. It runs bounded `--version` and `login status` probes, then starts `app-server` over stdio. Look for the observed release, the intended login class, the `avcode/<observed release>` identity and a clean exit after `initialized` and a brief idle interval. A passing handshake saves the observed release in `stages.json`. The process has a hard zero-turn budget and an eight-second app-server deadline. Each probe has a five-second deadline. Expected inference is zero. Codex may contact the provider for metadata.

Inspect `handshake.ndjson` in the diagnostic directory. A passing trace has only `initialize` and `initialized` as outbound RPCs and ends with exit code zero. Stop on a different Codex home, login, release, client name, unexpected model work, unexpected child process, deadline, or setup failure. If signed out, sign in with the official CLI in the scratch profile and start the stages in a fresh diagnostic directory.

### 4. One turn

Choose a low-cost model and its lowest suitable reasoning level from what Codex offers for that profile. Supply one short, synthetic prompt.

```sh
"$AVCODE" codex-diagnostic one-turn --binary "$CODEX_BINARY" --data-dir "$DIAGNOSTIC" --codex-home "$CODEX_PROFILE" \
  --model "$MODEL" --reasoning "$REASONING" --deadline-seconds 30 \
  --prompt 'Reply only: OK. Do not use tools.'
```

The command checks that `--version` still reports the release saved by Handshake, checks login again and repeats initialize on the same release. It checks the first catalogue page for the chosen pair and opens a fresh thread in Read only. Only after the working folder, sandbox, policy, reviewer and OpenAI model route agree does it send one `turn/start`. The diagnostic uses a separate engine path with no tool server, recovery or wakes. The deadline covers the version probe, login probe and app-server exchange. At the deadline, the watchdog sends TERM to the process group and escalates to KILL after a short grace period.

Inspect `turn-1.ndjson` and `stages.json`. Look for one completed write of `turn/start`, the same root alias in the request, response and terminal report, a nonempty answer and a clean exit. A single app-server turn can use multiple provider requests and more tokens than the visible prompt and answer. There is no provider-token or dollar cap. Use the numeric counters when Codex reports them and treat missing counts as unknown. A local process kill cannot undo work already admitted by the provider.

## When a stage stops

Read the stage's terminal record and keep the diagnostic directory for review. An `out_attempt` line precedes the write. A `write_complete` line means the complete frame was written. An `admission_confirmed` line requires Codex's matching root reply. An `uncertain` receipt means that Codex may already have accepted the prompt, even when avcode has no reply. Review the scratch profile using the official CLI and check any observed provider usage before deciding what to do. If you explicitly authorize another prompt after that review, invoke `one-turn` with a new deliberate prompt and `--acknowledge-uncertain`. It gets its own trace and leaves the previous receipt in place. The same directory allows only one such replacement attempt. An accepted or completed receipt closes this experiment.

Stop on any permission or question request, tool activity, model reroute, missing acknowledgement, settings mismatch, usage limit, extra turn, failed shutdown or recorder cap. The diagnostic refuses these paths or stops the local group. A failed preflight requires a fresh diagnostic directory before any further experiment. Keep the successful first run focused on one turn. Permission grants, stop mid-turn, resume, long output and MCP exercises are separate owner decisions.

The private trace files are capped at 512 KiB each. Each stage stops at 32 MiB of total wire traffic or a 1 MiB frame. The trace keeps direction, elapsed time, byte lengths, safe protocol literals and aliases for identifiers. Open-ended payloads, including the prompt, response text, paths, unknown fields, raw probe output and stderr, are represented by lengths or aggregate lengths. The recorder never opens the Codex profile or writes arbitrary wire strings. The files still reveal timing, activity and resource use. Review them before sharing. The normal app never enables this recorder.

## Afterwards: the normal app, Codex only

The diagnostic above is the first contact. The second step is the app itself, with the person's own Codex profile. It is a separate owner decision, and it differs from the diagnostic in ways worth reading first.

### What is different

- Codex runs with the person's real profile: their login, their configuration, and whatever MCP servers, hooks and memories that configuration enables. avcode switches off only Codex's goals feature. Model work the profile itself starts is outside avcode's control.
- avcode registers its own tool server for the thread. Codex starts it as `avcode mcp-bridge`.
- The default permission mode is Ask: Codex may write in the working folder after asking, with no network. Choose Read only for the first thread.
- Threads are saved in avcode's data folder. A debug build uses `~/Library/Application Support/avcode-dev`.

### What a launch with `--harnesses=codex` runs

1. The login shell, once per discovery run, to read `PATH`, proxy, certificate, locale and profile-location settings. The shell profile runs as it does in a new terminal. Two seconds at most.
2. `/bin/launchctl getenv PATH`, only when step 1 fails.
3. `codex --version`, then `codex login status`, for each Codex file found. Five seconds each at most, in an empty temporary folder.
4. Nothing more until a message is sent. Then `codex app-server` in the thread's working folder. Before the message avcode sends `initialize` (client name `avcode`), `initialized`, `model/list` when it has no saved catalogue, and `thread/start`. None of these asks a model for anything.

Steps 1 to 3 repeat at Refresh, after a pin change, and after a turn fails for sign-in or a stale check, at most once a minute. `claude` and `agy` are never run, opened or looked up. A plain launch without the flag runs none of this.

### Which Codex is used

The normal app and the diagnostic accept the same Codex releases. The oldest is 0.171.0. Pre-releases of later versions are accepted, including supported builds bundled with a provider’s desktop app. For the diagnostic, give the absolute path to the native executable that the launcher on `PATH` resolves to or selects. A desktop app update can change that executable and its release. If the diagnostic reports either change, verify the new target and start with Describe in a new diagnostic directory.

Settings explains when a release is refused, including a pre-release of 0.171.0 itself. For a refused release, install the official CLI beside it in a separate folder. Put that folder on `PATH` for this one launch. To use that installation in the diagnostic, give it the absolute path to the native executable from the separate folder.

```sh
npm install --prefix "$SCRATCH/codex-cli" @openai/codex@0.171.0
PATH="$SCRATCH/codex-cli/node_modules/.bin:$PATH" "$AVCODE" --harnesses=codex
```

avcode selects the first installation that is ready, and Settings says when that is not the first one found.

### Steps

1. Quit avcode. Copy its data folder. This build upgrades the thread store in a way older builds cannot read. avcode keeps its own copy of the old store beside it until the next successful start, and says where.
2. Launch with `--harnesses=codex`. Send nothing. Open Settings and read the Codex row: the file selected, its release, the sign-in state. Stop if the file or the login is not the one intended.
3. Create a thread in an empty scratch folder. Choose Read only, a low-cost model and its lowest reasoning level. Send one short prompt, for example `Reply only: OK. Do not use tools.`
4. Read the answer, the usage the thread reports, and the provider's own usage page.
5. Quit and start again. The thread is listed and opens with the same content.

Stop on anything unexpected: a request that was not made, a tool call in Read only, a second turn, a different account, a window that does not answer. Keep the data folder and the terminal's output for review; avcode logs to the terminal it was started from. Stop mid-turn, permission requests, long output, resume and subagents are each a later step of their own.
