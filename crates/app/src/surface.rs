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
//! - [`appear`] and [`fade_in`] are the entrances, timed by `theme::motion`.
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
mod empty;
mod key_cap;

pub(crate) use appear::{appear, fade_in, settling};
pub(crate) use badge::StatusPill;
pub(crate) use banner::banner;
pub(crate) use button::{IconButton, IconButtonState};
pub(crate) use card::{
    EtchedSeparator, TextureCard, card_content, card_description, card_footer, card_header,
    card_title, etched_separator,
};
pub(crate) use empty::EmptyState;
pub(crate) use key_cap::KeyCap;
