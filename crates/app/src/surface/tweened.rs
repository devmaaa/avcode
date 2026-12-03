//! A value that follows a target over a duration, applied to an element:
//! a chevron that turns while its shelf is open, a guide that brightens. A
//! change of mind halfway turns back from where the value is.

use std::time::Duration;

use gpui_kit::*;

use crate::theme::motion::{self, Tween};

type Apply<E> = Box<dyn FnOnce(E, f32) -> E>;

/// An element drawn at a value between 0 and 1 that moves toward `target`.
pub(crate) struct Tweened<E> {
    id: ElementId,
    inner: Option<E>,
    target: f32,
    duration: Duration,
    apply: Option<Apply<E>>,
}

/// Draw `element` at a value that moves to `target` over `duration`, once
/// per change of target; a newly drawn element starts at its target.
pub(crate) fn tweened<E: IntoElement + 'static>(
    id: impl Into<ElementId>,
    element: E,
    (target, duration): (f32, Duration),
    apply: impl FnOnce(E, f32) -> E + 'static,
) -> Tweened<E> {
    Tweened {
        id: id.into(),
        inner: Some(element),
        target,
        duration,
        apply: Some(Box::new(apply)),
    }
}

/// A chevron turned by `turns` of a full circle when `on`, moving over
/// `duration` (the pill's `.chev-flip`, the folder's folded chevron).
pub(crate) fn turned(
    id: impl Into<ElementId>,
    chevron: Svg,
    (on, turns): (bool, f32),
    duration: Duration,
) -> Tweened<Svg> {
    tweened(
        id,
        chevron,
        (if on { 1. } else { 0. }, duration),
        move |chevron, value| {
            chevron.with_transformation(Transformation::rotate(radians(
                value * turns * std::f32::consts::TAU,
            )))
        },
    )
}

impl<E: IntoElement + 'static> Element for Tweened<E> {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, AnyElement) {
        let now = cx.background_executor().now();
        let duration = motion::duration_for(self.duration, cx);
        let target = self.target;
        let (value, moving) = match global_id {
            Some(global_id) => window.with_element_state(global_id, |tween: Option<Tween>, _| {
                let tween = tween
                    .unwrap_or_else(|| Tween::rest(target, now))
                    .toward(target, now, duration);
                ((tween.value(now), tween.moving(now)), tween)
            }),
            None => (target, false),
        };
        if moving {
            window.request_animation_frame();
        }
        let mut element = match (self.inner.take(), self.apply.take()) {
            (Some(inner), Some(apply)) => apply(inner, value).into_any_element(),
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
