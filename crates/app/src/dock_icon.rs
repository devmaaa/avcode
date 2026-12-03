//! The Dock icon of a development copy.
//!
//! An installed build takes its icon from its app bundle. Every other build
//! runs as a bare executable, which the Dock draws with a generic icon, so
//! such a copy sets the Dev icon itself and is easy to tell from an
//! installed one.

#[cfg(all(
    target_os = "macos",
    not(all(feature = "installed", not(debug_assertions)))
))]
mod macos;

/// Shows the Dev icon in the Dock when this copy is a development one.
pub(crate) fn show_development(_cx: &gpui_kit::App) {
    #[cfg(all(
        target_os = "macos",
        not(all(feature = "installed", not(debug_assertions)))
    ))]
    if !macos::show() {
        log::warn!("could not set the development Dock icon");
    }
}
