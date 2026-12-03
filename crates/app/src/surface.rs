//! Native GPUI surface, chrome-control and status primitives built on [`crate::theme`].
//!
//! Screens adopt these primitives instead of hand-styling borders, shadows,
//! icon buttons and badges:
//!
//! - [`TextureCard`] (with [`card_header`], [`card_title`], [`card_description`],
//!   [`card_content`], [`card_footer`] and [`etched_separator`]) draws a layered
//!   tactile container with an outer hairline, a concentric inner highlight and
//!   optional elevation.
//! - [`IconButton`] draws a quiet chrome icon control with an accessible hit
//!   area (`>= 24px`, `28px` default), optical centering and full interaction states.
//! - [`StatusPill`] draws a semantic status pill pairing a color-coded icon or
//!   dot mark with a short label so color is never the sole indicator.
//! - [`EmptyState`] draws every empty place the same way.
//! - [`KeyCap`] draws a keyboard shortcut beside a label in one quiet style.
//! - [`press::Press`] gives every button and row its hover fade and its
//!   press: the face sinks under the pointer as the prototype's does;
//!   [`press::reveal`] and [`press::inked`] let parts inside follow it.
//! - [`appear`], [`fade_in`] and [`enter`] are the entrances, and [`tweened`]
//!   moves a value toward a target (a chevron that turns), timed by
//!   `theme::motion`.
//! - [`harness_mark`] draws a harness's glyph in its brand tint.
//! - [`EdgeOf`] rounds a child's corners where it meets a rounded surface's
//!   edge, since GPUI clips children to rectangles only.
#![cfg_attr(
    not(feature = "snapshots"),
    allow(
        unused_imports,
        dead_code,
        reason = "the screens adopt these primitives in the next design round; the gallery scene uses them today"
    )
)]

mod appear;
mod badge;
mod banner;
mod button;
mod card;
mod dot;
mod edge;
mod empty;
pub(crate) mod harness_mark;
mod key_cap;
mod pip_meter;
pub(crate) mod press;
mod scroll_area;
pub(crate) mod texture_button;
mod tweened;

pub(crate) use appear::{Entrance, appear, enter, fade_in, settling};
pub(crate) use badge::StatusPill;
pub(crate) use banner::banner;
pub(crate) use button::{IconButton, IconButtonState};
pub(crate) use card::{
    EtchedSeparator, EtchedSeparatorVertical, TextureCard, card_content, card_description,
    card_footer, card_header, card_title, etched_separator,
};
pub(crate) use dot::attention_dot;
pub(crate) use edge::{Edge, EdgeOf};
pub(crate) use empty::EmptyState;
pub(crate) use harness_mark::harness_mark;
pub(crate) use key_cap::KeyCap;
pub(crate) use pip_meter::PipMeter;
pub(crate) use scroll_area::{scroll_area, vertical_scrollbar};
pub(crate) use tweened::{turned, tweened};
