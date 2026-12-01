//! Count app row building and GPUI's layout and paint calls during a sample.

use std::cell::Cell;
use std::panic::Location;

use gpui_kit::{
    AnyElement, App, Bounds, BoxShadow, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement as _, LayoutId, Pixels, Window,
};
use serde_json::{Value, json};

#[derive(Default, Clone, Copy)]
struct Counts {
    engine_events: usize,
    rows: usize,
    layouts: usize,
    paints: usize,
    sidebar_rows: usize,
    cards: usize,
    shadow_layers: usize,
}

thread_local! {
    static FRAME: Cell<Option<Counts>> = const { Cell::new(None) };
    static ONE_SHADOW: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn start() {
    FRAME.set(Some(Counts::default()));
}

pub(super) fn finish() -> Value {
    let counts = FRAME.take().unwrap_or_default();
    json!({
        "engine_events": counts.engine_events,
        "conversation_rows_built": counts.rows,
        "conversation_rows_laid_out": counts.layouts,
        "conversation_rows_painted": counts.paints,
        "sidebar_rows_built": counts.sidebar_rows,
        "cards_built": counts.cards,
        "card_shadow_layers": counts.shadow_layers,
    })
}

fn count(f: impl FnOnce(&mut Counts)) {
    if let Some(mut counts) = FRAME.get() {
        f(&mut counts);
        FRAME.set(Some(counts));
    }
}

pub(crate) fn events(count_received: usize) {
    count(|counts| counts.engine_events += count_received);
}

pub(crate) fn sidebar_row() {
    count(|counts| counts.sidebar_rows += 1);
}

pub(super) fn use_one_shadow(value: bool) {
    ONE_SHADOW.set(value);
}

pub(crate) fn card(mut shadows: Vec<BoxShadow>) -> Vec<BoxShadow> {
    if ONE_SHADOW.get() {
        shadows.truncate(1);
    }
    count(|counts| {
        counts.cards += 1;
        counts.shadow_layers += shadows.len();
    });
    shadows
}

pub(crate) fn row(element: AnyElement) -> AnyElement {
    if FRAME.get().is_some() {
        count(|counts| counts.rows += 1);
        Row(element).into_any_element()
    } else {
        element
    }
}

struct Row(AnyElement);

impl Element for Row {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        count(|counts| counts.layouts += 1);
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        count(|counts| counts.paints += 1);
        self.0.paint(window, cx);
    }
}
