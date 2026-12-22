//! Value operators (`along_axis`, `around_axis`, `Snap`), `ops::button`, `ops::react_to`,
//! and `.during()` + `.on_drop_with()`.
//!
//! - **Top slider**: drags via `along_axis`, switching between `Snap::step(0.5)` and smooth
//!   dragging via `ops::react_to` (reading the Snap toggle button or holding Shift).
//! - **Right dial**: drags via `around_axis`, snapping to 30-degree steps when Snap is on.
//! - **Bottom-left puck**: uses `.during()` to show a golden active aura and enlarged preview
//!   while dragged, then `.on_drop_with()` to clear the drag flag on release.
//! - **Bottom buttons**: click `Snap` or `Reset` (`ops::button`) — moving away before releasing
//!   cancels the press.
//!
//! Run with `cargo run --example operators_advanced --features gradmesh`.

use std::f32::consts::FRAC_PI_6;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::prelude::*;
use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};
use bevy_composable_dragging::ops::{Snap, along_axis, around_axis, button, closest_states, react_to};
use bevy_composable_dragging::{DragModel, DragSpace, DraggablePlugin, Presence, View, ViewNode};
use bevy_gradmesh::Style;

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Point, Tour, TourPlugin, node, through_camera};

const LABEL_LAYER: usize = 3;
const SLIDER_HALF: f32 = 2.5;
const SLIDER_Y: f32 = 1.9;
const DIAL_CENTER: Vec2 = Vec2::new(2.7, -0.8);
const DIAL_RADIUS: f32 = 1.25;
const PUCK_SLOTS: [Vec2; 3] = [
    Vec2::new(-3.4, -0.8),
    Vec2::new(-1.8, -0.8),
    Vec2::new(-0.2, -0.8),
];

/// External flag read by `ops::react_to` so toggling Snap (or holding Shift) rebuilds the active
/// drag spec immediately without restarting a drag.
static SNAP_ACTIVE: AtomicBool = AtomicBool::new(true);

#[derive(Clone, PartialEq)]
struct Lab {
    /// Horizontal offset along the `along_axis` rail, clamped to `[-SLIDER_HALF, SLIDER_HALF]`.
    slide: f32,
    /// Angle in radians for the `around_axis` dial.
    angle: f32,
    /// Discrete slot for the `.during()` + `.on_drop_with()` puck.
    slot: usize,
    /// Set to `true` only during an active drag preview by `.during()`.
    previewing: bool,
    /// User-toggled snapping preference (combined with Shift key via `SNAP_ACTIVE`).
    snap_enabled: bool,
}

impl Default for Lab {
    fn default() -> Self {
        Self {
            slide: -1.0,
            angle: 0.0,
            slot: 0,
            previewing: false,
            snap_enabled: true,
        }
    }
}

fn view(lab: &Lab) -> View<Lab> {
    let mut view = View::new().with(
        ViewNode::rectangle("bg", Vec2::new(11.4, 7.2))
            .with_z(-0.3)
            .with_color(Color::srgb(0.11, 0.13, 0.18))
            .pickable(false),
    );

    // --- 1. along_axis + react_to rail ---
    view.push(
        ViewNode::rectangle("rail", Vec2::new(SLIDER_HALF * 2.0 + 0.4, 0.22))
            .at_xy(Vec2::new(0.0, SLIDER_Y))
            .with_z(-0.05)
            .with_color(Color::srgb(0.25, 0.29, 0.38))
            .pickable(false),
    );
    // Snap tick marks every 0.5 world units.
    for i in -5..=5 {
        let x = i as f32 * 0.5;
        view.push(
            ViewNode::rectangle(format!("tick-{i}"), Vec2::new(0.06, 0.46))
                .at_xy(Vec2::new(x, SLIDER_Y))
                .with_z(-0.02)
                .with_color(if lab.snap_enabled {
                    Color::srgb(0.45, 0.72, 0.96)
                } else {
                    Color::srgb(0.28, 0.31, 0.38)
                })
                .pickable(false),
        );
    }
    view.push(
        ViewNode::disc("slider-knob", 0.44)
            .at_xy(Vec2::new(lab.slide, SLIDER_Y))
            .with_z(0.1)
            .with_style(Style::dual_directional_up(
                Color::srgb(0.22, 0.48, 0.9),
                Color::srgb(0.42, 0.85, 0.98),
            ))
            .draggable_in(
                DragSpace::axis(Vec3::new(0.0, SLIDER_Y, 0.0), Dir3::X),
                || {
                    react_to(
                        || SNAP_ACTIVE.load(Ordering::Relaxed),
                        |&snapped| {
                            let snap = if snapped { Snap::step(0.5) } else { Snap::NONE };
                            along_axis(|state: &Lab, delta| Lab {
                                slide: (state.slide + delta).clamp(-SLIDER_HALF, SLIDER_HALF),
                                ..state.clone()
                            })
                            .snap(snap)
                            .into()
                        },
                    )
                },
            ),
    );

    // --- 2. around_axis + react_to rotary dial ---
    view.push(
        ViewNode::ring("dial-ring", DIAL_RADIUS, DIAL_RADIUS - 0.14)
            .at_xy(DIAL_CENTER)
            .with_z(-0.05)
            .with_style(Style::shaded(Color::srgb(0.32, 0.38, 0.5), 0.7))
            .pickable(false),
    );
    let knob_offset = Vec2::new(lab.angle.cos(), lab.angle.sin()) * DIAL_RADIUS;
    view.push(
        ViewNode::disc("dial-knob", 0.36)
            .at_xy(DIAL_CENTER + knob_offset)
            .with_z(0.1)
            .with_style(Style::dual_directional_up(
                Color::srgb(0.18, 0.65, 0.48),
                Color::srgb(0.48, 0.95, 0.68),
            ))
            .draggable_in(
                DragSpace::plane(DIAL_CENTER.extend(0.0), Dir3::Z),
                || {
                    react_to(
                        || SNAP_ACTIVE.load(Ordering::Relaxed),
                        |&snapped| {
                            let snap = if snapped {
                                Snap::step(FRAC_PI_6).within(0.15)
                            } else {
                                Snap::NONE
                            };
                            around_axis(|state: &Lab, delta| Lab {
                                angle: state.angle + delta,
                                ..state.clone()
                            })
                            .snap(snap)
                            .into()
                        },
                    )
                },
            ),
    );

    // --- 3. .during() + .on_drop_with() puck ---
    for (idx, pos) in PUCK_SLOTS.iter().enumerate() {
        view.push(
            ViewNode::ring(format!("slot-{idx}"), 0.46, 0.38)
                .at_xy(*pos)
                .with_z(-0.05)
                .with_style(Style::shaded(Color::srgb(0.38, 0.4, 0.48), 0.7))
                .pickable(false),
        );
    }
    let puck_pos = PUCK_SLOTS[lab.slot];
    if lab.previewing {
        // Preview-only aura injected by `.during()` and cleared by `.on_drop_with()`.
        view.push(
            ViewNode::ring("puck-aura", 0.72, 0.58)
                .at_xy(puck_pos)
                .with_z(0.05)
                .with_style(Style::shaded(Color::srgb(0.98, 0.82, 0.28), 0.8))
                .presence(Presence::Fade)
                .pickable(false),
        );
    }
    let puck_targets: Vec<Lab> = (0..PUCK_SLOTS.len())
        .map(|slot| Lab { slot, ..lab.clone() })
        .collect();
    view.push(
        ViewNode::disc("during-puck", if lab.previewing { 0.46 } else { 0.36 })
            .at_xy(puck_pos)
            .with_z(0.1)
            .with_style(if lab.previewing {
                Style::dual_directional_up(
                    Color::srgb(0.95, 0.52, 0.16),
                    Color::srgb(1.0, 0.88, 0.36),
                )
            } else {
                Style::dual_directional_up(
                    Color::srgb(0.74, 0.3, 0.52),
                    Color::srgb(0.95, 0.52, 0.72),
                )
            })
            .with_overshoot(0.15)
            .draggable(move || {
                closest_states(puck_targets.clone())
                    .with_floating()
                    .during(|s| Lab {
                        previewing: true,
                        ..s.clone()
                    })
                    .on_drop_with(|s| Lab {
                        previewing: false,
                        ..s.clone()
                    })
            }),
    );

    // --- 4. ops::button controls (Snap toggle & Reset) ---
    let toggled = Lab {
        snap_enabled: !lab.snap_enabled,
        ..lab.clone()
    };
    view.push(
        ViewNode::rectangle("btn-snap", Vec2::new(2.4, 0.72))
            .at_xy(Vec2::new(-1.8, -2.55))
            .with_z(0.1)
            .with_color(if lab.snap_enabled {
                Color::srgb(0.24, 0.55, 0.86)
            } else {
                Color::srgb(0.32, 0.35, 0.42)
            })
            .draggable(move || button(toggled.clone(), 0.7)),
    );

    let reset_state = Lab {
        snap_enabled: lab.snap_enabled,
        ..Lab::default()
    };
    view.push(
        ViewNode::rectangle("btn-reset", Vec2::new(1.8, 0.72))
            .at_xy(Vec2::new(0.8, -2.55))
            .with_z(0.1)
            .with_color(Color::srgb(0.62, 0.28, 0.32))
            .draggable(move || button(reset_state.clone(), 0.7)),
    );

    view
}

fn labels(lab: &Lab, _view: &View<Lab>) -> Vec<Label> {
    let deg = lab.angle.to_degrees().round();
    vec![
        Label::new(
            "lbl-rail",
            format!("along_axis ({:.2})", lab.slide),
            "rail",
        )
        .with_offset(Vec2::new(0.0, 56.0))
        .with_font_size(14.0),
        Label::new("lbl-dial", format!("around_axis ({deg:.0} deg)"), "dial-ring")
            .with_offset(Vec2::new(0.0, 128.0))
            .with_font_size(14.0),
        Label::new(
            "lbl-puck",
            if lab.previewing {
                "during() preview!"
            } else {
                "during + on_drop"
            },
            "slot-1",
        )
        .with_offset(Vec2::new(0.0, 72.0))
        .with_font_size(14.0),
        Label::new(
            "lbl-snap",
            if lab.snap_enabled {
                "Snap: ON (button)"
            } else {
                "Snap: OFF (button)"
            },
            "btn-snap",
        )
        .with_font_size(13.0),
        Label::new("lbl-reset", "Reset", "btn-reset").with_font_size(13.0),
    ]
}

fn sync_snap_flag(model: Res<DragModel<Lab>>, keys: Res<ButtonInput<KeyCode>>) {
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    // Holding Shift temporarily inverts the Snap button state live during a drag.
    let active = model.state().snap_enabled ^ shift;
    SNAP_ACTIVE.store(active, Ordering::Relaxed);
}

fn xy(pos: Vec2) -> Point {
    through_camera::<SceneCamera>(move |_| Some(pos.extend(0.0)))
}

/// Interactive tour of all four controls: snapped `along_axis` rail, `around_axis` dial,
/// `.during()` + `.on_drop_with()` puck with golden preview aura, and `ops::button` Snap/Reset.
fn scripted_tour() -> Tour {
    let dial_at = |angle: f32| xy(DIAL_CENTER + Vec2::new(angle.cos(), angle.sin()) * DIAL_RADIUS);
    Tour::new()
        .wait(0.25)
        // 1. Slide top rail knob with Snap ON (steps of 0.5).
        .drag(
            node::<Lab, SceneCamera>("slider-knob"),
            [xy(Vec2::new(1.5, SLIDER_Y))],
        )
        .wait(0.3)
        // 2. Turn rotary dial around its ring (30-degree steps).
        .drag(
            node::<Lab, SceneCamera>("dial-knob"),
            [dial_at(1.05), dial_at(2.1)],
        )
        .wait(0.3)
        // 3. Drag the puck across slots, holding mid-drag so the golden `.during()` aura shows.
        .glide(node::<Lab, SceneCamera>("during-puck"))
        .press()
        .glide(xy(PUCK_SLOTS[2]))
        .wait(0.55)
        .release()
        .wait(0.35)
        // 4. Toggle Snap OFF via `ops::button`, slide rail smoothly via `react_to`, then Reset.
        .click(node::<Lab, SceneCamera>("btn-snap"))
        .wait(0.25)
        .drag(
            node::<Lab, SceneCamera>("slider-knob"),
            [xy(Vec2::new(-0.25, SLIDER_Y))],
        )
        .wait(0.3)
        .click(node::<Lab, SceneCamera>("btn-reset"))
        .wait(0.45)
}

fn setup_app(app: &mut App) {
    app.add_plugins(DraggablePlugin::new(Lab::default(), view))
        .insert_resource(LabelsResource::<Lab>::new(labels, LABEL_LAYER))
        .add_plugins(LabelPlugin::<Lab>::default())
        .add_systems(Update, sync_snap_flag)
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_cameras(&mut commands, 9.0);
            commands.spawn((
                DirectionalLight {
                    illuminance: 10_000.0,
                    ..default()
                },
                Transform::from_xyz(1.5, 3.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
            ));
        });
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("operators_advanced"));
    setup_app(app);
    app.add_plugins(TourPlugin::new(scripted_tour)).add_plugins(
        AutoScreenshotPlugin::new("screenshot_operators_advanced.gif")
            .with_title("operators_advanced")
            .with_description("along_axis, around_axis, react_to, button, during")
            .animation(600),
    );
}

fn main() {
    let mut app = App::new();
    run(&mut app);
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::mouse::Mouse;

    #[test]
    fn tour_exercises_slider_dial_during_puck_snap_toggle_and_reset() {
        let mut mouse = Mouse::<Lab, SceneCamera>::new(setup_app);
        let drag2d = |mouse: &mut Mouse<Lab, SceneCamera>, from: Vec2, to: Vec2| {
            let p0 = mouse.scene_point(from.extend(0.0));
            let p1 = mouse.scene_point(to.extend(0.0));
            mouse.drag(p0, &[p0.lerp(p1, 0.5), p1]);
        };

        // 1. along_axis slider
        drag2d(&mut mouse, Vec2::new(-1.0, SLIDER_Y), Vec2::new(1.5, SLIDER_Y));
        assert!(mouse.state().slide > 1.0, "slide={}", mouse.state().slide);

        // 2. around_axis dial
        let d0 = DIAL_CENTER + Vec2::new(DIAL_RADIUS, 0.0);
        let d1 = DIAL_CENTER + Vec2::new(1.05f32.cos(), 1.05f32.sin()) * DIAL_RADIUS;
        let d2 = DIAL_CENTER + Vec2::new(2.1f32.cos(), 2.1f32.sin()) * DIAL_RADIUS;
        let p0 = mouse.scene_point(d0.extend(0.0));
        let p1 = mouse.scene_point(d1.extend(0.0));
        let p2 = mouse.scene_point(d2.extend(0.0));
        mouse.drag(p0, &[p1, p2]);
        assert!(mouse.state().angle > 1.0, "angle={}", mouse.state().angle);

        // 3. during() + on_drop_with() puck
        drag2d(&mut mouse, PUCK_SLOTS[0], PUCK_SLOTS[2]);
        assert_eq!(mouse.state().slot, 2);
        assert!(!mouse.state().previewing);

        // 4. ops::button Snap toggle & Reset
        let snap_px = mouse.scene_position_of("btn-snap");
        mouse.drag(snap_px, &[]);
        assert!(!mouse.state().snap_enabled);

        let reset_px = mouse.scene_position_of("btn-reset");
        mouse.drag(reset_px, &[]);
        assert!((mouse.state().slide - (-1.0)).abs() < 1e-4);
        assert_eq!(mouse.state().slot, 0);
    }
}
