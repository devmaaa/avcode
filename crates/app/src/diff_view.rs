//! Presents a tool call's before and after text in the pinned diff component.

use std::path::Path;
use std::sync::Arc;

use avcode_events::{Diff as Change, DiffOperation, ThreadId, ToolCallId};
use gpui_kit::component::button::Button;
use gpui_kit::component::diff::{Diff, DiffHunkSeparator};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::diff::context_view;
use crate::diff::presentation::{Card, Key, Ready};
use crate::surface::TextureCard;
use crate::surface::texture_button::{Tone, adopt};
use crate::theme::scale::{border, column, control, radius, space, typography};
use crate::theme::tokens::Palette;

/// The tool content a diff card draws: the thread and tool it belongs to,
/// its place in the tool's content and the content's revision, which
/// changes whenever the content is replaced. A card prepared for one source
/// is kept and found by these, never by comparing its text.
#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub(crate) thread: &'a ThreadId,
    pub(crate) native: Option<&'a str>,
    pub(crate) tool: &'a ToolCallId,
    pub(crate) index: usize,
    pub(crate) revision: usize,
    pub(crate) acp: bool,
}

pub(crate) fn render(
    at: Source<'_>,
    source: &Change,
    working_directory: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let index = at.index;
    let unanchored = unanchored(source, at.acp);
    let path = patch_path(&source.path, working_directory);
    let key = Key {
        thread: at.thread.clone(),
        native: at.native.map(Arc::from),
        tool: at.tool.clone(),
        content: index,
        revision: at.revision,
        patch_path: path.into(),
    };
    let element = ElementId::Name(format!("prepared-diff-{index}-{}", at.revision).into());
    let entity = window.use_keyed_state(element, cx, |_, cx| Card::new(key.clone(), source, cx));
    if entity.read(cx).key != key {
        entity.update(cx, |card, cx| *card = Card::new(key, source, cx));
    }
    if entity.update(cx, |card, cx| card.advance(source, window, cx)) {
        window.request_animation_frame();
    }
    #[cfg(feature = "highlighting")]
    entity.update(cx, |card, cx| {
        if let Some(ready) = &mut card.ready {
            ready.sync_liquid_theme(cx);
        }
    });
    let card = entity.read(cx);
    let hairline = border::hairline(window.scale_factor());
    TextureCard::sunken()
        .rounded(column::WELL_RADIUS)
        .flat()
        .child(
            header(index, card, source, working_directory, unanchored, cx)
                .border_b(hairline)
                .border_color(Palette::of(cx).surface.divider),
        )
        .child(match &card.ready {
            Some(ready) => body(index, &entity, ready, hairline, unanchored, cx),
            None => note("Preparing diff…", cx)
                .id(("diff-preparing", index))
                .test_support()
                .into_any_element(),
        })
}

fn unanchored(source: &Change, acp: bool) -> bool {
    source.unified_patch.is_none()
        && (source.operation == Some(DiffOperation::Replacement)
            || acp && source.old_text.is_some())
}

fn patch_path<'a>(path: &'a str, working_directory: Option<&str>) -> &'a str {
    working_directory
        .filter(|_| Path::new(path).is_absolute())
        .and_then(|root| Path::new(path).strip_prefix(root).ok())
        .filter(|relative| !relative.as_os_str().is_empty())
        .and_then(Path::to_str)
        .unwrap_or(path)
}

fn header(
    index: usize,
    card: &Card,
    source: &Change,
    working_directory: Option<&str>,
    unanchored: bool,
    cx: &App,
) -> Div {
    let colors = cx.theme();
    h_flex()
        .justify_between()
        .gap(space::SM)
        .pl(space::SM)
        .pr(space::XXS)
        .py(space::XXS)
        .min_h(control::BUTTON_SM)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .font_family(colors.mono_font_family.clone())
                        .text_size(typography::SMALL.size)
                        .text_color(Palette::of(cx).text.secondary)
                        .child(crate::permission::visible_controls(&source.path).into_owned()),
                )
                .children(
                    (if unanchored {
                        Some("Replacement snippet".into())
                    } else {
                        operation(source.operation.as_ref())
                    })
                    .map(|text| {
                        div()
                            .text_size(typography::SMALL.size)
                            .text_color(Palette::of(cx).text.muted)
                            .child(text)
                    }),
                ),
        )
        .children(working_directory.map(|root| {
            crate::conversation::file_target::open_button(
                ("open-diff-file", index),
                root,
                &source.path,
                cx,
            )
        }))
        .children(card.ready.as_ref().and_then(|ready| {
            ready.prepared.counts.clone().map(|counts| {
                div()
                    .flex_none()
                    .text_size(typography::SMALL.size)
                    .text_color(Palette::of(cx).text.muted)
                    .child(counts)
            })
        }))
        .children(
            card.ready
                .as_ref()
                .filter(|ready| !unanchored && !ready.prepared.patch.is_empty())
                .map(|ready| {
                    let patch = ready.prepared.patch.clone();
                    let button = Button::new(("copy-diff", index))
                        .small()
                        .label("Copy diff")
                        .on_click(move |_, _, cx| {
                            crate::clipboard::write(
                                cx,
                                ClipboardItem::new_string(patch.to_string()),
                            );
                        });
                    adopt(("copy-diff", index), button, Tone::Ghost, radius::SM, cx)
                }),
        )
}

fn body(
    index: usize,
    entity: &Entity<Card>,
    ready: &Ready,
    hairline: Pixels,
    replacement: bool,
    cx: &App,
) -> AnyElement {
    let prepared = &ready.prepared;
    let separator = if prepared.source.unified_patch.is_some() {
        DiffHunkSeparator::Metadata
    } else if prepared.sparse && !replacement {
        DiffHunkSeparator::LineInfo
    } else {
        DiffHunkSeparator::Simple
    };
    let height = (typography::CODE.line_height * (prepared.display_rows.min(16) as f32)
        + space::SM)
        .clamp(control::BUTTON_SM, column::OUTPUT_MAX);
    v_flex()
        .id(("diff-ready", index))
        .test_support()
        .children(
            prepared
                .contents
                .label()
                .filter(|_| {
                    !matches!(
                        prepared.source.operation,
                        Some(
                            DiffOperation::Deleted
                                | DiffOperation::Renamed { .. }
                                | DiffOperation::Copied { .. }
                        )
                    )
                })
                .map(|label| note(label, cx)),
        )
        .children(prepared.notes.iter().cloned().map(|label| note(label, cx)))
        .when(!ready.state.read(cx).files().is_empty(), |card| {
            card.child(
                Diff::new(&ready.state)
                    .header_visible(false)
                    .line_number(!replacement)
                    .hunk_separator(separator)
                    .h(height),
            )
        })
        .when(!replacement, |card| {
            card.children(context_view::render(index, entity, ready, cx))
        })
        .child(copy_sides(index, &prepared.source, hairline, cx))
        .into_any_element()
}

fn copy_sides(index: usize, source: &Arc<Change>, hairline: Pixels, cx: &App) -> Div {
    let before = source.clone();
    let after = source.clone();
    h_flex()
        .gap(space::XS)
        .px(space::XS)
        .py(space::XXS)
        .border_t(hairline)
        .border_color(Palette::of(cx).surface.divider)
        .when(source.old_text.is_some(), |row| {
            let button = Button::new(("copy-diff-before", index))
                .small()
                .label("Copy before")
                .on_click(move |_, _, cx| {
                    if let Some(text) = &before.old_text {
                        crate::clipboard::write(cx, ClipboardItem::new_string(text.clone()));
                    }
                });
            row.child(adopt(
                ("copy-diff-before", index),
                button,
                Tone::Ghost,
                radius::SM,
                cx,
            ))
        })
        .child(adopt(
            ("copy-diff-after", index),
            Button::new(("copy-diff-after", index))
                .small()
                .label("Copy after")
                .on_click(move |_, _, cx| {
                    crate::clipboard::write(cx, ClipboardItem::new_string(after.new_text.clone()));
                }),
            Tone::Ghost,
            radius::SM,
            cx,
        ))
}

pub(crate) fn operation(operation: Option<&DiffOperation>) -> Option<String> {
    Some(match operation? {
        DiffOperation::Created => "Created".into(),
        DiffOperation::Replacement => "Replacement snippet".into(),
        DiffOperation::Deleted => "Deleted".into(),
        DiffOperation::Renamed { from_path } => format!(
            "Renamed from {}",
            crate::permission::visible_controls(from_path)
        ),
        DiffOperation::Copied { from_path } => format!(
            "Copied from {}",
            crate::permission::visible_controls(from_path)
        ),
        DiffOperation::Modified | DiffOperation::Unknown => return None,
    })
}

pub(crate) fn binary(
    index: usize,
    path: &str,
    operation_kind: Option<&DiffOperation>,
    sizes: (Option<u64>, Option<u64>),
    folder: Option<&str>,
    cx: &App,
) -> impl IntoElement {
    let (directory, name) = path
        .rsplit_once('/')
        .map_or((None, path), |(folder, name)| {
            (Some(if folder.is_empty() { "/" } else { folder }), name)
        });
    TextureCard::sunken()
        .rounded(column::WELL_RADIUS)
        .flat()
        .child(
            h_flex()
                .px(space::SM)
                .py(space::XS)
                .gap(space::SM)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(binary_name(index, name, cx))
                        .children(directory.map(|directory| {
                            div()
                                .truncate()
                                .text_size(typography::SMALL.size)
                                .text_color(Palette::of(cx).text.muted)
                                .child(crate::permission::visible_controls(directory).into_owned())
                        }))
                        .child(
                            div()
                                .id(("binary-description", index))
                                .test_support()
                                .role(Role::Label)
                                .aria_label(binary_description(operation_kind, sizes))
                                .text_size(typography::SMALL.size)
                                .text_color(Palette::of(cx).text.muted)
                                .child(describe_binary(operation_kind, sizes, readable_size)),
                        ),
                )
                .children(folder.map(|root| {
                    crate::conversation::file_target::open_button(
                        ("open-binary-file", index),
                        root,
                        path,
                        cx,
                    )
                })),
        )
}

fn binary_name(index: usize, name: &str, cx: &App) -> impl IntoElement {
    let name = crate::permission::visible_controls(name).into_owned();
    div()
        .id(("binary-name", index))
        .test_support()
        .role(Role::Label)
        .aria_label(name.clone())
        .truncate()
        .text_size(typography::LABEL.size)
        .text_color(Palette::of(cx).text.secondary)
        .child(name)
}

pub(crate) fn binary_description(
    operation_kind: Option<&DiffOperation>,
    sizes: (Option<u64>, Option<u64>),
) -> String {
    describe_binary(operation_kind, sizes, |bytes| format!("{bytes} bytes"))
}

fn describe_binary(
    operation_kind: Option<&DiffOperation>,
    (old, new): (Option<u64>, Option<u64>),
    size: impl Fn(u64) -> String,
) -> String {
    let mut words = vec!["Binary file".to_owned()];
    words.extend(operation(operation_kind));
    words.extend(match (old, new) {
        (Some(old), Some(new)) => Some(format!("{} → {}", size(old), size(new))),
        (Some(old), None) => Some(format!("Before: {}", size(old))),
        (None, Some(new)) => Some(format!("After: {}", size(new))),
        (None, None) => None,
    });
    words.join(" · ")
}

fn readable_size(bytes: u64) -> String {
    match bytes {
        0 => "0 KB".into(),
        1..=999 => format!("{:.3} KB", bytes as f64 / 1_000.),
        1_000..=999_999 => format!("{:.1} KB", bytes as f64 / 1_000.),
        _ => format!("{:.1} MB", bytes as f64 / 1_000_000.),
    }
}

fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .px(space::SM)
        .py(space::XS)
        .text_size(typography::SMALL.size)
        .text_color(Palette::of(cx).text.muted)
        .child(text.into())
}

#[cfg(test)]
mod tests {
    use super::{binary_description, readable_size};

    #[test]
    fn binary_sizes_keep_exact_bytes_and_show_readable_units() {
        assert_eq!(readable_size(1), "0.001 KB");
        assert_eq!(readable_size(4512), "4.5 KB");
        assert_eq!(readable_size(1_230_365), "1.2 MB");
        assert_eq!(
            binary_description(None, (Some(4512), Some(1_230_365))),
            "Binary file · 4512 bytes → 1230365 bytes"
        );
    }
}
