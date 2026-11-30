//! A full-width element whose height is a pure function of the width it is given.
//!
//! The chart's layout rules (orientation, height) depend on the reply column's real
//! width, which is only known during layout. This element asks the layout engine for
//! that width and answers with the height, so a chart and its streaming placeholder
//! have their final height on the first frame and the thread never jumps.

use std::panic::Location;
use std::sync::Arc;

use gpui_kit::{
    App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    Pixels, Style, Window, px, relative, size,
};

/// Width used when the layout engine offers no definite width (never in a thread).
const FALLBACK_WIDTH: f32 = 600.0;

pub(crate) struct MeasuredHeight {
    height: Arc<dyn Fn(f32) -> f32 + Send + Sync>,
}

/// A spacer as wide as its parent and as tall as `height(width)`.
pub(crate) fn measured_height(
    height: impl Fn(f32) -> f32 + Send + Sync + 'static,
) -> MeasuredHeight {
    MeasuredHeight {
        height: Arc::new(height),
    }
}

impl Element for MeasuredHeight {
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
        _: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        let height = self.height.clone();
        let id = window.request_measured_layout(style, move |known, available, _, _| {
            let width = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(width) => width,
                _ => px(FALLBACK_WIDTH),
            });
            size(width, px(height(width.as_f32())))
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        _: &mut Window,
        _: &mut App,
    ) {
    }
}
