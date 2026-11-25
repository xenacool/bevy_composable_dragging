//! Interlocking gears that rotate together when you drag one.
//!
//! Drag the edge of any gear to spin it; connected gears rotate at the correct ratio.
//! Each gear carries a different gradient style, and the rotation interpolation during
//! dragging showcases smooth transform blending.
//!
//! Run with `cargo run --example gears --features shapes-3d`.

use bevy::prelude::*;
use bevy_composable_dragging::ops::vary;
use bevy_composable_dragging::{DragSpace, DraggablePlugin, Param, View, ViewNode};
use bevy_gradmesh::Style;

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Tour, TourPlugin, node, through_camera};

/// How many teeth each gear has.
const TEETH: [usize; 5] = [22, 14, 28, 18, 12];
/// HSL hues for each gear.
const HUES: [f32; 5] = [0.0, 36.0, 140.0, 210.0, 280.0];
/// Tolerance for detecting meshed gears.
const MESH_TOL: f32 = 0.3;

/// Radius of a gear with the given number of teeth.
fn gear_radius(teeth: usize) -> f32 {
    (teeth as f32 * 0.2) / (2.0 * std::f32::consts::PI)
}

/// A single gear's data.
#[derive(Clone, Copy)]
struct Gear {
    /// Position on the ground plane.
    pos: Vec2,
    /// Rotation angle in radians.
    angle: f32,
}

/// The state of all gears.
#[derive(Clone)]
struct Gears {
    gears: [Gear; 5],
}

/// Build the initial state with gears arranged in a chain.
fn build_initial() -> Gears {
    let mut gears = [(); 5].map(|()| Gear {
        pos: Vec2::ZERO,
        angle: 0.0,
    });
    gears[0].pos = Vec2::new(-2.5, 0.0);
    let mut prev = 0;
    for i in 1..5 {
        let prev_r = gear_radius(TEETH[prev]);
        let curr_r = gear_radius(TEETH[i]);
        let dist = prev_r + curr_r;
        let a = if i % 2 == 1 { -0.4_f32 } else { 0.4_f32 };
        gears[i].pos = gears[prev].pos + Vec2::new(a.cos(), a.sin()) * dist;
        prev = i;
    }
    Gears { gears }
}

/// Find which gears are meshed with `id`.
fn meshed_with(gears: &Gears, id: usize) -> Vec<usize> {
    let p = gears.gears[id];
    let p_r = gear_radius(TEETH[id]);
    (0..gears.gears.len())
        .filter(|&cid| {
            if cid == id {
                return false;
            }
            let c = gears.gears[cid];
            let c_r = gear_radius(TEETH[cid]);
            (p.pos - c.pos).length() < p_r + c_r + MESH_TOL
        })
        .collect()
}

/// Propagate rotation delta from `from_id` to all meshed gears.
fn propagate(gears: &Gears, initial: &Gears, from_id: usize) -> Gears {
    let mut ns = gears.clone();
    let delta = ns.gears[from_id].angle - initial.gears[from_id].angle;
    if delta.abs() < f32::EPSILON {
        return ns;
    }

    let mut visited = [false; 5];
    let mut queue: Vec<(usize, f32)> = vec![(from_id, 1.0)];
    visited[from_id] = true;

    while let Some((id, ratio)) = queue.pop() {
        let p_teeth = TEETH[id];
        let neighbors = meshed_with(gears, id);
        for cid in neighbors {
            if visited[cid] {
                continue;
            }
            let child_ratio = -ratio * (p_teeth as f32 / TEETH[cid] as f32);
            ns.gears[cid].angle = initial.gears[cid].angle + delta * child_ratio;
            visited[cid] = true;
            queue.push((cid, child_ratio));
        }
    }
    ns
}

fn view(state: &Gears) -> View<Gears> {
    let mut view = View::new();

    // Ground plane
    let mut ground = ViewNode::cuboid("ground", Vec3::new(14.0, 0.1, 8.0), 0.05)
        .at(Vec3::new(0.0, -0.5, 0.0))
        .with_color(Color::srgb(0.12, 0.12, 0.18));
    ground.casts_shadow = false;
    view.push(ground);

    // Gears
    for id in 0..5 {
        let gear = state.gears[id];
        let initial = state.clone();
        let r = gear_radius(TEETH[id]);
        let hue = HUES[id];

        // Angle param for rotation
        let angle_param = Param::new(
            move |s: &Gears| s.gears[id].angle,
            move |s: &mut Gears, v: f32| s.gears[id].angle = v,
        );

        // Main body (non-draggable center; teeth on the rim drive rotation)
        let body = ViewNode::cylinder(format!("gear-{id}"), r * 0.88, 0.26)
            .at(Vec3::new(gear.pos.x, 0.0, gear.pos.y))
            .with_color(Color::hsl(hue, 0.7, 0.5))
            .with_style(Style::dual_directional_up(
                Color::hsl(hue, 0.8, 0.22),
                Color::hsl(hue, 0.7, 0.55),
            ))
            .with_rotation(Quat::from_rotation_y(gear.angle))
            .pickable(false);
        view.push(body);

        // Teeth around the rim — each tooth is a child of `gear-{id}` and draggable, so its
        // world position orbits as `angle` varies and `vary` rotates the gear smoothly.
        let n_teeth = TEETH[id];
        let body_id = format!("gear-{id}");
        for t in 0..n_teeth {
            let theta = (t as f32 / n_teeth as f32) * std::f32::consts::TAU;
            let start = initial.clone();
            let angle_param = angle_param.clone();
            let mut tooth =
                ViewNode::cuboid(format!("tooth-{id}-{t}"), Vec3::new(0.14, 0.22, 0.09), 0.02)
                    .with_parent(body_id.clone())
                    .at(Vec3::new(
                        theta.cos() * r * 0.94,
                        0.0,
                        theta.sin() * r * 0.94,
                    ))
                    .with_rotation(Quat::from_rotation_y(-theta))
                    .with_color(Color::hsl(hue, 0.75, 0.45))
                    .with_style(Style::dual_directional_up(
                        Color::hsl(hue, 0.85, 0.20),
                        Color::hsl(hue, 0.75, 0.50),
                    ))
                    .draggable(move || {
                        let start = start.clone();
                        vary(start.clone(), [angle_param.clone()])
                            .during(move |current| propagate(current, &start, id))
                    })
                    .in_space(DragSpace::plane(Vec3::ZERO, Dir3::Y));
            tooth.casts_shadow = false;
            view.push(tooth);
        }

        // Hub
        let hub = ViewNode::cylinder(format!("hub-{id}"), r * 0.32, 0.32)
            .with_parent(body_id.clone())
            .at(Vec3::new(0.0, 0.02, 0.0))
            .with_color(Color::hsl(hue, 0.6, 0.3))
            .pickable(false);
        view.push(hub);

        // Index marker on the gear face so rotation is immediately visible
        let mut marker = ViewNode::sphere(format!("marker-{id}"), 0.08)
            .with_parent(body_id)
            .at(Vec3::new(r * 0.6, 0.14, 0.0))
            .with_color(Color::WHITE)
            .pickable(false);
        marker.casts_shadow = false;
        view.push(marker);
    }

    view
}

fn tour() -> Tour {
    let initial = build_initial();
    let center = initial.gears[0].pos;
    let r = gear_radius(TEETH[0]) * 0.94;
    let arc_pt = |angle: f32| {
        let p = center + Vec2::new(angle.cos(), angle.sin()) * r;
        through_camera::<SceneCamera>(move |_| Some(Vec3::new(p.x, 0.0, p.y)))
    };
    Tour::new().wait(0.3).drag(
        node::<Gears, SceneCamera>("tooth-0-0"),
        [arc_pt(1.0), arc_pt(2.0), arc_pt(3.0)],
    )
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    let gears = build_initial();
    app.add_plugins(common::default_plugins("gears"))
        .add_plugins(DraggablePlugin::new(gears, view))
        .add_plugins(TourPlugin::new(tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_gears.gif")
                .with_title("gears")
                .with_description("vary + during + blend")
                .animation(600),
        )
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_perspective_scene(
                &mut commands,
                Vec3::new(0.0, 4.5, 8.0),
                Vec3::new(0.0, 0.0, 0.0),
            );
        });
}

fn main() {
    let mut app = App::new();
    run(&mut app);
    app.run();
}

#[cfg(test)]
mod tests {
    use bevy_composable_dragging::{DragContext, Pointer};

    use super::*;

    #[test]
    fn dragging_tooth_rotates_gear_and_propagates() {
        let start = build_initial();
        let context = DragContext::new(view, "tooth-0-0".into(), start.clone())
            .with_space(DragSpace::plane(Vec3::ZERO, Dir3::Y));
        let angle_param = Param::new(
            |s: &Gears| s.gears[0].angle,
            |s: &mut Gears, v: f32| s.gears[0].angle = v,
        );
        let spec =
            vary(start.clone(), [angle_param]).during(move |current| propagate(current, &start, 0));
        let mut behavior = spec.compile(&context);
        let center = build_initial().gears[0].pos;
        let r = gear_radius(TEETH[0]) * 0.94;
        let target = center + Vec2::new(1.0_f32.cos(), 1.0_f32.sin()) * r;
        let frame = behavior(Pointer::at(Vec3::new(target.x, 0.0, target.y)));
        assert!(
            frame.drop_state.gears[0].angle.abs() > 0.2,
            "gear 0 should rotate, got {}",
            frame.drop_state.gears[0].angle
        );
        assert!(
            frame.drop_state.gears[1].angle.abs() > 0.2,
            "gear 1 should propagate rotation, got {}",
            frame.drop_state.gears[1].angle
        );
    }

    #[test]
    fn mouse_drag_rotates_gears_end_to_end() {
        use bevy_composable_dragging::DragModel;
        use common::mouse::Mouse;
        let mut mouse = Mouse::<Gears, SceneCamera>::new(|app| {
            app.add_plugins(DraggablePlugin::new(build_initial(), view))
                .add_systems(Startup, |mut commands: Commands| {
                    common::spawn_perspective_scene(
                        &mut commands,
                        Vec3::new(0.0, 4.5, 8.0),
                        Vec3::new(0.0, 0.0, 0.0),
                    );
                });
        });
        let from = mouse.scene_position_of("tooth-0-0");
        mouse.move_to(from);
        let hovered = mouse.hovered();
        let center = build_initial().gears[0].pos;
        let r = gear_radius(TEETH[0]) * 0.94;
        let p1 = center + Vec2::new(1.0_f32.cos(), 1.0_f32.sin()) * r;
        let to = mouse.scene_point(Vec3::new(p1.x, 0.0, p1.y));
        mouse.drag(from, &[to]);
        let state = mouse.app.world().resource::<DragModel<Gears>>().state();
        assert!(
            state.gears[0].angle.abs() > 0.2,
            "expected gear 0 to rotate, got {} (hovered: {:?})",
            state.gears[0].angle,
            hovered
        );
    }
}
