//! Draw the desktop conversation into a Metal texture without opening a native window.

mod charts;
mod contract;
mod conversation_controls;
mod corners;
mod delegations;
mod design;
mod diffs;
mod dock;
mod engine_events;
mod exercise;
mod large_messages;
mod markdown_stream;
pub(crate) mod measure;
mod motion;
mod native_timelines;
mod permission_review;
mod prototype;
mod questions;
mod scenes;
mod shell;
mod startup;
mod storage;
mod syntax;
mod thread_setup;
mod well;
mod worst;

use std::error::Error;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use avcode_engine::EngineConfig;
use avcode_events::ThreadId;
use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, AppContext as _, ElementId, Entity, HeadlessAppContext, Pixels, Size, Window,
    WindowHandle, base, px, size,
};

use crate::{theme, view::WorkspaceView};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub(crate) fn run(command: &str, mut args: impl Iterator<Item = String>) -> Result<()> {
    if command == "measure" {
        return measure::run(args);
    }
    if command == shell::recovery_checks::CHILD {
        return shell::recovery_checks::child(args);
    }
    if command == "check-persistence" {
        return storage::check_persistence(args);
    }
    if command == "check-conversation-controls" {
        return conversation_controls::run();
    }
    if command == "check-thread-controls" {
        thread_setup::first_draft()?;
        thread_setup::first_discovery()?;
        return thread_setup::keyboard();
    }
    if command == "check-shell" {
        if args.next().as_deref() == Some("terminal-scroll") {
            return shell::verify_terminal_scroll();
        }
        startup::verify()?;
        shell::writer_waits::check()?;
        shell::outcomes::check()?;
        shell::recovery_checks::check()?;
        shell::setting_checks::check()?;
        shell::verify_edges()?;
        shell::sidebar_controls()?;
        return shell::keyboard();
    }
    if command == "check-charts" {
        return charts::check_scroll_cache();
    }
    let scene = args.next().unwrap_or_else(|| "all".into());
    if scene == "dock-layout-checks" {
        return dock::matrix::check(args);
    }
    if scene == "dock-review-checks" {
        return dock::third_pass::check();
    }
    if let Some(check) = scene_check(&scene) {
        return check();
    }
    let appearance = args.next().unwrap_or_else(|| "both".into());
    let modes: &[(&str, ThemeMode)] = match appearance.as_str() {
        "light" => &[("light", ThemeMode::Light)],
        "dark" => &[("dark", ThemeMode::Dark)],
        "both" => &[("light", ThemeMode::Light), ("dark", ThemeMode::Dark)],
        _ => return Err("choose light, dark or both".into()),
    };
    let dimensions = args.next().unwrap_or_else(|| "1080x760".into());
    let (width, height) = dimensions.split_once('x').ok_or("use WIDTHxHEIGHT")?;
    let width = width.parse::<u16>()?;
    let height = height.parse::<u16>()?;
    if width < 600 || height < 400 || args.next().is_some() {
        return Err(
            "usage: snapshot [all|SCENE] [both|light|dark] [WIDTHxHEIGHT], at least 600x400".into(),
        );
    }
    let dimensions = size(px(f32::from(width)), px(f32::from(height)));
    let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
    let output = Path::new(&target).join("avcode-snapshots");
    fs::create_dir_all(&output)?;
    let dimensions_label = format!("{width}x{height}");
    if capture_galleries(&scene, modes, dimensions, &output, &dimensions_label)? {
        return Ok(());
    }
    if let Some(picture) = design::Picture::named(&scene) {
        for &(label, mode) in modes {
            let file = output.join(format!("{scene}-{label}-{width}x{height}.png"));
            picture.capture(dimensions, mode, &file)?;
            log::info!("saved {}", file.display());
        }
        return Ok(());
    }
    let mut startup_scene = false;
    for &(label, mode) in modes {
        let suffix = format!("{label}-{width}x{height}");
        startup_scene |= startup::capture(&scene, mode, dimensions, &output, &suffix)?;
    }
    if startup_scene && !matches!(scene.as_str(), "all" | "shell") {
        return Ok(());
    }
    for scene in scenes::named(&scene)? {
        for &(label, mode) in modes {
            let mut fixture = scene.fixture(dimensions, mode)?;
            scene.play(&mut fixture)?;
            let file = output.join(format!("{}-{label}-{width}x{height}.png", scene.name));
            if scene.name == "stopping-turn" {
                fixture.capture(&file)?;
            } else {
                fixture.save(&file)?;
            }
            log::info!("saved {}", file.display());
        }
    }
    Ok(())
}

type TextSystem = Arc<dyn gpui_kit::PlatformTextSystem>;
type WrapText = fn(TextSystem) -> TextSystem;

thread_local! {
    /// Wraps the text system of the next fixtures' windows.
    static WRAP_TEXT: std::cell::Cell<Option<WrapText>> =
        const { std::cell::Cell::new(None) };
}

/// The off-screen checks run as `snapshot NAME`.
fn scene_check(scene: &str) -> Option<fn() -> Result<()>> {
    Some(match scene {
        "engine-event-checks" => engine_events::check,
        "native-checks" => native_timelines::check,
        "delegation-checks" => delegations::check,
        "contract-checks" => contract::check,
        "question-checks" => questions::check,
        "dock-checks" => dock::check,
        "corner-checks" => corners::check,
        "permission-review-checks" => permission_review::check,
        "motion-checks" => motion::check,
        "tree-checks" => well::check,
        "markdown-stream-checks" => markdown_stream::check,
        _ => return None,
    })
}

fn capture_galleries(
    scene: &str,
    modes: &[(&str, ThemeMode)],
    dimensions: Size<Pixels>,
    output: &Path,
    dimensions_label: &str,
) -> Result<bool> {
    if questions::captures(scene, modes, dimensions, output, dimensions_label)?
        || contract::captures(scene, modes, dimensions, output, dimensions_label)?
        || permission_review::captures(scene, modes, dimensions, output, dimensions_label)?
        || dock::matrix::limits::captures(scene, modes, dimensions, output, dimensions_label)?
        || motion::captures(scene, modes, dimensions, output, dimensions_label)?
        || well::captures(scene, modes, dimensions, output, dimensions_label)?
        || worst::captures(scene, modes, dimensions, output, dimensions_label)?
    {
        return Ok(true);
    }
    if scene == "all" {
        questions::captures(
            questions::GALLERY,
            modes,
            dimensions,
            output,
            dimensions_label,
        )?;
        contract::captures(
            contract::GALLERY,
            modes,
            dimensions,
            output,
            dimensions_label,
        )?;
        native_timelines::captures(
            native_timelines::GALLERY,
            modes,
            dimensions,
            output,
            dimensions_label,
        )?;
        delegations::captures("delegations", modes, dimensions, output, dimensions_label)?;
        return Ok(false);
    }
    if native_timelines::captures(scene, modes, dimensions, output, dimensions_label)? {
        return Ok(true);
    }
    delegations::captures(scene, modes, dimensions, output, dimensions_label)
}

struct Fixture {
    cx: HeadlessAppContext,
    window: WindowHandle<base::Root>,
    view: Entity<WorkspaceView>,
}

impl Fixture {
    fn new(script: &str, speed: f64, dimensions: Size<Pixels>, mode: ThemeMode) -> Result<Self> {
        let config = EngineConfig::default().script_delay_factor(speed);
        let mut fixture = Self::with_config(config, dimensions, mode)?;
        fixture.start(script, None)?;
        Ok(fixture)
    }

    fn with_config(
        config: EngineConfig,
        dimensions: Size<Pixels>,
        mode: ThemeMode,
    ) -> Result<Self> {
        Self::workspace(config, dimensions, mode, false)
    }

    fn workspace(
        config: EngineConfig,
        dimensions: Size<Pixels>,
        mode: ThemeMode,
        show_discovery: bool,
    ) -> Result<Self> {
        Self::workspace_with_preferences(
            config,
            dimensions,
            mode,
            show_discovery,
            Default::default(),
        )
    }

    fn workspace_with_preferences(
        config: EngineConfig,
        dimensions: Size<Pixels>,
        mode: ThemeMode,
        show_discovery: bool,
        preferences: crate::data::PreferenceFile,
    ) -> Result<Self> {
        let text_system = gpui_kit::platform::current_platform(true).text_system();
        // A check can wrap the window's text system to see every line it
        // shapes; the review's glyph probes keep the platform's own.
        let window_text = WRAP_TEXT
            .with(std::cell::Cell::get)
            .map_or_else(|| text_system.clone(), |wrap| wrap(text_system.clone()));
        let mut cx = HeadlessAppContext::with_platform(
            window_text,
            Arc::new(crate::assets::AppAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(crate::composer::permission_card::ReviewFontSystem(
                text_system,
            ));
            theme::install(mode, cx);
            // Pictures show the end state of every animation.
            cx.set_reduce_motion(true);
        });
        let (engine, events) = avcode_engine::start(config)?;
        let mut view = None;
        let window = cx.open_window(dimensions, |window, cx| {
            let root = cx.new(|cx| {
                let harnesses = if show_discovery {
                    avcode_events::HarnessSet::ALL
                } else {
                    avcode_events::HarnessSet::NONE
                };
                WorkspaceView::new(engine, events, harnesses, preferences, window, cx)
            });
            view = Some(root.clone());
            cx.new(|cx| base::Root::new(root, window, cx))
        })?;
        let view = view.ok_or("GPUI did not build the workspace")?;
        let mut fixture = Self { cx, window, view };
        // Prepared summaries name folders that do not exist on this machine;
        // they read as present unless a scene asks for the missing state.
        fixture.update(|view, _, cx| view.set_snapshot_folder_probe(|_| true, cx))?;
        Ok(fixture)
    }

    fn start(&mut self, script: &str, parent: Option<ThreadId>) -> Result<ThreadId> {
        let before = self.read(|view| view.active_tab().map(|tab| tab.info.id.clone()));
        self.cx.update(|cx| {
            self.view
                .update(cx, |view, cx| view.start_under(script, parent, cx));
        });
        self.wait("thread to start", |view| {
            view.active_tab()
                .is_some_and(|tab| Some(&tab.info.id) != before.as_ref())
        })?;
        self.read(|view| view.active_tab().map(|tab| tab.info.id.clone()))
            .ok_or("no active thread".into())
    }

    fn open(&mut self, id: &ThreadId) -> Result<()> {
        self.wait("thread to appear in the sidebar", |view| {
            view.saved_thread(id)
        })?;
        self.update(|view, window, cx| view.select_thread(id, window, cx))?;
        self.wait("thread to replay", |view| {
            view.active_tab()
                .is_some_and(|tab| &tab.info.id == id && tab.ready())
        })
    }

    fn window<R>(&mut self, run: impl FnOnce(&mut Window, &mut App) -> R) -> Result<R> {
        Ok(self
            .cx
            .update_window(self.window.into(), |_, window, cx| run(window, cx))?)
    }

    fn update<R>(
        &mut self,
        run: impl FnOnce(&mut WorkspaceView, &mut Window, &mut gpui_kit::Context<WorkspaceView>) -> R,
    ) -> Result<R> {
        let view = self.view.clone();
        self.window(|window, cx| view.update(cx, |view, cx| run(view, window, cx)))
    }

    fn read<R>(&mut self, read: impl FnOnce(&WorkspaceView) -> R) -> R {
        self.cx.update(|cx| read(self.view.read(cx)))
    }

    fn frame(&mut self) -> Result<Duration> {
        let started = Instant::now();
        self.cx.run_until_parked();
        self.window(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        })?;
        Ok(started.elapsed())
    }

    /// Focuses the window, as the person coming back to it. A headless
    /// window opens unfocused, like one left in the background.
    fn focus_window(&mut self) -> Result<()> {
        self.window(|window, _| window.activate_window())?;
        self.cx.run_until_parked();
        Ok(())
    }

    /// Takes focus away from the window, as the person switching to
    /// another app: a second window takes it.
    fn blur_window(&mut self) -> Result<()> {
        let other = self
            .cx
            .open_window(size(px(10.), px(10.)), |_, cx| cx.new(|_| gpui_kit::Empty))?;
        self.cx
            .update_window(other.into(), |_, window, _| window.activate_window())?;
        self.cx.run_until_parked();
        Ok(())
    }

    fn wait(&mut self, label: &str, mut ready: impl FnMut(&WorkspaceView) -> bool) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            self.frame()?;
            if self.read(&mut ready) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!("timed out waiting for {label}").into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn prompt(&mut self, prompt: &str) -> Result<()> {
        self.window(|window, cx| {
            window.input(prompt, cx);
            window.press("enter", cx);
        })
    }

    fn click(&mut self, id: impl Into<ElementId>) -> Result<()> {
        let id = id.into();
        self.window(|window, cx| {
            if !window
                .try_find(id.clone())
                .is_some_and(|target| target.visible())
            {
                return Err(format!("snapshot control {id} is outside the viewport").into());
            }
            window.click(id, cx);
            Ok(())
        })?
    }

    fn permission_ready(&mut self) -> Result<()> {
        self.wait("the visible permission evidence", |view| {
            !view.snapshot_permission_evidence_pending()
        })?;
        for _ in 0..2 {
            self.cx
                .advance_clock(crate::view::permissions::SETTLING_TIME);
            self.frame()?;
        }
        Ok(())
    }

    fn save(&mut self, path: &Path) -> Result<()> {
        // A large Markdown document parses on the background executor.
        self.frame()?;
        self.frame()?;
        self.capture(path)
    }

    fn capture(&mut self, path: &Path) -> Result<()> {
        Ok(self.cx.capture_screenshot(self.window.into())?.save(path)?)
    }
}
