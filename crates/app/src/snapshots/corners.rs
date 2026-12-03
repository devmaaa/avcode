//! `snapshot corner-checks`: every rounded surface keeps its rounded corners.
//!
//! GPUI clips children to rectangles, so a child's fill along a rounded
//! edge can paint a square corner over the round one (see
//! `surface::EdgeOf`). This draws each surface in both themes and samples
//! each rounded corner: the pixel just inside the square corner must show
//! what is behind the surface, not the fill a little further along the edge.
//! Where the fill is within a faint tint of what is behind it, a square
//! corner could not be seen and the corner is not judged.

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{Bounds, Pixels, px, size};

use super::prototype::Scene;
use super::{Fixture, Result};

/// Which corners of a surface are rounded: top left, top right, bottom
/// right, bottom left.
type Corners = [bool; 4];
const ALL: Corners = [true; 4];
const TOP: Corners = [true, true, false, false];

struct Surface {
    id: &'static str,
    radius: f32,
    /// A transparent border between the element's box and the surface.
    inset: f32,
    corners: Corners,
}

const fn surface(id: &'static str, radius: f32, corners: Corners) -> Surface {
    Surface {
        id,
        radius,
        inset: 0.,
        corners,
    }
}

struct Case {
    scene: Scene,
    keys: &'static [&'static str],
    surfaces: &'static [Surface],
}

const CASES: &[Case] = &[
    Case {
        scene: Scene::Closed,
        keys: &[],
        surfaces: &[surface("composer-editor", 18., ALL)],
    },
    Case {
        scene: Scene::Closed,
        keys: &["cmd-k"],
        surfaces: &[surface("thread-switcher", 18., ALL)],
    },
    Case {
        scene: Scene::Closed,
        // To the idle thread below the open parent's two children.
        keys: &["f6", "down", "down", "down", "cmd-backspace"],
        surfaces: &[surface("delete-thread-confirmation", 14., ALL)],
    },
    Case {
        scene: Scene::Shelf,
        keys: &[],
        surfaces: &[Surface {
            id: "harness-shelf",
            radius: 18.,
            inset: 2.,
            corners: TOP,
        }],
    },
    Case {
        scene: Scene::Mode,
        keys: &[],
        surfaces: &[Surface {
            id: "mode-shelf",
            radius: 18.,
            inset: 2.,
            corners: TOP,
        }],
    },
    Case {
        scene: Scene::NewThread,
        keys: &[],
        surfaces: &[Surface {
            id: "folder-shelf",
            radius: 18.,
            inset: 2.,
            corners: TOP,
        }],
    },
    Case {
        scene: Scene::Deck,
        keys: &[],
        surfaces: &[Surface {
            id: "permission-decision",
            radius: 18.,
            inset: 2.,
            corners: TOP,
        }],
    },
    Case {
        scene: Scene::DeckTucked,
        keys: &[],
        surfaces: &[surface("deck-tucked-bar", 14., TOP)],
    },
    Case {
        scene: Scene::Settings,
        keys: &[],
        surfaces: &[surface("settings-modal-card", 15., ALL)],
    },
    Case {
        scene: Scene::Navigator,
        keys: &[],
        surfaces: &[surface("dir-picker-card", 14., ALL)],
    },
];

pub(super) fn check() -> Result<()> {
    let mut failures = Vec::new();
    for (label, mode) in [("light", ThemeMode::Light), ("dark", ThemeMode::Dark)] {
        for case in CASES {
            let mut fixture = case.scene.fixture(size(px(1280.), px(860.)), mode)?;
            case.scene.play(&mut fixture)?;
            for key in case.keys {
                fixture.window(|window, cx| window.press(key, cx))?;
                fixture.frame()?;
            }
            fixture.frame()?;
            let picture = Picture::of(&mut fixture)?;
            for surface in case.surfaces {
                let bounds = fixture
                    .window(|window, _| window.try_find(surface.id).map(|node| node.bounds()))?
                    .ok_or_else(|| format!("{} is not drawn ({label})", surface.id))?;
                failures.extend(
                    picture
                        .square_corners(bounds, surface)
                        .into_iter()
                        .map(|corner| format!("{} {corner} corner ({label})", surface.id)),
                );
            }
        }
    }
    if failures.is_empty() {
        log::info!("Corner checks passed.");
        Ok(())
    } else {
        Err(format!("square corners: {}", failures.join(", ")).into())
    }
}

/// The window's picture as plain RGBA rows.
struct Picture {
    width: u32,
    height: u32,
    scale: f32,
    pixels: Vec<u8>,
}

type Rgb = [i32; 3];

impl Picture {
    fn of(fixture: &mut Fixture) -> Result<Self> {
        let window = fixture.window(|window, _| window.viewport_size().width)?;
        let image = fixture.cx.capture_screenshot(fixture.window.into())?;
        let (width, height) = (image.width(), image.height());
        Ok(Self {
            width,
            height,
            scale: width as f32 / f32::from(window),
            pixels: image.into_raw(),
        })
    }

    /// The pixel at a point given in device pixels.
    fn at(&self, x: f32, y: f32) -> Option<Rgb> {
        if x < 0. || y < 0. {
            return None;
        }
        let (x, y) = (x as u32, y as u32);
        if x >= self.width || y >= self.height {
            return None;
        }
        let start = ((y * self.width + x) * 4) as usize;
        let pixel = self.pixels.get(start..start + 3)?;
        Some([
            i32::from(pixel[0]),
            i32::from(pixel[1]),
            i32::from(pixel[2]),
        ])
    }

    /// The names of the rounded corners that show the fill instead.
    fn square_corners(&self, bounds: Bounds<Pixels>, surface: &Surface) -> Vec<&'static str> {
        let s = self.scale;
        let left = (f32::from(bounds.origin.x) + surface.inset) * s;
        let top = (f32::from(bounds.origin.y) + surface.inset) * s;
        let right = (f32::from(bounds.origin.x + bounds.size.width) - surface.inset) * s;
        let bottom = (f32::from(bounds.origin.y + bounds.size.height) - surface.inset) * s;
        let corners = [
            ("top left", left, top, 1., 1.),
            ("top right", right, top, -1., 1.),
            ("bottom right", right, bottom, -1., -1.),
            ("bottom left", left, bottom, 1., -1.),
        ];
        corners
            .into_iter()
            .zip(surface.corners)
            .filter(|(_, rounded)| *rounded)
            .filter(|((_, x, y, dx, dy), _)| self.square(*x, *y, (*dx, *dy), surface.radius * s))
            .map(|((name, ..), _)| name)
            .collect()
    }

    /// Whether the corner at (`x`, `y`), opening towards `d`, carries the
    /// fill found past the rounding along either edge, while what lies
    /// diagonally outside the corner is a different colour.
    fn square(&self, x: f32, y: f32, (dx, dy): (f32, f32), radius: f32) -> bool {
        let inside = 2.;
        let past = radius + 4.;
        let (cx, cy) = (x + dx * inside - dx.min(0.), y + dy * inside - dy.min(0.));
        let (Some(corner), Some(behind)) = (self.at(cx, cy), self.at(x - dx * 6., y - dy * 6.))
        else {
            return false;
        };
        // Down (or up) the side edge, and along the top (or bottom) edge.
        [self.at(cx, y + dy * past), self.at(x + dx * past, cy)]
            .into_iter()
            .flatten()
            .any(|fill| near(corner, fill) && distinct(fill, behind))
    }
}

/// A fill that differs from what is behind it by more than a faint tint,
/// so a square corner of it would be seen.
fn distinct(a: Rgb, b: Rgb) -> bool {
    a.iter().zip(b).any(|(a, b)| (a - b).abs() > 8)
}

fn near(a: Rgb, b: Rgb) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 3)
}

#[cfg(test)]
mod tests {
    use super::near;

    #[test]
    fn colours_within_three_levels_are_the_same() {
        assert!(near([10, 20, 30], [13, 17, 30]));
        assert!(!near([10, 20, 30], [14, 20, 30]));
    }
}
