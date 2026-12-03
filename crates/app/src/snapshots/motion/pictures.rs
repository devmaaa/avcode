//! Pictures of each kind of control at rest, under the pointer and held
//! down, to lay beside the prototype's forced `:hover` and `:active`:
//! `snapshot motion both 1280x860` writes `motion-KIND-STATE-THEME-WxH.png`
//! and, per theme, `motion-bounds-THEME-WxH.txt` with each control's box
//! in points.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use gpui_kit::component::ThemeMode;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::*;

use super::super::prototype::Scene;
use super::super::{Fixture, Result};
use super::{down, move_to};

/// A kind of control, where it is and what the pointer does to it.
struct Kind {
    name: &'static str,
    scene: Scene,
    /// The control's own id, for its bounds and the pointer.
    id: Target,
}

#[derive(Clone, Copy)]
enum Target {
    Named(&'static str),
    Indexed(&'static str, usize),
}

impl Target {
    fn id(self) -> ElementId {
        match self {
            Self::Named(name) => name.into(),
            Self::Indexed(name, index) => (name, index).into(),
        }
    }
}

const KINDS: &[Kind] = &[
    Kind {
        name: "raised",
        scene: Scene::Closed,
        id: Target::Named("new-thread"),
    },
    Kind {
        name: "primary",
        scene: Scene::Closed,
        id: Target::Named("send"),
    },
    Kind {
        name: "ghost",
        scene: Scene::Closed,
        id: Target::Named("add-working-folder"),
    },
    Kind {
        name: "icon",
        scene: Scene::Closed,
        id: Target::Named("title-toggle-sidebar"),
    },
    Kind {
        name: "pill-open",
        scene: Scene::Shelf,
        id: Target::Named("thread-model"),
    },
    Kind {
        name: "row",
        scene: Scene::Closed,
        id: Target::Named("sidebar-wake-receipts"),
    },
    Kind {
        name: "folder",
        scene: Scene::Closed,
        id: Target::Named("folder-/Projects/avcode"),
    },
    Kind {
        name: "navigator",
        scene: Scene::Navigator,
        id: Target::Indexed("dir-entry", 1),
    },
    Kind {
        name: "tab",
        scene: Scene::Shelf,
        id: Target::Named("harness-tab-Pinned"),
    },
    Kind {
        name: "keycap",
        scene: Scene::Deck,
        id: Target::Named("permission-run-once"),
    },
    Kind {
        name: "danger",
        scene: Scene::Deck,
        id: Target::Named("permission-run-deny"),
    },
];

#[derive(Clone, Copy)]
enum Held {
    Rest,
    Hover,
    Pressed,
}

impl Held {
    const ALL: [Self; 3] = [Self::Rest, Self::Hover, Self::Pressed];

    fn name(self) -> &'static str {
        match self {
            Self::Rest => "rest",
            Self::Hover => "hover",
            Self::Pressed => "pressed",
        }
    }
}

/// `snapshot motion THEME WxH`: every kind in every state.
pub(in crate::snapshots) fn captures(
    scene: &str,
    modes: &[(&str, ThemeMode)],
    dimensions: Size<Pixels>,
    output: &Path,
    label: &str,
) -> Result<bool> {
    if scene != "motion" {
        return Ok(false);
    }
    for &(theme, mode) in modes {
        let mut bounds = String::new();
        for kind in KINDS {
            for held in Held::ALL {
                let mut fixture = kind.scene.fixture(dimensions, mode)?;
                kind.scene.play(&mut fixture)?;
                let box_ = hold(&mut fixture, kind.id, held)
                    .map_err(|error| format!("{}: {error}", kind.name))?;
                let file = output.join(format!(
                    "motion-{}-{}-{theme}-{label}.png",
                    kind.name,
                    held.name()
                ));
                fixture.capture(&file)?;
                if matches!(held, Held::Rest) {
                    let _ = writeln!(
                        bounds,
                        "{} {} {} {} {}",
                        kind.name,
                        f32::from(box_.origin.x),
                        f32::from(box_.origin.y),
                        f32::from(box_.size.width),
                        f32::from(box_.size.height),
                    );
                }
            }
        }
        fs::write(
            output.join(format!("motion-bounds-{theme}-{label}.txt")),
            bounds,
        )?;
    }
    Ok(true)
}

/// Put the pointer on `target` as `held` says and draw; return its box.
fn hold(fixture: &mut Fixture, target: Target, held: Held) -> Result<Bounds<Pixels>> {
    let id = target.id();
    let bounds = fixture.window(|window, _| {
        window
            .try_find(id.clone())
            .filter(|found| found.visible())
            .map(|found| found.bounds())
            .ok_or_else(|| format!("{id} is not on screen"))
    })??;
    let at = bounds.center();
    match held {
        Held::Rest => move_to(fixture, point(px(1.), px(1.)))?,
        Held::Hover => move_to(fixture, at)?,
        Held::Pressed => {
            move_to(fixture, at)?;
            fixture.frame()?;
            down(fixture, at)?;
        }
    }
    fixture.frame()?;
    fixture.frame()?;
    fixture.frame()?;
    Ok(bounds)
}
