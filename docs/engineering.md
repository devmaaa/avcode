# Engineering practices

How code in avcode is shaped and how a change travels from idea to release. `scripts/check.sh` runs every automatic check named here; CI runs the same script.

## Where a piece of code belongs

- **Behaviour lives with the data it needs.** The thread task numbers events because it owns the thread log. A translator derives a tool call's title because it knows the harness's protocol. If a function mostly reads another module's data, it belongs in that module.
- **One owner for each piece of state.** The engine task owns the thread tree, a thread task owns its log and driver session, the app owns its copy of each thread. Others ask through a channel; nothing is shared behind a lock.
- **A harness's protocol stays inside its driver.** Its message types are private to the driver module. Everything outside sees thread events only.
- **A seam needs two sides.** Add a trait when there are two real implementations, or one plus a test double that is actually used. `DriverSession` and `LogStore` qualify. A trait with one implementation is indirection without a reason.
- **Dependencies point one way,** from `app` through `engine` down to `events`. The crate table is in `architecture.md`.

## Modules, files and functions

- **A module hides one decision** behind a small interface. Items are `pub(crate)` unless another crate needs them.
- **A file holds one idea.** Split it by responsibility when its code, tests aside, passes about 400 lines. The check fails at 600 lines for any file under `src/`.
- **A function does one thing at one level.** The linter fails at 100 lines, at a cognitive complexity of 15 and at more than 6 arguments. Group related arguments into a type.
- **Name a module by what it does.** `utils`, `helpers`, `common` and `manager` say nothing, and collect everything.

## Pure core, thin shell

- **The core is pure.** Translators, applying an engine event to the app's thread copy, building a script: these take data and return data. No I/O, no clock, no global. Time and ids come in as arguments.
- **The shell is thin.** Tasks, processes, channels and GPUI views read input, call the core, and send the result on. Logic that has crept into the shell moves to the core, where a test can reach it.
- **State changes by applying an event,** one function, one place. Screen state is never patched from a click handler.
- **Types rule out wrong states.** An enum instead of a pair of booleans, a newtype for every id, `Option` only where absence is real.
- **Data is immutable by default.** `mut` stays local to a function.

## Repetition

- **Each fact has one home.** The wire format is the types in `events`. Versions are in the root `Cargo.toml`. Terms are in `CONTEXT.md`. A limit is in `clippy.toml` or `scripts/check.sh`.
- **Wait for the third use.** Two similar pieces of code stay separate until a third shows what they really share. Two drivers that look alike are separate on purpose: their harnesses change independently, and a shared base would tie them together.

## Failure

- **No panics outside tests.** `unwrap`, `expect` and `panic!` fail the linter in `src/`. A panic in a thread task takes a person's thread with it. Return an error with a type the caller can match on.
- **Input from a harness is never trusted.** It can be malformed, unknown or huge. Log it, bound it, keep the turn alive.
- **An error says what the person needs:** which harness, what happened, what to do. Logs never contain prompts, file contents or anything from a login.

## Patterns in use

Named so that they are recognized and extended rather than reinvented.

| Pattern | Where |
|---|---|
| Actor: a task that owns state and is reached through a channel | Engine task, thread tasks |
| Event sourcing | The thread log |
| Commands in, events out | The boundary between app and engine |
| Adapter | Each driver, between a harness protocol and thread events |
| Strategy | `DriverSession`, `LogStore` |
| Reducer | The app's thread copy |
| Test double | The scripted driver |

A pattern is used where its problem exists. Global state, a builder for a three-field type and layers added "for flexibility" are declined in review.

## Tests

- **Through the public interface.** Engine tests drive the handle. App logic is tested on the thread copy, without a window. A test that breaks when internals are rearranged tests the wrong thing.
- **A bug fix starts red:** first a test that fails because of the bug, then the fix.
- **A driver change comes with a recorded session** that shows the behaviour. Tests never reach a network or a real subscription.
- **The wire format is pinned.** A change to the JSON of an `events` type shows up as a failing test, since saved thread logs must stay readable.

## Seeing the interface

The app can draw itself to image files without a window, so an interface change is checked by looking at it, by people and by coding agents alike.

- `cargo run --features snapshots -- snapshot all both` draws every scene, light and dark, into `target/avcode-snapshots/`.
- `cargo run --features snapshots -- snapshot <scene> <light|dark> <width>x<height>` draws one.
- `cargo run --release --features snapshots -- measure` measures the prepared rendering workloads in both themes. The November 30, 2026 budget is p95 below 8.3 ms with zero frames above 16.7 ms. The run prints the table and writes frame samples, repeat variation and checkpoints to `avcode-measure/` under the Cargo target directory. Use `measure case NAME` for one workload and `measure check-work` for the off-screen repaint guard. The diff records headless worker polls separately from window-thread frame work, including delivery of the prepared result.

Discovery is off by default. Pass `--harnesses` when launching avcode to enable discovery and real harnesses, and leave it off until phase 1 reaches step 3.

A scene is a script of the scripted driver stopped at a chosen point. A change to the conversation view comes with the scenes that show it, looked at in both themes.

Run `cargo run --features snapshots -- snapshot shell both WIDTHxHEIGHT` for the desktop shell scenes at a specific window size. Prepared thread summaries go through the same event path as the engine's summaries. Run `cargo run --features snapshots -- check-shell` for off-screen keyboard and thread lifecycle checks.

Prepared summaries name working folders that do not exist on the machine drawing them, so scenes treat every folder as present. A scene that shows a missing folder says which one through `set_snapshot_folder_probe`, and a check that moves real folders asks the disk with `use_disk_for_snapshot_folders`, as the app does.

## Tokens and surfaces

The look of the app is set in one place. `crates/app/src/theme/` holds the tokens: `tokens` (surfaces as layers, text, accent, controls, states, shadows, light and dark), `scale` (type, spacing, radii, borders, icon sizes, control heights) and `motion` (durations and curves). `crates/app/src/surface/` holds the primitives built from them: the texture card and its parts, the quiet icon button and the status pill. `cargo run --features snapshots -- snapshot design-gallery both 1280x900` draws all of them in one picture.

- A view takes its colours from `Palette::of(cx)` and its sizes from `scale`; it never writes a colour or a size as a literal. A value that is missing becomes a named token first.
- Nested rounded shapes use `concentric_radius(outer, inset)`, and hairlines use `border::hairline(scale_factor)`, so both stay exact on every display.
- A state is never shown by colour alone: a mark or a word goes with it, and every text and mark colour passes the contrast test in `theme/contrast.rs`.
- Cards in the conversation are one family (`scale::column`): `radius::LG` outside, content inset by `column::CARD_INSET`, a sunken well inside at `column::WELL_RADIUS`. Folded groups, tool calls, reasoning and plans share one disclosure line (`conversation/disclosure.rs`); rows avcode writes are quiet notes (`conversation/note.rs`); subagents and delegated threads share the child card and child header (`conversation/child_card.rs`, `child_header.rs`).
- A scroll area inside the conversation keeps the wheel while it can move and passes it on at its ends (`tool_card/contained_scroll.rs`).
- A request that waits for the person is announced once: by its card by the composer (the card's header names it, its state pill says "Needs you" or "Sending…"), and by the marks in the sidebar and its footer. The status strip only says the turn is paused, with the count when several requests wait, and the request's line joins the conversation when it is answered. A card shows every choice the harness offered and never one it did not; when no refusal was offered, its far end says so and that Stop ends the turn.
- Shortcuts show as one key cap (`surface::KeyCap`) beside a primary action that has one, and in every control's tooltip. Empty places use `surface::EmptyState`: a title, one sentence on what appears there, the next action and its shortcut.
- Motion comes from `theme/motion.rs` and the entrances in `surface/appear.rs`: a card or notice arriving, a disclosure opening, a state word settling, and a new request's choices rising to full strength over its settling time. Every animation is a one-shot GPUI animation, never on streamed text, and GPUI draws its end state at once when reduced motion is on; `motion::follow_system` reads the macOS workspace accessibility setting at startup and listens for changes. The snapshot fixtures turn motion off so pictures show end states.

## Dependencies

Before adding one: is it needed, is its licence MIT, Apache-2.0 or BSD, is it maintained, and does it open any connection on its own (ADR 0006)? Versions are declared once, in the root `Cargo.toml`.

## The life of a change

1. **Issue.** What and why, and which phase of `direction.md` it belongs to.
2. **Design.** A change to a seam, a crate boundary or anything hard to reverse gets a decision record in `adr/` first. A new term goes into `CONTEXT.md`.
3. **Branch and pull request.** One logical change, small enough to review in one sitting: aim under 400 changed lines, recorded sessions and `Cargo.lock` aside.
4. **Checks.** `scripts/check.sh` passes locally, then in CI.
5. **Review,** in the order given in `CONTRIBUTING.md`.
6. **Squash merge.** `main` always builds and passes.
7. **Release** as described in `maintaining.md`.

Done means: checks pass, tests cover the change, documents that describe the changed behaviour are updated in the same pull request, and no `TODO` is left without an issue number.
