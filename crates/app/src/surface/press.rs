//! The one way a control answers the pointer and the keyboard: [`Press`]
//! paints the control's face behind its content, fades between its rest,
//! hover and pressed faces, and sinks the face under a press, as the
//! approved prototype's `.tex-btn:active` does.
//!
//! GPUI cannot scale a subtree, so a press sinks the painted box (fill,
//! ring and shadows) about its centre by the look's sink, with its corners
//! in step; the words and glyphs on it stay their size and stay crisp. A
//! click acts on its first frame: the motion only shows it.

#[cfg(any(test, feature = "snapshots"))]
pub(crate) mod coverage;
mod follow;
mod look;
pub(crate) mod looks;
mod pointer;

use std::time::Duration;

use gpui_kit::*;

pub(crate) use follow::{By, Follow, Lit, conceal, faded, follow, inked, reveal};
pub(crate) use look::{Face, Look, Mixed, Progress};
use pointer::{Memory, Pointer};

use crate::theme::motion;

/// A state a gallery or a snapshot draws without a pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Forced {
    Hover,
    Pressed,
}

type Apply<E> = Box<dyn FnOnce(E, &Mixed) -> E>;
type Ring<E> = Box<dyn FnOnce(E, bool) -> E>;

/// A control with a painted face that answers hover and press. Its child
/// is the control itself (a button made clear, a row's line); the face is
/// painted under it at the child's bounds.
pub(crate) struct Press<E> {
    id: ElementId,
    child: Option<E>,
    look: Look,
    radius: Corners<Pixels>,
    fade: Duration,
    disabled: bool,
    held: bool,
    forced: Option<Forced>,
    apply: Option<Apply<E>>,
    ring: Option<Ring<E>>,
}

impl<E: IntoElement + 'static> Press<E> {
    /// `child` drawn on `look`, fading over `fade`.
    #[must_use]
    pub(crate) fn new(id: impl Into<ElementId>, child: E, look: Look, fade: Duration) -> Self {
        Self {
            id: id.into(),
            child: Some(child),
            look,
            radius: Corners::default(),
            fade,
            disabled: false,
            held: false,
            forced: None,
            apply: None,
            ring: None,
        }
    }

    /// Change the control itself after the press is made: its click
    /// handler, its tooltip.
    #[must_use]
    pub(crate) fn map(mut self, map: impl FnOnce(E) -> E) -> Self {
        self.child = self.child.map(map);
        self
    }

    /// The face's corner radius.
    #[must_use]
    pub(crate) fn rounded(mut self, radius: Pixels) -> Self {
        self.radius = Corners::all(radius);
        self
    }

    /// The face's corners one by one: a strip rounded at its top.
    #[must_use]
    pub(crate) fn corners(mut self, radius: Corners<Pixels>) -> Self {
        self.radius = radius;
        self
    }

    /// A disabled control keeps its rest face and never sinks.
    #[must_use]
    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Show the quiet parts ([`reveal`]) without a pointer: a row under the
    /// keyboard cursor, a folded folder's chevron.
    #[must_use]
    pub(crate) fn held(mut self, held: bool) -> Self {
        self.held = held;
        self
    }

    /// Draw a state without a pointer, for galleries.
    #[must_use]
    pub(crate) fn forced(mut self, forced: Option<Forced>) -> Self {
        self.forced = forced;
        self
    }

    /// Restyle the child with the mixed look before it is laid out: the
    /// ink of a button's words.
    #[must_use]
    pub(crate) fn apply(mut self, apply: impl FnOnce(E, &Mixed) -> E + 'static) -> Self {
        self.apply = Some(Box::new(apply));
        self
    }

    /// Show the control's focus ring for keyboard focus only, as CSS's
    /// `:focus-visible` does: `ring` is told whether the last input came
    /// from the keyboard, so a pointer click never leaves a ring behind.
    #[must_use]
    pub(crate) fn keyboard_ring(mut self, ring: impl FnOnce(E, bool) -> E + 'static) -> Self {
        self.ring = Some(Box::new(ring));
        self
    }

    /// The control restyled for this frame: the mixed look's ink, the
    /// focus ring when the keyboard moved focus.
    fn dressed(&mut self, mixed: &Mixed, window: &Window) -> AnyElement {
        let child = match (self.child.take(), self.apply.take()) {
            (Some(child), Some(apply)) => apply(child, mixed),
            (Some(child), None) => child,
            (None, _) => return div().into_any_element(),
        };
        match self.ring.take() {
            Some(ring) => ring(child, window.last_input_was_keyboard()).into_any_element(),
            None => child.into_any_element(),
        }
    }

    /// Where each state has come to at `now`, and whether anything still
    /// moves.
    fn advance(&self, memory: &mut Memory, now: std::time::Instant, cx: &App) -> (Progress, bool) {
        let pointer = &memory.pointer;
        let key = pointer.key_held(now);
        let (hovered, pressed) = match (self.disabled, self.forced) {
            (true, _) => (false, false),
            (false, Some(Forced::Hover)) => (true, false),
            (false, Some(Forced::Pressed)) => (true, true),
            (false, None) => (pointer.hovered.get(), pointer.down.get() || key),
        };
        let fade = motion::duration_for(self.fade, cx);
        let press = motion::duration_for(motion::PRESS, cx);
        let on = |state: bool| if state { 1. } else { 0. };
        memory.hover = memory.hover.toward(on(hovered), now, fade);
        memory.press = memory.press.toward(on(pressed), now, press);
        memory.shown = memory.shown.toward(on(hovered || self.held), now, fade);
        let progress = Progress {
            hover: memory.hover.value(now),
            press: memory.press.value(now),
            shown: memory.shown.value(now),
        };
        let moving =
            memory.hover.moving(now) || memory.press.moving(now) || memory.shown.moving(now) || key;
        (progress, moving)
    }
}

/// What a press keeps between layout and paint.
pub(crate) struct Laid {
    child: AnyElement,
    mixed: Mixed,
    lit: Lit,
    pointer: std::rc::Rc<Pointer>,
}

impl<E: Styled + IntoElement + 'static> Press<E> {
    /// The words of the control take the face's ink as it changes.
    #[must_use]
    pub(crate) fn inked(self) -> Self {
        self.apply(|control, mixed| match mixed.ink {
            Some(ink) => control.text_color(ink),
            None => control,
        })
    }
}

impl<E: IntoElement + 'static> Element for Press<E> {
    type RequestLayoutState = Laid;
    type PrepaintState = Option<Hitbox>;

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
    ) -> (LayoutId, Laid) {
        let now = cx.background_executor().now();
        let (progress, moving, pointer) = match global_id {
            Some(global_id) => window.with_element_state(global_id, |memory, _| {
                let mut memory = memory.unwrap_or_else(|| Memory::new(now));
                let (progress, moving) = self.advance(&mut memory, now, cx);
                ((progress, moving, memory.pointer.clone()), memory)
            }),
            None => (Progress::default(), false, std::rc::Rc::default()),
        };
        if moving {
            window.request_animation_frame();
        }
        let mixed = self.look.at(progress);
        let lit = Lit {
            progress,
            hovered: pointer.hovered.get() && !self.disabled,
            ink: mixed.ink,
        };
        let child = self.dressed(&mixed, window);
        let mut laid = Laid {
            child,
            mixed,
            lit,
            pointer,
        };
        let layout = follow::within(lit, cx, |cx| laid.child.request_layout(window, cx));
        (layout, laid)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Hitbox> {
        follow::within(laid.lit, cx, |cx| laid.child.prepaint(window, cx));
        // Inserted after the content, so a hovered action inside the row
        // (which blocks what lies under it) still counts as the row's hover,
        // as `:hover` does in CSS.
        (!self.disabled && self.forced.is_none())
            .then(|| window.insert_hitbox(bounds, HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        laid: &mut Laid,
        hitbox: &mut Option<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Listeners first, while this element's dispatch node is the active
        // one: a key pressed on the focused control inside reaches it.
        if let Some(hitbox) = hitbox.take() {
            pointer::listen(hitbox, laid.pointer.clone(), window);
        }
        paint_face(bounds, self.radius, self.look.ring, &laid.mixed, window);
        follow::within(laid.lit, cx, |cx| laid.child.paint(window, cx));
        #[cfg(feature = "snapshots")]
        probe::record(&self.id, laid.lit.progress);
    }
}

/// Paint `mixed` sunk about the centre of `bounds`: drop shadows, the fill
/// with its ring, then inset shadows, as GPUI paints a styled box.
fn paint_face(
    bounds: Bounds<Pixels>,
    radius: Corners<Pixels>,
    ring: Pixels,
    mixed: &Mixed,
    window: &mut Window,
) {
    let face = Bounds::centered_at(
        bounds.center(),
        size(
            bounds.size.width * mixed.scale,
            bounds.size.height * mixed.scale,
        ),
    );
    let radii = radius.map(|corner| *corner * mixed.scale);
    window.paint_drop_shadows(face, radii, &mixed.shadow);
    let visible = mixed.top.a > 0. || mixed.bottom.a > 0. || mixed.border.a > 0.;
    if visible {
        let fill = linear_gradient(
            180.,
            linear_color_stop(mixed.top, 0.),
            linear_color_stop(mixed.bottom, 1.),
        );
        window.paint_quad(quad(
            face,
            radii,
            fill,
            Edges::all(ring),
            mixed.border,
            BorderStyle::Solid,
        ));
    }
    window.paint_inset_shadows(face, radii, &mixed.shadow);
}

/// What off-screen checks read back: where each control's states were when
/// it was last painted.
#[cfg(feature = "snapshots")]
pub(crate) mod probe {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use gpui_kit::ElementId;

    use super::Progress;

    thread_local! {
        static PAINTED: RefCell<HashMap<String, Progress>> = RefCell::new(HashMap::new());
    }

    pub(super) fn record(id: &ElementId, progress: Progress) {
        PAINTED.with(|painted| painted.borrow_mut().insert(id.to_string(), progress));
    }

    /// The last painted progress of the control with `id`.
    pub(crate) fn read(id: &str) -> Option<Progress> {
        PAINTED.with(|painted| painted.borrow().get(id).copied())
    }
}
