//! Interactive 3D curve editor showcasing every `CurveHandles` tool.
//!
//! Pull the control points of a 3D ribbon swept with `bevy_gradmesh::Shape::sweep_frames`:
//! - **Gold gems** (`move_point`): drag across the ground plane and select a point.
//! - **Cones above points** (`raise_point`): lift or lower a point along Y.
//! - **Small midpoint gems** (`insert_point`): pull a new control point out of a segment.
//! - **Green cube on selected point** (`width`): widen or narrow the ribbon locally.
//! - **Blue ring on selected point** (`roll`): bank/twist the ribbon around its tangent.
//!
//! Run with `cargo run --example curve_handles_demo --features shapes-3d`.

use std::f32::consts::{FRAC_PI_3, FRAC_PI_6};

use bevy::prelude::*;
use bevy_composable_dragging::handles::{CurveHandles, Lateral, Twist};
use bevy_composable_dragging::ops::Snap;
use bevy_composable_dragging::{DragModel, DraggablePlugin, View, ViewNode};
use bevy_gradmesh::{CatmullRomSpline, Shape, ShapeDetail, Style, SweepOptions};

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Point, Tour, TourPlugin, node, through_camera};

const MIN_HALF_WIDTH: f32 = 0.25;
const MAX_HALF_WIDTH: f32 = 1.6;
const MIN_HEIGHT: f32 = 0.1;
const MAX_HEIGHT: f32 = 3.2;
const MAX_POINTS: usize = 10;

/// One control point of the editable 3D ribbon.
#[derive(Clone, Debug, PartialEq)]
struct ControlPoint {
    pos: Vec3,
    half_width: f32,
    roll: f32,
}

#[derive(Clone, Debug, PartialEq)]
struct Ribbon {
    points: Vec<ControlPoint>,
    selected: Option<usize>,
}

impl Ribbon {
    fn initial() -> Self {
        Self {
            points: vec![
                ControlPoint {
                    pos: Vec3::new(-3.6, 0.35, 1.4),
                    half_width: 0.65,
                    roll: 0.0,
                },
                ControlPoint {
                    pos: Vec3::new(-1.2, 1.0, -1.2),
                    half_width: 0.85,
                    roll: -0.25,
                },
                ControlPoint {
                    pos: Vec3::new(1.3, 0.9, 1.3),
                    half_width: 0.85,
                    roll: 0.25,
                },
                ControlPoint {
                    pos: Vec3::new(3.6, 0.45, -1.1),
                    half_width: 0.65,
                    roll: 0.0,
                },
            ],
            selected: Some(1),
        }
    }

    fn positions(&self) -> Vec<Vec3> {
        self.points.iter().map(|p| p.pos).collect()
    }

    /// Tangent, right, and up frame at each control point using finite differences.
    fn point_axes(&self) -> Vec<(Vec3, Vec3)> {
        let n = self.points.len();
        (0..n)
            .map(|i| {
                let prev = self.points[i.saturating_sub(1)].pos;
                let next = self.points[(i + 1).min(n - 1)].pos;
                let forward = (next - prev).normalize_or(Vec3::X);
                let right = forward.cross(Vec3::Y).normalize_or(Vec3::Z);
                (forward, right)
            })
            .collect()
    }

    fn ribbon_shape(&self) -> Shape {
        let positions = self.positions();
        let widths: Vec<f32> = self.points.iter().map(|p| p.half_width).collect();
        let rolls: Vec<f32> = self.points.iter().map(|p| p.roll).collect();

        let baked = CatmullRomSpline::open(positions)
            .expect("at least two control points")
            .with_channel(&widths)
            .with_channel(&rolls)
            .bake(0.15);

        let frames = baked.sweep_frames(Some(0), Some(1));

        let profile = vec![
            Vec2::new(-1.0, -0.06),
            Vec2::new(1.0, -0.06),
            Vec2::new(1.0, 0.08),
            Vec2::new(0.84, 0.08),
            Vec2::new(0.84, 0.02),
            Vec2::new(-0.84, 0.02),
            Vec2::new(-0.84, 0.08),
            Vec2::new(-1.0, 0.08),
        ];

        Shape::sweep_frames(
            profile,
            &frames,
            SweepOptions::default()
                .with_caps(true)
                .with_tint_by_length(vec![
                    (0.0, Color::srgb(0.24, 0.54, 0.96)),
                    (0.5, Color::srgb(0.42, 0.88, 0.72)),
                    (1.0, Color::srgb(0.98, 0.56, 0.28)),
                ])
                .with_detail(ShapeDetail::Medium),
        )
    }

    fn middles(&self) -> Vec<Vec3> {
        let baked = CatmullRomSpline::open(self.positions())
            .expect("at least two control points")
            .bake(0.2);
        let segs = self.points.len().saturating_sub(1);
        (0..segs)
            .map(|seg| {
                let d = (seg as f32 + 0.5) / segs.max(1) as f32 * baked.length();
                baked.sample_at_distance(d).position + Vec3::Y * 0.14
            })
            .collect()
    }
}

fn view(ribbon: &Ribbon) -> View<Ribbon> {
    let mut view = View::new();

    // Subtle ground slab for depth reference.
    view.push(
        ViewNode::cuboid("ground", Vec3::new(11.0, 0.1, 7.5), 0.05)
            .at(Vec3::new(0.0, -0.1, 0.0))
            .with_style(Style::shaded(Color::srgb(0.14, 0.17, 0.23), 0.6))
            .pickable(false),
    );

    // Swept ribbon mesh.
    view.push(
        ViewNode::grad("ribbon", ribbon.ribbon_shape())
            .with_style(Style::dual_directional_up(
                Color::srgb(0.2, 0.45, 0.85),
                Color::srgb(0.95, 0.55, 0.28),
            ))
            .pickable(false),
    );

    let handle_points: Vec<Vec3> = ribbon
        .points
        .iter()
        .map(|p| p.pos + Vec3::Y * 0.14)
        .collect();
    let axes = ribbon.point_axes();
    let lateral: Vec<Lateral> = ribbon
        .points
        .iter()
        .zip(&axes)
        .map(|(p, (_fwd, right))| Lateral {
            right: *right,
            half_width: p.half_width,
        })
        .collect();
    let twist: Vec<Twist> = ribbon
        .points
        .iter()
        .zip(&axes)
        .map(|(p, (fwd, _right))| Twist {
            axis: *fwd,
            angle: p.roll,
        })
        .collect();

    let mut handles = CurveHandles::new("ribbon", Transform::IDENTITY, &handle_points)
        .selected(ribbon.selected)
        .with_radius(0.16)
        .with_middles(&ribbon.middles())
        .move_point(Snap::step(0.25), |r: &Ribbon, idx, offset| {
            let mut next = r.clone();
            next.points[idx].pos.x = (next.points[idx].pos.x + offset.x).clamp(-4.8, 4.8);
            next.points[idx].pos.z = (next.points[idx].pos.z + offset.z).clamp(-3.2, 3.2);
            next.selected = Some(idx);
            next
        })
        .raise_point(Snap::step(0.2), |r: &Ribbon, idx, dy| {
            let mut next = r.clone();
            next.points[idx].pos.y = (next.points[idx].pos.y + dy).clamp(MIN_HEIGHT, MAX_HEIGHT);
            next.selected = Some(idx);
            next
        })
        .width(&lateral, Snap::step(0.1), |r: &Ribbon, idx, delta| {
            let mut next = r.clone();
            next.points[idx].half_width =
                (next.points[idx].half_width + delta).clamp(MIN_HALF_WIDTH, MAX_HALF_WIDTH);
            next
        })
        .roll(&twist, Snap::step(FRAC_PI_6 * 0.5), |r: &Ribbon, idx, delta| {
            let mut next = r.clone();
            next.points[idx].roll = (next.points[idx].roll + delta).clamp(-FRAC_PI_3, FRAC_PI_3);
            next
        });

    if ribbon.points.len() < MAX_POINTS {
        handles = handles.insert_point(Snap::step(0.25), |r: &Ribbon, seg, offset| {
            let mut next = r.clone();
            let a = &r.points[seg];
            let b = &r.points[(seg + 1).min(r.points.len() - 1)];
            let mid = a.pos.lerp(b.pos, 0.5) + Vec3::new(offset.x, 0.0, offset.z);
            let inserted = ControlPoint {
                pos: Vec3::new(
                    mid.x.clamp(-4.8, 4.8),
                    mid.y.clamp(MIN_HEIGHT, MAX_HEIGHT),
                    mid.z.clamp(-3.2, 3.2),
                ),
                half_width: f32::midpoint(a.half_width, b.half_width),
                roll: f32::midpoint(a.roll, b.roll),
            };
            next.points.insert(seg + 1, inserted);
            next.selected = Some(seg + 1);
            next
        });
    }

    handles.add_to(&mut view);
    view
}

fn node_offset(id: &'static str, offset: Vec3) -> Point {
    through_camera::<SceneCamera>(move |world| {
        let pos = world
            .resource::<DragModel<Ribbon>>()
            .view()
            .world_position(id)?;
        Some(pos + offset)
    })
}

fn width_outward(index: usize, amount: f32) -> Point {
    through_camera::<SceneCamera>(move |world| {
        let model = world.resource::<DragModel<Ribbon>>();
        let point_pos = model.view().world_position(&format!("ribbon/point-{index}"))?;
        let width_pos = model.view().world_position(&format!("ribbon/width-{index}"))?;
        let dir = (width_pos - point_pos).normalize_or(Vec3::Z);
        Some(width_pos + dir * amount)
    })
}

fn roll_target(index: usize, angle: f32) -> Point {
    through_camera::<SceneCamera>(move |world| {
        let model = world.resource::<DragModel<Ribbon>>();
        let ribbon = model.state();
        let (fwd, _) = ribbon.point_axes()[index];
        let center = model.view().world_position(&format!("ribbon/roll-{index}"))?;
        let mark = model.view().world_position(&format!("ribbon/roll-{index}/mark"))?;
        let offset = mark - center;
        Some(center + Quat::from_axis_angle(fwd, angle) * offset)
    })
}

/// Interactive tour demonstrating all five `CurveHandles` tools: move, raise, width, roll, insert.
fn scripted_tour() -> Tour {
    Tour::new()
        .wait(0.35)
        // 1. Move control point 1 across the ground plane.
        .drag(
            node::<Ribbon, SceneCamera>("ribbon/point-1"),
            [node_offset("ribbon/point-1", Vec3::new(0.5, 0.0, 0.9))],
        )
        .wait(0.35)
        // 2. Raise control point 1 along Y using the lift cone.
        .drag(
            node::<Ribbon, SceneCamera>("ribbon/lift-1"),
            [node_offset("ribbon/lift-1", Vec3::new(0.0, 1.0, 0.0))],
        )
        .wait(0.35)
        // 3. Widen the ribbon at point 1 using the green width cube.
        .drag(
            node::<Ribbon, SceneCamera>("ribbon/width-1"),
            [width_outward(1, 0.55)],
        )
        .wait(0.35)
        // 4. Bank/twist the ribbon at point 1 using the blue roll ring mark.
        .drag(
            node::<Ribbon, SceneCamera>("ribbon/roll-1/mark"),
            [roll_target(1, 0.85)],
        )
        .wait(0.35)
        // 5. Pull midpoint gem 2 out to insert a new control point.
        .drag(
            node::<Ribbon, SceneCamera>("ribbon/mid-2"),
            [node_offset("ribbon/mid-2", Vec3::new(0.0, 0.0, 1.15))],
        )
        .wait(0.5)
}

fn setup_app(app: &mut App) {
    app.insert_resource(ClearColor(Color::srgb(0.08, 0.1, 0.15)))
        .add_plugins(DraggablePlugin::new(Ribbon::initial(), view))
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_perspective_scene(
                &mut commands,
                Vec3::new(0.0, 5.8, 7.6),
                Vec3::new(0.0, 0.6, 0.0),
            );
        });
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("curve_handles_demo"));
    setup_app(app);
    app.add_plugins(TourPlugin::new(scripted_tour)).add_plugins(
        AutoScreenshotPlugin::new("screenshot_curve_handles_demo.gif")
            .with_title("curve_handles_demo")
            .with_description("CurveHandles: move, raise, width, roll, insert")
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

    fn drag_handle(mouse: &mut Mouse<Ribbon, SceneCamera>, id: &str, target_world: Vec3) {
        let from = mouse.scene_position_of(id);
        let to = mouse.scene_point(target_world);
        mouse.drag(from, &[from.lerp(to, 0.5), to]);
    }

    #[test]
    fn tour_handles_hit_and_edit_all_five_curve_tools() {
        let mut mouse = Mouse::<Ribbon, SceneCamera>::new(setup_app);
        let start = mouse.state().clone();

        // 1. move_point
        let p1 = mouse
            .app
            .world()
            .resource::<DragModel<Ribbon>>()
            .view()
            .world_position("ribbon/point-1")
            .unwrap();
        drag_handle(&mut mouse, "ribbon/point-1", p1 + Vec3::new(0.5, 0.0, 0.9));
        assert!(
            mouse.state().points[1].pos.z > start.points[1].pos.z + 0.4,
            "move_point should move point 1 in +Z: {:?}",
            mouse.state().points[1].pos
        );

        // 2. raise_point
        let y_before = mouse.state().points[1].pos.y;
        let lift = mouse
            .app
            .world()
            .resource::<DragModel<Ribbon>>()
            .view()
            .world_position("ribbon/lift-1")
            .unwrap();
        drag_handle(&mut mouse, "ribbon/lift-1", lift + Vec3::new(0.0, 1.0, 0.0));
        assert!(
            mouse.state().points[1].pos.y > y_before + 0.4,
            "raise_point should lift point 1: {} -> {}",
            y_before,
            mouse.state().points[1].pos.y
        );

        // 3. width
        let w_before = mouse.state().points[1].half_width;
        let (pt, wd) = {
            let v = mouse.app.world().resource::<DragModel<Ribbon>>().view();
            (
                v.world_position("ribbon/point-1").unwrap(),
                v.world_position("ribbon/width-1").unwrap(),
            )
        };
        let dir = (wd - pt).normalize_or(Vec3::Z);
        drag_handle(&mut mouse, "ribbon/width-1", wd + dir * 0.55);
        assert!(
            mouse.state().points[1].half_width > w_before + 0.15,
            "width should widen point 1: {} -> {}",
            w_before,
            mouse.state().points[1].half_width
        );

        // 4. roll
        let roll_before = mouse.state().points[1].roll;
        let roll_to = {
            let model = mouse.app.world().resource::<DragModel<Ribbon>>();
            let (fwd, _) = model.state().point_axes()[1];
            let c = model.view().world_position("ribbon/roll-1").unwrap();
            let m = model.view().world_position("ribbon/roll-1/mark").unwrap();
            c + Quat::from_axis_angle(fwd, 0.85) * (m - c)
        };
        drag_handle(&mut mouse, "ribbon/roll-1/mark", roll_to);
        assert!(
            (mouse.state().points[1].roll - roll_before).abs() > 0.2,
            "roll should bank point 1: {} -> {}",
            roll_before,
            mouse.state().points[1].roll
        );

        // 5. insert_point
        let count_before = mouse.state().points.len();
        let mid = mouse
            .app
            .world()
            .resource::<DragModel<Ribbon>>()
            .view()
            .world_position("ribbon/mid-2")
            .unwrap();
        drag_handle(&mut mouse, "ribbon/mid-2", mid + Vec3::new(0.0, 0.0, 1.15));
        assert_eq!(
            mouse.state().points.len(),
            count_before + 1,
            "insert_point should add a 5th control point"
        );
    }
}
