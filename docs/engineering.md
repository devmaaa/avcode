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

## Drafts

The first accepted edit in a batch starts a 300 ms save interval that continued typing cannot extend. SQLite lock contention adds at most 50 ms of retries, so the writer attempts to settle the edit within 350 ms, plus disk and scheduler time. A crash can lose edits still in that window. If the save fails, avcode reports it and keeps the unsaved text in memory until the disk is writable or the person explicitly quits without saving. Switching threads, leaving an editor, opening Needs you and Send in an existing thread start a save attempt and go on at once. The save runs off the window's thread, one at a time; when a reopened store answers, its rows are laid under the edits made meanwhile. Deleting a thread, Retry and normal quit wait for the save's answer, never on the window's thread and never longer than the writer's 350 ms: past that the person is told, and Quit offers Keep open, Retry and Quit without saving, the last of which stops waiting: it never waits on the writer, drops what has not started, and says that a write the disk is already doing may still land. The window awaits every writer's answer as a future that holds no thread (`answer.rs`), so a bound ends even while the disk holds the writer. From a confirmed deletion until the engine's answer the composers of the thread and its children are closed and say the thread is being deleted; a refused or abandoned deletion gives them back with their text as it was. Dispatching a first message waits for its durable start record while the form shows Starting…; a save that fails, or has not answered within the writer's 350 ms, leaves the message ready to send again and says so. Only platform shutdown saves on the window's thread, since nothing else is left to run there. Editors stay available when the store fails to open. On reopening, an unseen draft that conflicts with an edit or a cleared composer is kept with its source and offered in New Thread for explicit recovery.

A quit is one operation tracked through the drafts' and the preferences' waits (`view/quitting.rs`); only the call that still owns it can end the app, after checking that no text arrived meanwhile. The platform's own termination writes the unsaved drafts at once to new recovery files beside the store, while the store saves them too, and removes the files if the store saved in time; every successful open of the store imports each file once, recording its name in the same transaction, consumes a row whose thread already holds the same text, whichever store wrote the file, and keeps an unreadable one as `….damaged`; a file left as `….writing` by a cut write is read the same way. A deletion holds its composers until the thread list shows the outcome (`view/shell/actions/pending_delete.rs`). Preferences are written the same way: the window hands the newest encoded file to a writer thread that writes, syncs and renames in order, keeps only the newest value, tells a failure once until a write succeeds, and is waited for at quit within the same bound. A change that decides what runs (an installation pin, the harness chosen for a folder) is a visible save (`view/shell/critical_save.rs`): where it was made it shows as saving, then saved, or not saved with the reason and Retry, which writes the value again; a quit names it if it is unsaved, and the quit choice's Retry writes it again too. When the preferences file cannot be written at all (unreadable, a newer format, no writer), Settings says so and why, and every critical change shows as not saved. There is no marker file: what the screen says is what was written, and a "Not saved" line turns to Saved once any later write puts the value on disk. Pending critical fields have one owner, the preferences writer (`data/preference_writer.rs`, keyed by `preferences::Critical`): a field is pending only while its intended value differs from the value known to be on disk, counting a write already running, and the writer clears it when a write puts it there and tells the window, so the line repaints by itself. The platform's termination waits for drafts only: a setting changed within moments of it may not be kept, the next start shows what the file holds, and avcode does not announce it, because the case is narrow and every attempt to report it gave false or missing reports. A recovery file whose import failed is told as waiting, with Retry. Navigation never writes a file on the window's thread.

## Nothing while idle

A window in the background wakes for nothing. A relative-time label (a sidebar age, a usage window's reset) names its next change only while the window is focused, and a coarse one ("3h") changes no sooner than its words do. A label that moves by the second asks for the next one only while it is drawn, which only running work draws. Working folders are looked at when the thread list names a new folder, when the window is focused again, when a turn ends, when the person opens a thread and on Check again; no timer looks at them. On return to the window every label is drawn again from a new reading of the clock and the folders are looked at once, so nothing that stood still while the person was away reads stale. `measure stress short` and `many` require zero wake-ups, timer tasks and frame callbacks from an idle window in the background over the simulated time, and name the source of any. A label no longer drawn cannot wake the window: a zero-size marker painted last in every frame sets the deadline from the labels that frame drew, so hiding the sidebar, closing a panel or switching tabs drops or moves it. The idle check counts two windows, a focused one whose sidebar was hidden while one of its ages had a deadline armed, and one in the background. The component library's scrollbar fades out on the wall clock two seconds after its last scroll, which the injected clock cannot advance, and a focused text field's caret blinks for five seconds after the last activity, so the check lets both pass before it counts.

## Seeing the interface

Permission review copies preserve the selected source bytes. Each copy can prepare at most 4 MiB of text within the 32 MiB peak clipboard budget, including platform conversions (ADR 0017). Larger selections leave the clipboard untouched and show a note.

The app can draw itself to image files without a window, so an interface change is checked by looking at it, by people and by coding agents alike.

- `cargo run --features snapshots -- snapshot all both` draws every scene, light and dark, into `target/avcode-snapshots/`.
- `cargo run --features snapshots -- snapshot <scene> <light|dark> <width>x<height>` draws one.
- `cargo run --release --features snapshots -- measure` measures the prepared rendering workloads in both themes. The November 30, 2026 budget is p95 below 8.3 ms with zero frames above 16.7 ms. The run prints the table and writes frame samples, repeat variation and checkpoints to `avcode-measure/` under the Cargo target directory. Use `measure case NAME` for one workload and `measure check-work` for the off-screen repaint guard. The diff records headless worker polls separately from window-thread frame work, including delivery of the prepared result.
- `cargo run --features snapshots -- measure stress short` (part of `scripts/offscreen-checks.sh`) drives generated long sessions through the app's own controls and prints one JSON line per measurement; `measure stress walk N`, `controls`, `live`, `many` and `soak` are the full runs. Absolute RSS in these runs includes the test scheduler's own overhead, about 120 MiB that the app does not have (GPUI's headless scheduler records a backtrace on each thread check and loads the binary's debug information to symbolize it), so compare growth, not levels. The soak's memory gate (`memory_trend.rs`) is the allocator's live bytes less the accounted history charge, judged only after the charge's peak has stayed level (a charge still growing fails the run instead of hiding a leak), cut into six stretches whose median may grow at most 64 KiB per simulated minute, so one allocator step cannot decide it; beside it, the 32 MiB ceiling on the charge. RSS and the physical footprint are printed but not judged: both keep memory the allocator was given back, and a leak fills that slack first, so it can stay out of sight in them for hours.

Discovery is off by default. Pass `--harnesses` when launching avcode to enable discovery and real harnesses, and leave it off until phase 1 reaches step 3.

A scene is a script of the scripted driver stopped at a chosen point. A change to the conversation view comes with the scenes that show it, looked at in both themes.

Run `cargo run --features snapshots -- snapshot shell both WIDTHxHEIGHT` for the desktop shell scenes at a specific window size. Prepared thread summaries go through the same event path as the engine's summaries. Run `cargo run --features snapshots -- check-shell` for off-screen keyboard and thread lifecycle checks.

Prepared summaries name working folders that do not exist on the machine drawing them, so scenes treat every folder as present. A scene that shows a missing folder says which one through `set_snapshot_folder_probe`, and a check that moves real folders asks the disk with `use_disk_for_snapshot_folders`, as the app does.

## Tokens and surfaces

The look of the app is set in one place. `crates/app/src/theme/` holds the tokens: `tokens` (surfaces as layers, text, accent, controls, states, shadows, light and dark), `scale` (type, spacing, radii, borders, icon sizes, control heights) and `motion` (durations and curves). `crates/app/src/surface/` holds the primitives built from them: the texture card and its parts, the etched seams, the texture button (`texture_button`: raised, primary, ghost and danger on the component library's button, in four heights), the quiet icon button, the key cap, the attention dot, the status pill, the Pip Meter, `scroll_area` (a short list that scrolls in its box under an overlay scrollbar) and `EdgeOf` (a child along a rounded surface's edge takes the surface's radius, since GPUI clips children to rectangles only; `snapshot corner-checks` samples every rounded corner). Shadows are written in the design's CSS values; `tokens::shadow` halves each blur because GPUI takes the Gaussian's deviation where CSS takes twice it. The composer's card is `composer::grounded_card`; the Decision Deck's cards and shelves stand on `composer::deck_view::sheet`. `cargo run --features snapshots -- snapshot design-gallery both 1280x900` draws all of them in one picture.

- A view takes its colours from `Palette::of(cx)` and its sizes from `scale`; it never writes a colour or a size as a literal. A value that is missing becomes a named token first.
- The approved prototype is the visual truth for these values; `snapshot prototype both WIDTHxHEIGHT` draws its content and states so the two can be laid over each other. Shadows are named after the prototype's (`shadow::composer`, `deck_front`, `deck_back`, `button`, `primary`, `thumb`, `sunken`, `modal`, `key_cap`); translucent rings and fills use `edge`, `edge_strong`, `edge_soft` and `paper_soft`.
- Nested rounded shapes use `concentric_radius(outer, inset)`, and hairlines use `border::hairline(scale_factor)`, so both stay exact on every display.
- A state is never shown by colour alone: a mark or a word goes with it, and every text and mark colour passes the contrast test in `theme/contrast.rs`.
- Cards in the conversation are one family (`scale::column`): `radius::LG` outside, content inset by `column::CARD_INSET`, a sunken well inside at `column::WELL_RADIUS`. Folded groups, tool calls, reasoning and plans share one disclosure line (`conversation/disclosure.rs`); rows avcode writes are quiet notes (`conversation/note.rs`); subagents and delegated threads share the child card and child header (`conversation/child_card.rs`, `child_header.rs`).
- A scroll area inside the conversation keeps the wheel while it can move and passes it on at its ends (`tool_card/contained_scroll.rs`).
- A request that waits for the person is announced once: by its card in the Decision Deck over the composer (the card's header names it, its state pill says "Sending…" once answered), and by the marks in the sidebar and its Needs you control. The status strip only says the turn is paused, with the count when several requests wait and the deck is open, and the request's line joins the conversation when it is answered. A card shows every choice the harness offered and never one it did not; when no refusal was offered, its far end says so and that Stop ends the turn.
- The thread scrolls at full height and the dock floats over it (`view/layout.rs`). The deck is decided as data in `composer/deck` (its cards and their order, the depths, the tucked state, which keys may answer, the thread's bottom padding by the dock's state, whether a request fits its card whole) and `composer/dock` (the open shelf, how the bar folds), and drawn by `composer/deck_view.rs`, `composer/permission_card.rs`, `composer/shelf_view` and `composer/bar_view.rs`; the window owns the open shelf and what the last frame measured (`view/dock.rs`, `view/dock/deck.rs`), each thread owns whether its deck is tucked (`conversation::Position`). A card that came to the front, or whose choices moved under the pointer, settles again before it answers. The harness shelf's content is decided the same way: `composer/dock/models` (rows for a filter, Pinned, the checked model), `meter` (the levels a model takes and the one chosen) and `choice` (what a pick sends, the names the model control reads, the words for a choice waiting or refused); the window owns the catalogues the engine reports (`catalogues.rs`).
- Shortcuts show as one key cap (`surface::KeyCap`) beside a primary action that has one, and in every control's tooltip. Empty places use `surface::EmptyState`: a title, one sentence on what appears there, the next action and its shortcut.
- Motion comes from `theme/motion.rs`: every duration and curve is a token there, and nothing animates with its own numbers. The entrances are in `surface/appear.rs` (a card or notice arriving, a shelf, the tucked bar or a dialog entering, a disclosure opening, a state word settling, a new request's choices rising to full strength over its settling time). The press is `surface/press.rs`: a button or row is drawn on a `Press`, which paints its face from a `Look` (`surface/press/looks.rs`), fades it between rest and hover, sinks it under a press, and lets parts inside follow it (`press::reveal`, `press::inked`); a value that turns or moves toward a target is `surface::tweened`. A fade that changes its mind turns back from where it is (`motion::Tween`, a pure function of time). A texture or library button gets its face through `texture_button::press`, `quiet`, `quiet_button`, `adopt` (a tone), `adopt_dressed` (a tone that dims while the button cannot act), `adopt_look` (a row's or a well's look) or `link` (link ink), never by its own hover or active style; one primary per surface, a destructive action as the danger ghost, the rest raised or ghost. A library button on a press shows its focus ring for keyboard focus only (`Press::keyboard_ring`), as `:focus-visible` does. `snapshot motion-checks` and a unit test read the sources (`surface/press/coverage.rs`) and fail when a function makes a library button or answers a click without one of these entry points; a function that hands its button to one is listed there. Motion never delays an action, never runs on streamed text, and collapses to the end state when reduced motion is on; `motion::follow_system` reads the macOS workspace accessibility setting at startup and listens for changes. The snapshot fixtures turn motion off so pictures show end states; `snapshot motion-checks` turns it on and drives the clock.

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
