//! A tool call in the conversation: one disclosure line while folded, a
//! texture card with its output in a sunken well while open.

use avcode_events::{ToolCall, ToolCallContent, ToolKind, ToolStatus};
use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::conversation::{disclosure, file_target};
use crate::surface::{StatusPill, TextureCard, fade_in};
use crate::theme::motion;
use crate::theme::scale::{column, space, typography};
use crate::theme::tokens::{Palette, StateKind};
use crate::{diff_view, markdown};

pub(crate) mod contained_scroll;
mod raw_payload;
pub(crate) mod terminal;

#[derive(Clone, Copy)]
pub(crate) struct Call<'a> {
    pub(crate) call: &'a ToolCall,
    pub(crate) full_content: Option<&'a [ToolCallContent]>,
    pub(crate) expanded: bool,
    pub(crate) acp: bool,
    pub(crate) running: bool,
    pub(crate) working_directory: Option<&'a str>,
    /// Changes whenever the call's content is replaced; views prepared from
    /// the content (a diff) are kept by it rather than compared each paint.
    pub(crate) revision: usize,
    /// The thread the call belongs to, and the native subagent when it is
    /// one's: with the call's id and the revision, they name its content.
    pub(crate) owner: (&'a avcode_events::ThreadId, Option<&'a str>),
}

/// How a tool call's state is shown: a pill for the states that matter while
/// reading (running, waiting, failed), a quiet word for the rest.
#[derive(Debug, PartialEq, Eq)]
enum Status {
    None,
    Pill(StateKind, &'static str),
    Quiet(&'static str),
}

pub(crate) fn render(
    row: Call<'_>,
    disclosure: Button,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let Call {
        call,
        full_content,
        expanded,
        acp,
        running,
        working_directory,
        revision,
        owner,
    } = row;
    let status = status(call.status, running);
    let failed = call.status == ToolStatus::Failed;
    let line = disclosure::pressed(
        SharedString::from(format!("tool-line-{}", call.id.0)),
        header(call, expanded, &status, disclosure, cx),
        cx,
    );
    if !expanded {
        return div().w_full().child(line).into_any_element();
    }
    TextureCard::raised()
        .flat()
        .when(failed, |card| card.state_border(StateKind::Failure))
        .child(line)
        .child(fade_in(
            SharedString::from(format!("tool-details-{}", call.id.0)),
            motion::DISCLOSURE,
            div().w_full().child(details(
                call,
                full_content.unwrap_or(&call.content),
                (
                    working_directory,
                    acp,
                    revision * 2 + usize::from(full_content.is_some()),
                    owner,
                ),
                window,
                cx,
            )),
        ))
        .into_any_element()
}

fn header(call: &ToolCall, expanded: bool, status: &Status, button: Button, cx: &App) -> Button {
    let palette = Palette::of(cx);
    let failed = call.status == ToolStatus::Failed;
    let kind = if failed {
        disclosure::mark("icons/circle-x.svg", palette.state.failure.mark)
    } else {
        disclosure::mark(kind_icon(call.kind), palette.text.muted)
    };
    disclosure::line(button, expanded, Some(kind), call.title.clone(), cx)
        .w_full()
        .accessibility_label(match status {
            Status::Pill(_, word) | Status::Quiet(word) => format!("{}, {word}", call.title),
            Status::None => call.title.to_string(),
        })
        .children(match status {
            // A new state word settles in; the id changes with the word.
            Status::Pill(kind, word) => Some(
                fade_in(
                    SharedString::from(format!("tool-state-{}-{word}", call.id.0)),
                    motion::SETTLE,
                    div().flex_none().child(StatusPill::new(*kind, *word)),
                )
                .into_any_element(),
            ),
            Status::Quiet(word) => Some(
                div()
                    .flex_none()
                    .text_size(typography::SMALL.size)
                    .text_color(palette.text.muted)
                    .child(*word)
                    .into_any_element(),
            ),
            Status::None => None,
        })
}

/// A tool still open when its turn has ended was settled by nobody: say
/// what is known (no result came), never that someone stopped it.
const NOT_REPORTED: &str = "Result not reported";

fn status(status: ToolStatus, running: bool) -> Status {
    match status {
        ToolStatus::Pending | ToolStatus::InProgress if !running => Status::Quiet(NOT_REPORTED),
        ToolStatus::Pending => Status::Pill(StateKind::Attention, "Waiting"),
        ToolStatus::InProgress => Status::Pill(StateKind::Working, "Running"),
        ToolStatus::Background => Status::Pill(StateKind::Working, "Running in background"),
        ToolStatus::Completed => Status::None,
        ToolStatus::Failed => Status::Pill(StateKind::Failure, "Failed"),
        ToolStatus::Stopped => Status::Quiet("Stopped"),
        ToolStatus::Declined => Status::Quiet("Declined"),
        ToolStatus::Unresolved => Status::Quiet(NOT_REPORTED),
        ToolStatus::Unknown => Status::Quiet("Unknown"),
    }
}

/// The words the card's status states, for Copy: none once completed.
pub(crate) fn status_words(tool: ToolStatus, running: bool) -> Option<&'static str> {
    match status(tool, running) {
        Status::None => None,
        Status::Pill(_, words) | Status::Quiet(words) => Some(words),
    }
}

/// The Lucide icon for a kind of tool call.
pub(crate) const fn kind_icon(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::Read => "icons/file-text.svg",
        ToolKind::Edit | ToolKind::Move => "icons/pencil.svg",
        ToolKind::Delete => "icons/delete.svg",
        ToolKind::Search => "icons/search.svg",
        ToolKind::Execute => "icons/square-terminal.svg",
        ToolKind::Think => "icons/asterisk.svg",
        ToolKind::Fetch => "icons/globe.svg",
        ToolKind::SwitchMode => "icons/shield.svg",
        ToolKind::Delegate => "icons/git-branch-plus.svg",
        _ => "icons/frame.svg",
    }
}

/// Where the details are drawn from: the working folder, the content's
/// revision and the call's owner (see [`Call`]).
type Details<'a> = (
    Option<&'a str>,
    bool,
    usize,
    (&'a avcode_events::ThreadId, Option<&'a str>),
);

/// One small muted line of a card's details.
fn quiet_line(palette: &Palette, text: SharedString) -> Div {
    div()
        .text_size(typography::SMALL.size)
        .line_height(typography::SMALL.line_height)
        .text_color(palette.text.muted)
        .child(text)
}

fn details(
    call: &ToolCall,
    content: &[ToolCallContent],
    at: Details<'_>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let (working_directory, _, _, _) = at;
    let palette = Palette::of(cx);
    let exit = terminal::reported_exit(content);
    let raw = raw_payload::details(call, cx);
    let empty = call.locations.is_empty()
        && content.is_empty()
        && raw.is_empty()
        && call.progress.is_none()
        && !call.payload.edit_versions_omitted;
    let quiet = |text: SharedString| quiet_line(palette, text);
    v_flex()
        .gap(space::SM)
        .px(column::CARD_INSET)
        .pb(column::CARD_INSET)
        .children(
            call.progress
                .as_ref()
                .map(|text| quiet(text.clone().into()).px(space::XS)),
        )
        .when(call.payload.edit_versions_omitted, |details| {
            details.child(
                quiet("Some intermediate edit versions were not saved.".into()).px(space::XS),
            )
        })
        .children(locations(call, working_directory, cx))
        .children(content.iter().enumerate().filter_map(|(index, detail)| {
            let code = exit
                .filter(|(position, _)| *position == index)
                .map(|(_, code)| code);
            Some(match detail {
                ToolCallContent::Text { text } => {
                    if exit.is_some_and(|(_, code)| terminal::legacy_exit(text, code)) {
                        return None;
                    }
                    div()
                        .px(space::XS)
                        .child(text_detail(
                            index,
                            text,
                            call.kind,
                            working_directory,
                            window,
                            cx,
                        ))
                        .into_any_element()
                }
                ToolCallContent::Diff(diff) => diff_detail(call, diff, index, at, window, cx),
                ToolCallContent::Terminal { output, exit_code } => {
                    if output.is_empty() && exit_code.is_some() {
                        return code.map(|code| {
                            quiet(terminal::exit_label(code).into())
                                .px(space::XS)
                                .into_any_element()
                        });
                    }
                    let omitted = terminal::omitted_before(&content[..index]);
                    terminal::render(index, output, (code, omitted), window, cx).into_any_element()
                }
                ToolCallContent::Truncated {
                    original_bytes,
                    omitted_bytes,
                } => quiet(
                    crate::thread_markdown::shortened(
                        *original_bytes,
                        *omitted_bytes,
                        &content[..index],
                    )
                    .into(),
                )
                .px(space::XS)
                .into_any_element(),
                ToolCallContent::TerminalOmitted { omitted_bytes } => {
                    quiet(crate::thread_markdown::terminal_omission(*omitted_bytes).into())
                        .px(space::XS)
                        .into_any_element()
                }
                ToolCallContent::BinaryDiff {
                    path,
                    operation,
                    old_size_bytes,
                    new_size_bytes,
                } => diff_view::binary(
                    index,
                    path,
                    operation.as_ref(),
                    (*old_size_bytes, *new_size_bytes),
                    working_directory,
                    cx,
                )
                .into_any_element(),
                ToolCallContent::Unknown => quiet("Unsupported tool output".into())
                    .px(space::XS)
                    .into_any_element(),
            })
        }))
        .children(raw)
        .when(empty, |details| {
            details.child(quiet("No output yet".into()).px(space::XS))
        })
}

fn diff_detail(
    call: &ToolCall,
    diff: &avcode_events::Diff,
    index: usize,
    (working_directory, acp, revision, (thread, native)): Details<'_>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let at = diff_view::Source {
        thread,
        native,
        tool: &call.id,
        index,
        revision,
        acp,
    };
    diff_view::render(at, diff, working_directory, window, cx).into_any_element()
}

fn text_detail(
    index: usize,
    text: &str,
    kind: ToolKind,
    folder: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if kind != ToolKind::Think {
        // A long result (a saved one, say) is laid out one bounded part at
        // a time, never all at once on the window thread.
        return markdown::tool_text(("tool-text", index), text, folder, window, cx);
    }
    window.with_element_namespace(("tool-text", index), |window| {
        markdown::message(
            markdown::Message {
                text,
                opening: "",
                user: false,
                streaming: false,
                hit: None,
                root: folder,
                revision: 0,
            },
            window,
            cx,
        )
        .into_any_element()
    })
}

fn locations(call: &ToolCall, working_directory: Option<&str>, cx: &App) -> Vec<Div> {
    let palette = Palette::of(cx);
    let mono = cx.theme().mono_font_family.clone();
    call.locations
        .iter()
        .enumerate()
        .filter(|(_, location)| {
            !call.content.iter().any(|content| match content {
                ToolCallContent::Diff(diff) => diff.path == location.path,
                ToolCallContent::BinaryDiff { path, .. } => path == &location.path,
                _ => false,
            })
        })
        .map(|(index, location)| {
            let text = location.line.map_or_else(
                || location.path.clone(),
                |line| format!("{}:{line}", location.path),
            );
            h_flex()
                .w_full()
                .gap(space::SM)
                .px(space::XS)
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .font_family(mono.clone())
                        .text_size(typography::SMALL.size)
                        .text_color(palette.text.secondary)
                        .child(markdown::literal(
                            ("location", index),
                            &text,
                            palette.surface.raised.background.into(),
                            cx,
                        )),
                )
                .children(working_directory.map(|root| {
                    file_target::open_button(("open-location", index), root, &location.path, cx)
                }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{StateKind, Status, ToolStatus, status};

    #[test]
    fn an_unfinished_tool_after_turn_end_says_no_result_came() {
        assert_eq!(
            status(ToolStatus::InProgress, true),
            Status::Pill(StateKind::Working, "Running")
        );
        // Nobody may have stopped it: only a reported stop says Stopped.
        assert_eq!(
            status(ToolStatus::InProgress, false),
            Status::Quiet("Result not reported")
        );
        assert_eq!(status(ToolStatus::Stopped, false), Status::Quiet("Stopped"));
        assert_eq!(
            status(ToolStatus::Failed, false),
            Status::Pill(StateKind::Failure, "Failed")
        );
        assert_eq!(status(ToolStatus::Completed, true), Status::None);
    }
}
