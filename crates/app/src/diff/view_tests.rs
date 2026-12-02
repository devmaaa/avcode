use avcode_events::Diff as Change;
// The test macro names `gpui` in its expansion unless the snapshots feature
// switches on the kit's test support, which brings its own path.
#[cfg(not(feature = "snapshots"))]
use gpui_kit as gpui;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    App, Context, IntoElement, ParentElement as _, Render, ScrollDelta, Styled as _,
    TestAppContext, VisualTestContext, Window, div, point, px,
};

use crate::diff_view;

struct Host(Change);

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let thread = avcode_events::ThreadId::new("thread");
        let tool = avcode_events::ToolCallId::new("edit");
        let at = diff_view::Source {
            thread: &thread,
            native: None,
            tool: &tool,
            index: 0,
            revision: 0,
            acp: false,
        };
        div()
            .w(px(360.))
            .child(diff_view::render(at, &self.0, Some("/project"), window, cx))
    }
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, app| window.draw(app).clear(app));
}

fn setup(change: Change, cx: &mut TestAppContext) -> &mut VisualTestContext {
    cx.update(gpui_kit::init);
    let (_, visual) = cx.add_window_view(|_, _| Host(change));
    for _ in 0..4 {
        draw(visual);
    }
    visual
}

#[gpui_kit::test]
fn copy_actions_use_full_sources_and_workspace_relative_patch(cx: &mut TestAppContext) {
    let original = "\t界\r\nlast\r";
    let modified = "\t🦀\nlast";
    let visual = setup(
        Change {
            operation: None,
            unified_patch: None,
            path: "/project/dir [test]/sample.txt".into(),
            old_text: Some(original.into()),
            new_text: modified.into(),
        },
        cx,
    );
    visual.update(|window, cx| {
        assert_eq!(copy("copy-diff-before", window, cx), original);
        assert_eq!(copy("copy-diff-after", window, cx), modified);
        let patch = copy("copy-diff", window, cx);
        assert!(patch.contains("--- \"a/dir [test]/sample.txt\"\n"));
        assert!(patch.contains("\\ No newline at end of file\n"));
        assert!(patch.contains("-\t界\r\n"));
    });
}

fn copy(id: &'static str, window: &mut Window, cx: &mut App) -> String {
    window.click((id, 0usize), cx);
    cx.read_from_clipboard()
        .and_then(|item| item.text())
        .unwrap_or_default()
}

#[gpui_kit::test]
fn narrow_diff_scrolls_long_tabbed_unicode_lines(cx: &mut TestAppContext) {
    let visual = setup(
        Change {
            operation: None,
            unified_patch: None,
            path: "long.txt".into(),
            old_text: Some(format!("\t{}\n\tnext\n", "界".repeat(300))),
            new_text: "\tshort\n\tnext\n".into(),
        },
        cx,
    );
    visual.update(|window, cx| {
        let width = window.find(("diff-ready", 0usize)).bounds().size.width;
        let header = window.find(("copy-diff", 0usize)).bounds();
        let old = ("old", 0usize);
        let start = window.within(old).find("source").bounds().left();
        assert!(width <= px(360.));
        window.within(old).scroll(
            ("line", 0usize),
            ScrollDelta::Pixels(point(px(-200.), px(0.))),
            cx,
        );
        let shifted = window.within(old).find("source").bounds().left();
        assert!(shifted < start, "{shifted:?} < {start:?}");
        assert_eq!(window.find(("copy-diff", 0usize)).bounds(), header);
    });
}

#[gpui_kit::test]
fn sparse_diff_opens_and_pages_unchanged_context(cx: &mut TestAppContext) {
    let original = (1..=1000)
        .map(|line| format!("line {line}\n"))
        .collect::<String>();
    let modified = original
        .replace("line 3\n", "new 3\n")
        .replace("line 995\n", "new 995\n");
    let visual = setup(
        Change {
            operation: None,
            unified_patch: None,
            path: "sparse.txt".into(),
            old_text: Some(original),
            new_text: modified,
        },
        cx,
    );
    visual.update(|window, cx| {
        window.click(("diff-context-open", 0usize), cx);
        window.find(("diff-context-close", 0usize));
        window.click(("diff-context-next-page", 0usize), cx);
        window.click(("diff-context-close", 0usize), cx);
        window.find(("diff-context-open", 0usize));
    });
}
