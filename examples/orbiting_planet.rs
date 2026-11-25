//! A planet that orbits one of three stars; dragging it near another star transitions the orbit.
//!
//! The planet uses `closest` with `vary` branches to pick the nearest star and continuously
//! adjust its angle. Each star gives the planet a different gradient style, so the surface
//! gradient blends as the planet transitions between stars.
//!
//! Run with `cargo run --example orbiting_planet --features shapes-3d`.

use bevy::prelude::*;
use bevy_composable_dragging::ops::{closest, vary};
use bevy_composable_dragging::{DragSpace, DraggablePlugin, Param, View, ViewNode};
use bevy_gradmesh::Style;

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Tour, TourPlugin, node, through_camera};

/// The three stars the planet can orbit (hue, saturation, lightness).
const STARS: [(&str, Vec2, (f32, f32, f32)); 3] = [
    ("A", Vec2::new(-2.0, 1.0), (42.0, 0.8, 0.55)),
    ("B", Vec2::new(2.0, 0.5), (0.0, 0.7, 0.55)),
    ("C", Vec2::new(0.5, -1.5), (212.0, 0.7, 0.55)),
];

/// Radius of the orbit path in world units.
const ORBIT_RADIUS: f32 = 1.2;
/// Radius of each star sphere.
const STAR_RADIUS: f32 = 0.35;
/// Radius of the planet sphere.
const PLANET_RADIUS: f32 = 0.2;

/// Which star the planet orbits and its current angle along the orbit.
#[derive(Clone)]
struct Orbit {
    star: usize,
    angle: f32,
}

/// The planet's position for a given state.
fn planet_position(state: &Orbit) -> Vec2 {
    let star = STARS[state.star].1;
    star + Vec2::new(state.angle.cos(), state.angle.sin()) * ORBIT_RADIUS
}

/// The gradient style of the planet depends on which star it orbits.
fn planet_style(star: usize) -> Style {
    let (hue, sat, _lit) = STARS[star].2;
    Style::dual_directional_up(Color::hsl(hue, sat, 0.22), Color::hsl(hue, sat, 0.55))
}

fn view(state: &Orbit) -> View<Orbit> {
    let mut view = View::new();

    // Ground plane
    let mut ground = ViewNode::cuboid("ground", Vec3::new(10.0, 0.1, 10.0), 0.05)
        .at(Vec3::new(0.0, -0.5, 0.0))
        .with_color(Color::srgb(0.15, 0.15, 0.2))
        .pickable(false);
    ground.casts_shadow = false;
    view.push(ground);

    // Orbit rings (ViewNode::torus already lies in the XZ plane)
    for (idx, (_, pos, _)) in STARS.iter().enumerate() {
        let mut ring = ViewNode::torus(format!("orbit-ring-{idx}"), ORBIT_RADIUS, 0.02)
            .at(Vec3::new(pos.x, 0.0, pos.y))
            .with_color(Color::srgb(0.4, 0.4, 0.45))
            .pickable(false);
        ring.casts_shadow = false;
        view.push(ring);
    }

    // Stars
    for (idx, (_, pos, (hue, sat, lit))) in STARS.iter().enumerate() {
        let mut star = ViewNode::sphere(format!("star-{idx}"), STAR_RADIUS)
            .at(Vec3::new(pos.x, 0.0, pos.y))
            .with_color(Color::hsl(*hue, *sat, *lit))
            .pickable(false);
        star.casts_shadow = false;
        view.push(star);
    }

    // Planet — uses closest with vary branches so the angle continuously adjusts
    let pos = planet_position(state);
    let start = state.clone();
    let planet = ViewNode::sphere("planet", PLANET_RADIUS)
        .at(Vec3::new(pos.x, 0.0, pos.y))
        .with_color(Color::hsl(
            STARS[state.star].2.0,
            STARS[state.star].2.1,
            STARS[state.star].2.2,
        ))
        .with_style(planet_style(state.star))
        .draggable(move || {
            let angle_param = Param::new(
                move |s: &Orbit| s.angle,
                move |s: &mut Orbit, v: f32| s.angle = v,
            );
            let branches = (0..STARS.len()).map(|s| {
                vary(
                    Orbit {
                        star: s,
                        angle: start.angle,
                    },
                    [angle_param.clone()],
                )
            });
            closest(branches)
        })
        .in_space(DragSpace::plane(Vec3::ZERO, Dir3::Y));
    view.push(planet);

    view
}

fn tour() -> Tour {
    let orbit_pt = |star: usize, angle: f32| {
        let p = planet_position(&Orbit { star, angle });
        through_camera::<SceneCamera>(move |_| Some(Vec3::new(p.x, 0.0, p.y)))
    };
    Tour::new().wait(0.3).drag(
        node::<Orbit, SceneCamera>("planet"),
        [
            orbit_pt(0, 1.2),
            orbit_pt(0, 2.4),
            orbit_pt(1, 2.8),
            orbit_pt(1, 0.5),
            orbit_pt(2, -1.0),
        ],
    )
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    let orbit = Orbit {
        star: 0,
        angle: 0.0,
    };
    app.add_plugins(common::default_plugins("orbiting_planet"))
        .add_plugins(DraggablePlugin::new(orbit, view))
        .add_plugins(TourPlugin::new(tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_orbiting_planet.gif")
                .with_title("orbiting_planet")
                .with_description("closest + vary + blend")
                .animation(600),
        )
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_perspective_scene(
                &mut commands,
                Vec3::new(0.0, 4.0, 7.0),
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
    fn dragging_planet_changes_angle_and_switches_star() {
        let start = Orbit {
            star: 0,
            angle: 0.0,
        };
        let context = DragContext::new(view, "planet".into(), start.clone())
            .with_space(DragSpace::plane(Vec3::ZERO, Dir3::Y));
        let angle_param = Param::new(|s: &Orbit| s.angle, |s: &mut Orbit, v: f32| s.angle = v);
        let branches = (0..STARS.len()).map(|s| {
            vary(
                Orbit {
                    star: s,
                    angle: start.angle,
                },
                [angle_param.clone()],
            )
        });
        let mut behavior = closest(branches).compile(&context);
        let p = planet_position(&Orbit {
            star: 0,
            angle: 1.2,
        });
        let frame = behavior(Pointer::at(Vec3::new(p.x, 0.0, p.y)));
        assert!(
            frame.drop_state.angle.abs() > 0.2,
            "planet angle should move from 0, got {}",
            frame.drop_state.angle
        );
    }

    #[test]
    fn mouse_drag_moves_planet_along_orbit() {
        use bevy_composable_dragging::DragModel;
        use common::mouse::Mouse;
        let mut mouse = Mouse::<Orbit, SceneCamera>::new(|app| {
            app.add_plugins(DraggablePlugin::new(
                Orbit {
                    star: 0,
                    angle: 0.0,
                },
                view,
            ))
            .add_systems(Startup, |mut commands: Commands| {
                common::spawn_perspective_scene(
                    &mut commands,
                    Vec3::new(0.0, 4.0, 7.0),
                    Vec3::new(0.0, 0.0, 0.0),
                );
            });
        });
        let from = mouse.scene_position_of("planet");
        mouse.move_to(from);
        let hovered = mouse.hovered();
        let p = planet_position(&Orbit {
            star: 0,
            angle: 1.5,
        });
        let to = mouse.scene_point(Vec3::new(p.x, 0.0, p.y));
        mouse.drag(from, &[to]);
        let state = mouse.app.world().resource::<DragModel<Orbit>>().state();
        assert!(
            state.angle.abs() > 0.2,
            "expected planet angle to move, got {} (hovered: {:?})",
            state.angle,
            hovered
        );
    }
}
