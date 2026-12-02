//! The avcode desktop app. The engine runs on its own runtime and the window
//! sends commands and draws the engine events it receives.

mod answer;
mod arguments;
mod assets;
mod catalogues;
mod chart;
mod clipboard;
mod codex_diagnostic;
mod composer;
mod context_fill;
mod conversation;
mod data;
mod diff;
mod diff_view;
mod discovery;
mod dock_icon;
#[cfg(feature = "highlighting")]
mod highlight;
mod markdown;
#[cfg(any(test, feature = "snapshots"))]
mod memory_trend;
mod new_thread;
mod permission;
mod permission_mode;
mod preferences;
mod rejection;
mod sidebar_status;
#[cfg(feature = "snapshots")]
mod snapshots;
mod startup;
mod surface;
mod theme;
mod thread;
mod thread_index;
mod thread_markdown;
mod thread_status;
mod thread_tab;
mod title_row;
mod tool_card;
mod usage_limit;
mod view;

use gpui_kit::{WindowBounds, WindowOptions, px, size};

fn main() {
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new(codex_diagnostic::COMMAND))
    {
        codex_diagnostic::run(std::env::args_os().skip(2));
        return;
    }
    if std::env::args_os().nth(1).as_deref()
        == Some(std::ffi::OsStr::new(avcode_mcp_bridge::COMMAND))
    {
        avcode_mcp_bridge::run();
        return;
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    markdown::parser_panics::quiet();

    #[cfg(feature = "snapshots")]
    if let Some(command) = std::env::args_os().nth(1)
        && let Some(command) = command.to_str()
        && matches!(
            command,
            "snapshot"
                | "measure"
                | "check-persistence"
                | "check-thread-controls"
                | "check-conversation-controls"
                | "check-shell"
                | "check-charts"
                | "preferences-crash-child"
        )
    {
        // A lossy copy cannot panic on an argument that is not UTF-8.
        let rest = std::env::args_os()
            .skip(2)
            .map(|argument| argument.to_string_lossy().into_owned());
        if let Err(error) = snapshots::run(command, rest) {
            log::error!("{error}");
            std::process::exit(1);
        }
        return;
    }

    let harnesses = match arguments::launch(std::env::args_os().skip(1)) {
        Ok(launch) => launch.harnesses,
        Err(error) => {
            log::error!("{error}");
            std::process::exit(2);
        }
    };
    let platform = gpui_kit::platform::current_platform(false);
    let review_font = composer::permission_card::ReviewFontSystem(platform.text_system());
    gpui_kit::Application::with_platform(platform)
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.set_global(review_font);
            theme::motion::follow_system(cx);
            dock_icon::show_development(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let options = WindowOptions {
                window_min_size: Some(size(theme::MIN_WIDTH, theme::MIN_HEIGHT)),
                window_bounds: Some(WindowBounds::centered(None, size(px(1080.), px(760.)), cx)),
                ..title_row::window_options()
            };
            let opened = gpui_kit::open_window(options, cx, |window, cx| {
                startup::StartupView::mount(harnesses, window, cx)
            });
            if let Err(error) = opened {
                log::error!("could not open the window: {error}");
                cx.quit();
            }
            cx.activate(true);
        });
}
