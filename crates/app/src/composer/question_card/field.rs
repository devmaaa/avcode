//! Render each question as literal text, accessible choice rows and an optional editor.

use avcode_events::{Question, QuestionOption};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::{Card, Field, WorkspaceView};
use crate::permission::value::{self, ValueLine};
use crate::permission::visible_label;
use crate::theme::scale::{border, column, control, icon, radius, space, typography};
use crate::theme::tokens::Palette;

pub(super) fn estimated_height(question: &Question) -> Pixels {
    let lines = question
        .text
        .lines()
        .count()
        .max(question.text.chars().count().div_ceil(55));
    let header = usize::from(question.header.is_some());
    let descriptions = question
        .options
        .iter()
        .filter(|option| option.description.is_some())
        .count();
    typography::LABEL.line_height * (lines + header + descriptions) as f32
        + control::LIST_ROW * question.options.len() as f32
        + control::INPUT_MD * usize::from(question.free_text) as f32
        + space::SM
}

pub(super) fn render(
    card: &Card<'_>,
    index: usize,
    question: &Question,
    field: &Field,
    cx: &Context<WorkspaceView>,
) -> impl IntoElement {
    let palette = Palette::of(cx);
    let text = visible_label(&question.text).into_owned();
    let no_glyph = crate::composer::glyph_coverage::undrawable(
        question.options.iter().map(|option| option.label.as_str()),
        cx,
    );
    let labels = ValueLine::choices(
        question.options.iter().map(|option| option.label.as_str()),
        &no_glyph,
    );
    v_flex()
        .id(("question-field", index))
        .role(Role::Group)
        .aria_label(if question.required {
            format!("{text} Required")
        } else {
            text.clone()
        })
        .gap(space::XS)
        .flex_none()
        .min_w_0()
        .child(
            // "Required" sits in one place for every question: at the end of
            // the question's first line, whether or not it has a header.
            h_flex()
                .items_start()
                .gap(space::SM)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .children(question.header.as_ref().map(|title| {
                            div()
                                .min_w_0()
                                .text_size(typography::SMALL.size)
                                .line_height(typography::SMALL.line_height)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(palette.text.secondary)
                                .child(visible_label(title).into_owned())
                        }))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(typography::LABEL.size)
                                .line_height(typography::LABEL.line_height)
                                .text_color(palette.text.primary)
                                .whitespace_normal()
                                .child(text.clone()),
                        ),
                )
                .children(question.required.then(|| required(cx))),
        )
        .children(
            question
                .options
                .iter()
                .zip(&labels)
                .zip(&field.options)
                .enumerate()
                .map(|(choice, ((option, label), focus))| {
                    option_row(
                        card,
                        (index, choice),
                        question,
                        (option, label),
                        (focus, field.selected.contains(&choice)),
                        cx,
                    )
                }),
        )
        .children(option_note(&labels, cx))
        .children(field.text.as_ref().map(|editor| {
            let label = if question.options.is_empty() {
                "Your answer"
            } else {
                "Other"
            };
            let input = Textarea::new(editor)
                .aria_label(format!("{label}: {text}"))
                .disabled(!card.editable);
            let label = div()
                .flex_none()
                .text_size(typography::SMALL.size)
                .line_height(typography::SMALL.line_height)
                .text_color(palette.text.secondary)
                .child(label);
            // The label always sits above the field, as in a form.
            v_flex()
                .id(("question-text", index))
                .test_support()
                .pt(space::XXS)
                .gap(space::XXS)
                .child(label)
                .child(div().min_w_0().w_full().child(input))
        }))
}

/// What the underlines in the option labels mean.
fn option_note(labels: &[ValueLine], cx: &App) -> Option<impl IntoElement + use<>> {
    let mut marked = 0;
    let uncomposed: usize = labels.iter().map(|line| line.uncomposed).sum();
    let mut kinds: Vec<String> = Vec::new();
    for line in labels {
        marked += line.marked_count;
        for kind in line.kinds.iter().cloned() {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
    }
    let line = |id: &'static str, text: String| {
        div()
            .id(id)
            .test_support()
            .role(Role::Note)
            .aria_label(text.clone())
            .min_w_0()
            .text_size(typography::SMALL.size)
            .line_height(typography::SMALL.line_height)
            .text_color(Palette::of(cx).text.muted)
            .child(text)
    };
    (marked > 0 || uncomposed > 0).then(|| {
        v_flex()
            .children(
                (marked > 0)
                    .then(|| line("question-option-confusables", value::note(marked, &kinds))),
            )
            .children((uncomposed > 0).then(|| {
                line(
                    "question-option-uncomposed",
                    value::uncomposed_note(uncomposed),
                )
            }))
    })
}

fn required(cx: &App) -> Div {
    div()
        .flex_none()
        .text_size(typography::SMALL.size)
        .line_height(typography::LABEL.line_height)
        .text_color(Palette::of(cx).text.muted)
        .child("Required")
}

fn option_row(
    card: &Card<'_>,
    (field, option): (usize, usize),
    question: &Question,
    (choice, label_line): (&QuestionOption, &ValueLine),
    (focus, selected): (&FocusHandle, bool),
    cx: &Context<WorkspaceView>,
) -> AnyElement {
    let palette = Palette::of(cx);
    let (thread, id) = (card.key.0.clone(), card.key.1.clone());
    let element = SharedString::from(format!("question-option-{field}-{option}"));
    // The label is returned verbatim as the answer: an exact value, spelled
    // among its sibling choices (`ValueLine::choices`).
    let label = label_line.text.clone();
    let description = choice
        .description
        .as_deref()
        .map(|text| visible_label(text).into_owned());
    let name = description
        .as_ref()
        .map_or_else(|| label.clone(), |desc| format!("{label}, {desc}"));
    // The row is as tall as the card's buttons, so options and actions keep
    // one rhythm.
    let content = h_flex()
        .w_full()
        .min_h(control::BUTTON_SM)
        .px(space::SM)
        .py(space::XXS)
        .gap(space::SM)
        .child(indicator(question.multi_select, selected, cx))
        .child(
            v_flex()
                .min_w_0()
                .flex_1()
                .text_size(typography::LABEL.size)
                .line_height(typography::LABEL.line_height)
                .text_color(palette.text.primary)
                .child(crate::composer::reviewed_value::Exact::new(
                    format!("question-option-{field}-{option}"),
                    label_line.clone(),
                ))
                .children(description.map(|detail| {
                    div()
                        .text_size(typography::SMALL.size)
                        .text_color(palette.text.muted)
                        .child(detail)
                })),
        );
    let view = cx.weak_entity();
    let choose = move |window: &mut Window, cx: &mut App| {
        let _ = view.update(cx, |view, cx| {
            view.choose_question_option((&thread, &id), field, option, window, cx);
        });
    };
    let control = if question.multi_select {
        base::Checkbox::new("checkbox")
            .w_full()
            .checked(selected)
            .disabled(!card.editable)
            .track_focus(focus)
            .accessibility_label(name)
            .child(content)
            .on_change(move |_, _, window, cx| choose(window, cx))
            .into_any_element()
    } else {
        base::Radio::new("radio")
            .w_full()
            .checked(selected)
            .disabled(!card.editable)
            .track_focus(focus)
            .accessibility_label(name)
            .set_position(option + 1, question.options.len())
            .child(content)
            .on_change(move |_, _, window, cx| choose(window, cx))
            .into_any_element()
    };
    div()
        .id(element)
        .test_support()
        .flex_none()
        .rounded(column::WELL_RADIUS)
        .border(border::STANDARD)
        .border_color(if card.focused.as_ref() == Some(focus) {
            palette.accent.focus_ring
        } else {
            palette.surface.divider
        })
        .bg(if selected {
            palette.control.selected
        } else {
            palette.surface.sunken.background
        })
        .child(control)
        .into_any_element()
}

fn indicator(multiple: bool, selected: bool, cx: &App) -> Div {
    let palette = Palette::of(cx);
    h_flex()
        .justify_center()
        .size(icon::SM)
        .flex_none()
        .rounded(if multiple { radius::SM } else { icon::SM })
        .border_1()
        .border_color(if selected {
            palette.accent.focus_ring
        } else {
            palette.text.muted
        })
        .children(selected.then(|| {
            svg()
                .path("icons/check.svg")
                .size(icon::XS)
                .text_color(palette.text.primary)
        }))
}
