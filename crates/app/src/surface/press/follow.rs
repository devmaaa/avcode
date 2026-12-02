//! Parts inside a pressable control that follow its state: the quiet actions
//! a row shows under the pointer, the glyph that takes the hover's ink. A
//! [`Follow`] reads the nearest enclosing press while it is laid out.

use gpui_kit::*;

use super::Progress;

/// What a press tells the parts inside it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Lit {
    pub(crate) progress: Progress,
    /// The pointer is over the control now (for parts that switch, not fade).
    pub(crate) hovered: bool,
    /// The ink of the control's words at this moment, when its look has one.
    pub(crate) ink: Option<Hsla>,
}

/// The presses being drawn, innermost last.
#[derive(Default)]
struct Stack(Vec<Lit>);

impl Global for Stack {}

/// Run `f` with `lit` as the innermost press.
pub(super) fn within<R>(lit: Lit, cx: &mut App, f: impl FnOnce(&mut App) -> R) -> R {
    cx.default_global::<Stack>().0.push(lit);
    let result = f(cx);
    cx.default_global::<Stack>().0.pop();
    result
}

type Restyle<E> = Box<dyn FnOnce(E, Lit) -> AnyElement>;

/// An element restyled by the state of the press around it, at layout.
/// Outside any press it is drawn at rest.
pub(crate) struct Follow<E> {
    inner: Option<E>,
    restyle: Option<Restyle<E>>,
}

/// Restyle `element` by the enclosing press's state; the restyled element
/// may be another element around it.
pub(crate) fn follow<E: IntoElement + 'static, R: IntoElement + 'static>(
    element: E,
    restyle: impl FnOnce(E, Lit) -> R + 'static,
) -> Follow<E> {
    Follow {
        inner: Some(element),
        restyle: Some(Box::new(move |element, lit| {
            restyle(element, lit).into_any_element()
        })),
    }
}

/// Which of a press's states a part follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum By {
    /// The pointer over the control, or the control held (a row under the
    /// keyboard cursor).
    Shown,
}

impl By {
    fn of(self, lit: Lit) -> f32 {
        match self {
            Self::Shown => lit.progress.shown,
        }
    }
}

/// `element` at `strength` (0 to 1): neither painted nor hit at 0.
pub(crate) fn faded<E: Styled>(element: E, strength: f32) -> E {
    if strength <= 0. {
        element.invisible()
    } else {
        element.opacity(strength.min(1.))
    }
}

/// A quiet part shown while the control is hovered or held: it fades in
/// with the press and is neither painted nor hit while fully hidden.
pub(crate) fn reveal<E: Styled + IntoElement + 'static>(element: E, by: By) -> Follow<E> {
    follow(element, move |element, lit| faded(element, by.of(lit)))
}

/// The part a [`reveal`] replaces: it fades out as the other fades in.
pub(crate) fn conceal<E: Styled + IntoElement + 'static>(element: E, by: By) -> Follow<E> {
    follow(element, move |element, lit| faded(element, 1. - by.of(lit)))
}

/// A glyph or word in the press's ink; outside a press, or when the look
/// has no ink, it keeps its own colour.
pub(crate) fn inked<E: Styled + IntoElement + 'static>(element: E) -> Follow<E> {
    follow(element, |element, lit| match lit.ink {
        Some(ink) => element.text_color(ink),
        None => element,
    })
}

impl<E: IntoElement + 'static> Element for Follow<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let lit = cx
            .try_global::<Stack>()
            .and_then(|stack| stack.0.last().copied())
            .unwrap_or_default();
        let mut element = match (self.inner.take(), self.restyle.take()) {
            (Some(inner), Some(restyle)) => restyle(inner, lit).into_any_element(),
            (Some(inner), None) => inner.into_any_element(),
            (None, _) => div().into_any_element(),
        };
        (element.request_layout(window, cx), element)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        element: &mut AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        element: &mut AnyElement,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}
