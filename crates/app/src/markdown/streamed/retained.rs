//! A settled block keeps its measured height. GPUI can replay its paint
//! while its bounds hold still, and skip it outside the conversation clip.

use std::panic::Location;

use gpui_kit::*;

use super::BlockView;

#[derive(PartialEq)]
pub(super) struct Metrics {
    font: TextStyle,
    rem: Pixels,
    viewport: Size<Pixels>,
    wrapped: bool,
}

impl Metrics {
    pub(super) fn new(window: &Window, wrapped: bool) -> Self {
        Self {
            font: window.text_style(),
            rem: window.rem_size(),
            viewport: window.viewport_size(),
            wrapped,
        }
    }
}

pub(super) struct Retained {
    pub(super) block: Entity<BlockView>,
    pub(super) size: Size<Pixels>,
}

impl Element for Retained {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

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
        let style = Style {
            size: size(relative(1.).into(), self.size.height.into()),
            ..Style::default()
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let same_width = bounds.size.width == self.size.width;
        if same_width && !bounds.intersects(&window.content_mask().bounds) {
            return None;
        }

        let mut block = self
            .block
            .clone()
            .cached(StyleRefinement::default().w_full().h(bounds.size.height))
            .into_any_element();
        block.prepaint_as_root(bounds.origin, bounds.size.into(), window, cx);
        // A sidebar resize can change the reply's width without changing
        // the window. Use the new measured height on the next frame.
        if self.block.read(cx).state.read(cx).bounds().size.height != self.size.height {
            window.request_animation_frame();
        }
        Some(block)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        element: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(block) = element {
            block.paint(window, cx);
        }
    }
}
