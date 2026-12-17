//! Draggable colored boxes on a ground grid — a native 3D scene.
//!
//! Drag any box to move it on the ground plane. Each box has a different gradient style,
//! and the constraint keeps boxes within the grid bounds. This replaces Dragology's fake
//! 3D SVG projection with real Bevy perspective rendering and screen-space dragging.
//!
//! Run with `cargo run --example scene_3d --features shapes-3d`.

use bevy::prelude::*;
use bevy_composable_dragging::constraint::{and, in_range};
use bevy_composable_dragging::ops::vary_constrained;
use bevy_composable_dragging::{DragSpace, DraggablePlugin, Param, View, ViewNode};
use bevy_gradmesh::Style;

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Tour, TourPlugin, node, through_camera};

/// Half-size of the ground grid in integer cells and world units.
const GRID_HALF_CELLS: i32 = 4;
const GRID_HALF: f32 = GRID_HALF_CELLS as f32;

/// A box on the ground plane.
#[derive(Clone, Copy)]
struct Box3D {
    /// X position on the ground.
    x: f32,
    /// Z position on the ground.
    z: f32,
    /// HSL hue for the box color.
    hue: f32,
    /// Box size (half-extent).
    size: f32,
}

/// The scene state: a set of boxes.
#[derive(Clone)]
struct Scene {
    boxes: [Box3D; 5],
}

/// Build the initial scene with five colored boxes.
fn build_initial() -> Scene {
    Scene {
        boxes: [
            Box3D {
                x: -2.0,
                z: -1.5,
                hue: 350.0,
                size: 0.65,
            },
            Box3D {
                x: 1.5,
                z: -2.0,
                hue: 212.0,
                size: 0.45,
            },
            Box3D {
                x: -1.0,
                z: 2.0,
                hue: 140.0,
                size: 0.75,
            },
            Box3D {
                x: 2.5,
                z: 0.5,
                hue: 48.0,
                size: 0.55,
            },
            Box3D {
                x: 0.2,
                z: 0.5,
                hue: 280.0,
                size: 0.85,
            },
        ],
    }
}

fn view(state: &Scene) -> View<Scene> {
    let mut view = View::new();

    // Ground plane
    let mut ground = ViewNode::cuboid(
        "ground",
        Vec3::new(GRID_HALF * 2.0, 0.1, GRID_HALF * 2.0),
        0.05,
    )
    .at(Vec3::new(0.0, -0.5, 0.0))
    .with_color(Color::srgb(0.10, 0.10, 0.18));
    ground.casts_shadow = false;
    view.push(ground);

    // Grid lines
    for i in -GRID_HALF_CELLS..=GRID_HALF_CELLS {
        let pos = i as f32;
        let mut line_x = ViewNode::cuboid(
            format!("grid-x-{i}"),
            Vec3::new(GRID_HALF * 2.0, 0.02, 0.02),
            0.0,
        )
        .at(Vec3::new(0.0, -0.44, pos))
        .with_color(Color::srgb(0.25, 0.25, 0.35));
        line_x.casts_shadow = false;
        view.push(line_x);

        let mut line_z = ViewNode::cuboid(
            format!("grid-z-{i}"),
            Vec3::new(0.02, 0.02, GRID_HALF * 2.0),
            0.0,
        )
        .at(Vec3::new(pos, -0.44, 0.0))
        .with_color(Color::srgb(0.25, 0.25, 0.35));
        line_z.casts_shadow = false;
        view.push(line_z);
    }

    // Boxes
    for idx in 0..5 {
        let box3d = state.boxes[idx];
        let start = state.clone();
        let s = box3d.size;
        let h = s * 2.0;
        let limit = GRID_HALF - s;
        let hue = box3d.hue;

        // Shadow
        let mut shadow = ViewNode::cuboid(
            format!("shadow-{idx}"),
            Vec3::new(s * 2.0, 0.02, s * 2.0),
            0.0,
        )
        .at(Vec3::new(box3d.x, -0.44, box3d.z))
        .with_color(Color::srgb(0.0, 0.0, 0.0));
        shadow.casts_shadow = false;
        shadow.opacity = 0.3;
        view.push(shadow);

        // Params for X and Z
        let x_param = Param::new(
            move |s: &Scene| s.boxes[idx].x,
            move |s: &mut Scene, v: f32| s.boxes[idx].x = v,
        )
        .with_scale(1.0);
        let z_param = Param::new(
            move |s: &Scene| s.boxes[idx].z,
            move |s: &mut Scene, v: f32| s.boxes[idx].z = v,
        )
        .with_scale(1.0);

        // Box body with gradient style
        let body = ViewNode::cuboid(format!("box-{idx}"), Vec3::new(s * 2.0, h, s * 2.0), 0.06)
            .at(Vec3::new(box3d.x, h / 2.0 - 0.5, box3d.z))
            .with_color(Color::hsl(hue, 0.7, 0.5))
            .with_style(Style::dual_directional_up(
                Color::hsl(hue, 0.8, 0.22),
                Color::hsl(hue, 0.7, 0.6),
            ))
            .draggable(move || {
                let x = x_param.clone();
                let z = z_param.clone();
                vary_constrained(
                    start.clone(),
                    [x.clone(), z.clone()],
                    and([
                        in_range(x.clone(), -limit, limit),
                        in_range(z.clone(), -limit, limit),
                    ]),
                )
            })
            .in_space(DragSpace::plane(Vec3::ZERO, Dir3::Y));

        view.push(body);
    }

    view
}

fn tour() -> Tour {
    Tour::new()
        .wait(0.3)
        .drag(
            node::<Scene, SceneCamera>("box-0"),
            [through_camera::<SceneCamera>(|_| {
                Some(Vec3::new(-2.4, 0.15, 1.8))
            })],
        )
        .wait(0.2)
        .drag(
            node::<Scene, SceneCamera>("box-3"),
            [through_camera::<SceneCamera>(|_| {
                Some(Vec3::new(1.5, 0.05, 2.2))
            })],
        )
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    let scene = build_initial();
    app.add_plugins(common::default_plugins("scene_3d"))
        .add_plugins(DraggablePlugin::new(scene, view))
        .add_plugins(TourPlugin::new(tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_scene_3d.gif")
                .with_title("scene_3d")
                .with_description("vary_constrained in 3D")
                .animation(600),
        )
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_perspective_scene(
                &mut commands,
                Vec3::new(0.0, 5.0, 8.0),
                Vec3::new(0.0, 0.0, 0.0),
            );
        });
}

fn main() {
    let mut app = App::new();
    run(&mut app);
    app.run();
}
