//! Draggable pins gliding across a 3D sphere using `DragSpace::surface_space` +
//! `SurfaceSpace::normal_at`, with mid-drag `DragModel::set_active_space` (hold `Shift` while
//! dragging to lift a pin radially off the globe along its outward normal) and a HUD click-lock
//! toggle pill (`DraggablePlugin::with_click_lock` / `DragModel::set_click_lock`).
//!
//! Run with `cargo run --example surface_globe --features shapes-3d`.

use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;
use bevy_composable_dragging::hud::{
    DEFAULT_LAYER as HUD_LAYER, HudHost, HudPlugin, Screen,
};
use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};
use bevy_composable_dragging::widgets::{WidgetStyle, pill_button};
use bevy_composable_dragging::{
    DragContext, DragModel, DragSpace, DragSpec, DraggablePlugin, Frame, SurfaceSpace, View,
    ViewNode,
};
use bevy_gradmesh::{Shape, ShapeDetail, Style};

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Tour, TourPlugin, node, through_camera};

const GLOBE_RADIUS: f32 = 2.0;
const MAX_ALTITUDE: f32 = 1.35;
const HUD_HEIGHT: f32 = 720.0;
const LABEL_LAYER: usize = 3;

#[derive(Clone, Debug, PartialEq)]
struct GlobePin {
    name: &'static str,
    /// Unit outward direction on the globe.
    dir: Vec3,
    /// Radial height above `GLOBE_RADIUS` (`0.0..=MAX_ALTITUDE`).
    altitude: f32,
    color: Color,
}

impl GlobePin {
    fn world_pos(&self) -> Vec3 {
        self.dir.normalize_or(Vec3::Y) * (GLOBE_RADIUS + self.altitude)
    }

    fn orientation(&self) -> Quat {
        Quat::from_rotation_arc(Vec3::Y, self.dir.normalize_or(Vec3::Y))
    }
}

#[derive(Clone, Debug, PartialEq)]
struct GlobeState {
    screen: Screen,
    pins: Vec<GlobePin>,
    click_lock: bool,
}

impl GlobeState {
    fn initial() -> Self {
        let pin = |name, lat_deg: f32, lon_deg: f32, altitude, color| {
            let (lat, lon) = (lat_deg.to_radians(), lon_deg.to_radians());
            let dir = Vec3::new(
                lat.cos() * lon.sin(),
                lat.sin(),
                lat.cos() * lon.cos(),
            )
            .normalize();
            GlobePin {
                name,
                dir,
                altitude,
                color,
            }
        };
        Self {
            screen: Screen::default(),
            pins: vec![
                pin("Alpha", 32.0, -28.0, 0.0, Color::srgb(0.98, 0.42, 0.34)),
                pin("Beta", -14.0, 24.0, 0.0, Color::srgb(0.30, 0.86, 0.62)),
                pin("Gamma", 18.0, 42.0, 0.42, Color::srgb(0.98, 0.82, 0.28)),
                pin("Delta", -34.0, -22.0, 0.0, Color::srgb(0.42, 0.72, 0.98)),
            ],
            click_lock: false,
        }
    }
}

impl HudHost for GlobeState {
    fn screen(&self) -> &Screen {
        &self.screen
    }

    fn with_screen(&self, screen: Screen) -> Self {
        Self {
            screen,
            ..self.clone()
        }
    }
}

/// Closest forward ray-sphere intersection on a sphere of radius `radius` centered at the origin.
/// Rejects rays that miss or only intersect behind the ray origin (`t < 0`).
fn ray_sphere_hit(ray: Ray3d, radius: f32) -> Option<Vec3> {
    let origin = ray.origin;
    let dir = *ray.direction;
    let b = origin.dot(dir);
    let c = origin.length_squared() - radius * radius;
    let disc = b * b - c;
    if disc < 0.0 || !disc.is_finite() {
        return None;
    }
    let root = disc.sqrt();
    let t_near = -b - root;
    let t_far = -b + root;
    let t = if t_near >= 0.0 {
        t_near
    } else if t_far >= 0.0 {
        t_far
    } else {
        return None;
    };
    Some(ray.get_point(t))
}

/// Builds a spherical [`DragSpace`] of radius `radius` centered at the origin with outward
/// radial projection and per-point unit surface normals.
fn sphere_surface_space(radius: f32) -> DragSpace {
    let surface = SurfaceSpace::new(move |ray| ray_sphere_hit(ray, radius))
        .with_project(move |p| p.normalize_or(Vec3::Y) * radius)
        .with_normal_fn(|p| Dir3::new(p).unwrap_or(Dir3::Y));
    DragSpace::surface_space(surface)
}

fn pin_node_id(idx: usize) -> String {
    format!("pin-{idx}")
}

#[derive(Clone, Copy)]
enum PinDragMode {
    Surface {
        origin_p: Vec3,
        origin_dir: Vec3,
        altitude: f32,
    },
    Axis {
        origin_p: Vec3,
        dir: Vec3,
        origin_alt: f32,
    },
}

fn view(globe: &GlobeState) -> View<GlobeState> {
    let mut view = View::new();

    // Central procedural gradient globe.
    let globe_style = Style::dual_directional_up(
        Color::srgb(0.08, 0.22, 0.44),
        Color::srgb(0.22, 0.56, 0.72),
    )
    .with_rim(Color::srgb(0.42, 0.84, 1.0), 1.4);
    view.push(
        ViewNode::grad("globe", Shape::sphere(GLOBE_RADIUS, ShapeDetail::High))
            .with_style(globe_style)
            .pickable(false),
    );

    // Subtle equator and prime meridian rings for spatial readability.
    let ring_style = Style::opaque(Color::srgba(0.55, 0.78, 0.96, 0.45)).with_unlit(true);
    let ring_shape = Shape::torus(GLOBE_RADIUS + 0.04, 0.016, 0.0, std::f32::consts::TAU, ShapeDetail::Medium);
    view.push(
        ViewNode::grad("ring-equator", ring_shape.clone())
            .with_style(ring_style.clone())
            .pickable(false)
            .casts_shadow(false),
    );
    view.push(
        ViewNode::grad("ring-meridian", ring_shape)
            .with_rotation(Quat::from_rotation_x(FRAC_PI_2))
            .with_style(ring_style)
            .pickable(false)
            .casts_shadow(false),
    );

    // Draggable normal-aligned pins on the globe surface (or hovering at `altitude`).
    for (idx, pin) in globe.pins.iter().enumerate() {
        let id = pin_node_id(idx);
        let shell_radius = GLOBE_RADIUS + pin.altitude;
        let anchor = pin.world_pos();
        let space = sphere_surface_space(shell_radius);
        let rot = pin.orientation();

        // Invisible draggable group positioned on the shell; pickable stem/head children inherit
        // this drag behavior via `draggable_ancestor` while keeping full opacity.
        view.push(
            ViewNode::group(id.clone())
                .at(anchor)
                .with_rotation(rot)
                .draggable_in(space, move || {
                    DragSpec::new(move |ctx: &DragContext<GlobeState>| {
                        let start = ctx.start_state().clone();
                        let ctx = ctx.clone();
                        let start_pin = &start.pins[idx];
                        let mut cur_dir = start_pin.dir.normalize_or(Vec3::Y);
                        let mut cur_alt = start_pin.altitude;
                        let mut prev_p = start_pin.world_pos();
                        let mut mode = PinDragMode::Surface {
                            origin_p: prev_p,
                            origin_dir: cur_dir,
                            altitude: cur_alt,
                        };
                        Box::new(move |pointer| {
                            let p = pointer.point;
                            let dp = p - prev_p;
                            let dp_len = dp.length();
                            if dp_len > 1e-6 {
                                let is_radial = (dp.dot(cur_dir) / dp_len).abs() >= 0.999;
                                if is_radial {
                                    if !matches!(mode, PinDragMode::Axis { .. }) {
                                        mode = PinDragMode::Axis {
                                            origin_p: prev_p,
                                            dir: cur_dir,
                                            origin_alt: cur_alt,
                                        };
                                    }
                                    if let PinDragMode::Axis {
                                        origin_p,
                                        dir,
                                        origin_alt,
                                    } = mode
                                    {
                                        let delta_s = (p - origin_p).dot(dir);
                                        cur_alt = (origin_alt + delta_s).clamp(0.0, MAX_ALTITUDE);
                                        cur_dir = dir;
                                    }
                                } else {
                                    if !matches!(mode, PinDragMode::Surface { .. }) {
                                        mode = PinDragMode::Surface {
                                            origin_p: prev_p,
                                            origin_dir: cur_dir,
                                            altitude: cur_alt,
                                        };
                                    }
                                    if let PinDragMode::Surface {
                                        origin_p,
                                        origin_dir,
                                        altitude,
                                    } = mode
                                    {
                                        let r = GLOBE_RADIUS + altitude;
                                        cur_dir = (origin_dir * r + (p - origin_p))
                                            .normalize_or(origin_dir);
                                        cur_alt = altitude;
                                    }
                                }
                                prev_p = p;
                            }
                            let mut next = start.clone();
                            if let Some(pin) = next.pins.get_mut(idx) {
                                pin.dir = cur_dir;
                                pin.altitude = cur_alt;
                            }
                            let view = ctx.render(&next);
                            let gap = ctx.gap_in(&view, &pointer);
                            Frame::new(view, next, gap)
                        })
                    })
                }),
        );

        // Pin stem cone standing along +Y in pin-local space (= outward surface normal).
        view.push(
            ViewNode::grad(
                format!("{id}-stem"),
                Shape::cone(0.11, 0.38, ShapeDetail::Low),
            )
            .with_parent(id.clone())
            .at(Vec3::new(0.0, 0.19, 0.0))
            .with_style(Style::shaded(Color::srgb(0.88, 0.92, 0.96), 0.75)),
        );

        // Colored beacon sphere atop the stem.
        view.push(
            ViewNode::grad(format!("{id}-head"), Shape::sphere(0.19, ShapeDetail::Medium))
                .with_parent(id.clone())
                .at(Vec3::new(0.0, 0.42, 0.0))
                .with_style(Style::shaded(pin.color, 0.8).with_rim(pin.color, 1.4)),
        );

        // Radial tether dropping down to the globe surface whenever the pin is lifted off-surface.
        if pin.altitude > 0.02 {
            view.push(
                ViewNode::grad(
                    format!("{id}-tether"),
                    Shape::cylinder(0.022, pin.altitude, ShapeDetail::Low),
                )
                .with_parent(id.clone())
                .at(Vec3::new(0.0, -pin.altitude * 0.5, 0.0))
                .with_style(Style::opaque(pin.color).with_unlit(true))
                .pickable(false)
                .casts_shadow(false),
            );
        }
    }

    // Bottom-right HUD pill toggling click-lock mode (leaves top banner area completely clear).
    let hud_style = WidgetStyle::default()
        .on_layer(HUD_LAYER)
        .with_overshoot(0.06)
        .with_accent(Color::srgb(0.26, 0.68, 0.92));
    pill_button(
        "btn-click-lock",
        Vec2::new(505.0, -310.0),
        Vec2::new(190.0, 38.0),
        globe.click_lock,
        GlobeState {
            click_lock: !globe.click_lock,
            ..globe.clone()
        },
    )
    .with_style(hud_style)
    .push_into(&mut view);

    view
}

fn labels(globe: &GlobeState, _view: &View<GlobeState>) -> Vec<Label> {
    let mut out: Vec<Label> = globe
        .pins
        .iter()
        .enumerate()
        .map(|(idx, pin)| {
            let text = if pin.altitude > 0.02 {
                format!("{} (+{:.1})", pin.name, pin.altitude)
            } else {
                pin.name.to_owned()
            };
            let y_offset = if pin.dir.y < -0.45 { -50.0 } else { 50.0 };
            Label::new(format!("lbl-pin-{idx}"), text, format!("pin-{idx}-head"))
                .with_offset(Vec2::new(0.0, y_offset))
                .with_font_size(12.5)
        })
        .collect();
    out.push(
        Label::new(
            "lbl-click-lock",
            if globe.click_lock {
                "Click-Lock: ON"
            } else {
                "Click-Lock: OFF"
            },
            "btn-click-lock",
        )
        .in_hud_layer(HUD_LAYER)
        .with_font_size(12.5),
    );
    out
}

/// Syncs `DragModel::set_click_lock` from state and switches active drag space mid-drag when
/// `Shift` is held (`SurfaceSpace` <-> radial `DragSpace::axis` along the pin's outward normal).
fn sync_mode_and_space(
    keys: Res<ButtonInput<KeyCode>>,
    mut model: ResMut<DragModel<GlobeState>>,
    mut was_shift: Local<bool>,
) {
    let want_click_lock = model.state().click_lock;
    if model.click_lock() != want_click_lock {
        model.set_click_lock(want_click_lock);
    }

    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    if shift == *was_shift {
        return;
    }
    *was_shift = shift;

    let Some(dragged_id) = model.dragged_node().map(ToOwned::to_owned) else {
        return;
    };
    let Some(idx) = dragged_id
        .strip_prefix("pin-")
        .and_then(|s| s.parse::<usize>().ok())
    else {
        return;
    };
    let preview = model
        .preview_drop_state()
        .unwrap_or_else(|| model.state())
        .clone();
    let Some(pin) = preview.pins.get(idx) else {
        return;
    };
    let next_space = if shift {
        let normal = Dir3::new(pin.dir).unwrap_or(Dir3::Y);
        DragSpace::axis(pin.world_pos(), normal)
    } else {
        sphere_surface_space(GLOBE_RADIUS + pin.altitude)
    };
    model.set_active_space(next_space);
}

fn globe_point(lat_deg: f32, lon_deg: f32) -> common::tour::Point {
    let (lat, lon) = (lat_deg.to_radians(), lon_deg.to_radians());
    let pt = Vec3::new(
        lat.cos() * lon.sin(),
        lat.sin(),
        lat.cos() * lon.cos(),
    )
    .normalize()
        * GLOBE_RADIUS;
    through_camera::<SceneCamera>(move |_| Some(pt))
}

fn scripted_tour() -> Tour {
    Tour::new()
        .wait(0.25)
        // Glide Alpha across the upper hemisphere — its stem/head stay normal-aligned.
        .drag(
            node::<GlobeState, SceneCamera>("pin-0-head"),
            [globe_point(44.0, 2.0), globe_point(20.0, 22.0)],
        )
        .wait(0.2)
        // Glide Beta across the lower front face.
        .drag(
            node::<GlobeState, SceneCamera>("pin-1-head"),
            [globe_point(-22.0, -4.0), globe_point(-4.0, -34.0)],
        )
        .wait(0.35)
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("surface_globe"))
        .insert_resource(ClearColor(Color::srgb(0.04, 0.06, 0.11)))
        .add_plugins(DraggablePlugin::new(GlobeState::initial(), view))
        .add_plugins(
            HudPlugin::<GlobeState>::new(HUD_HEIGHT)
                .with_overlay_camera(HUD_LAYER, 1)
                .camera::<SceneCamera>(),
        )
        .insert_resource(LabelsResource::<GlobeState>::new(labels, LABEL_LAYER))
        .add_plugins(LabelPlugin::<GlobeState>::default())
        .add_plugins(TourPlugin::new(scripted_tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_surface_globe.gif")
                .with_title("surface_globe")
                .with_description("DragSpace::surface + normal_at + mid-drag space switch (Shift)")
                .animation(600),
        )
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_perspective_scene(
                &mut commands,
                Vec3::new(0.0, 1.5, 6.8),
                Vec3::ZERO,
            );
        })
        .add_systems(Update, sync_mode_and_space);
}

fn main() {
    let mut app = App::new();
    run(&mut app);
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sphere_surface_rejects_misses_and_behind_rays_and_returns_unit_outward_normals() {
        let space = sphere_surface_space(GLOBE_RADIUS);

        // Forward ray hitting the front hemisphere.
        let hit_ray = Ray3d::new(Vec3::new(0.0, 0.0, 6.0), Dir3::NEG_Z);
        let hit = space.resolve(hit_ray).expect("front hit");
        assert!((hit.length() - GLOBE_RADIUS).abs() < 1e-4);
        assert!((hit.z - GLOBE_RADIUS).abs() < 1e-4);
        let normal = space.normal_at(hit);
        assert!((normal.as_vec3() - Vec3::Z).length() < 1e-5);

        // Ray pointing away from the sphere (sphere lies behind origin).
        let behind = Ray3d::new(Vec3::new(0.0, 0.0, 6.0), Dir3::Z);
        assert_eq!(space.resolve(behind), None);

        // Tangent miss ray.
        let miss = Ray3d::new(Vec3::new(GLOBE_RADIUS + 0.5, 0.0, 6.0), Dir3::NEG_Z);
        assert_eq!(space.resolve(miss), None);
    }

    #[test]
    fn surface_drag_preserves_radius_and_mid_drag_axis_switch_lifts_along_normal() {
        let mut model = DragModel::new(GlobeState::initial(), view);
        model.set_transition_duration(0.0);

        let start = model.state().pins[0].world_pos();
        assert!(model.begin_drag("pin-0", start));

        // 1. Glide along the sphere surface to an arbitrary point on radius GLOBE_RADIUS.
        let surface_target = Vec3::new(0.6, 1.1, 1.55).normalize() * GLOBE_RADIUS;
        assert!(model.update_drag(surface_target));
        let mid = model.preview_drop_state().expect("active drag preview").pins[0].clone();
        assert!((mid.world_pos().length() - GLOBE_RADIUS).abs() < 1e-4);
        assert!((mid.altitude).abs() < 1e-4);

        // 2. Mid-drag switch to radial axis space lifts altitude while preserving direction.
        let dir_before_lift = mid.dir;
        let radial_axis = DragSpace::axis(mid.world_pos(), Dir3::new(dir_before_lift).unwrap());
        assert!(model.set_active_space(radial_axis));
        let lifted_target = dir_before_lift * (GLOBE_RADIUS + 0.75);
        assert!(model.update_drag(lifted_target));
        assert!(model.commit_drag().is_some());

        let after = model.state().pins[0].clone();
        assert!(after.dir.distance(dir_before_lift) < 1e-4);
        assert!((after.altitude - 0.75).abs() < 1e-3);

        // 3. Overshoot beyond MAX_ALTITUDE clamps cleanly.
        let lift_start = after.world_pos();
        assert!(model.begin_drag("pin-0", lift_start));
        assert!(model.set_active_space(DragSpace::axis(
            lift_start,
            Dir3::new(after.dir).unwrap()
        )));
        assert!(model.update_drag(after.dir * (GLOBE_RADIUS + 5.0)));
        assert!(model.commit_drag().is_some());
        assert!((model.state().pins[0].altitude - MAX_ALTITUDE).abs() < 1e-4);

        // 4. Cancel mid-drag restores original direction and altitude atomically.
        let saved = model.state().pins[0].clone();
        assert!(model.begin_drag("pin-0", saved.world_pos()));
        assert!(model.update_drag(Vec3::new(-1.0, -1.0, 1.0).normalize() * GLOBE_RADIUS));
        assert!(model.cancel_drag());
        assert_eq!(model.state().pins[0], saved);
    }

    #[test]
    fn off_center_head_grab_preserves_altitude_during_surface_glide_and_lifts_without_jump() {
        let mut model = DragModel::new(GlobeState::initial(), view);
        model.set_transition_duration(0.0);

        let initial_pin = model.state().pins[0].clone();
        assert!(initial_pin.altitude.abs() < 1e-6);

        // Simulate clicking `pin-0-head` from the perspective camera: the ray through the head
        // hits the globe shell at a displaced point, producing a non-zero 3D `grab_offset`.
        let camera = Vec3::new(0.0, 1.5, 6.8);
        let head_world = initial_pin.dir * (GLOBE_RADIUS + 0.42);
        let grab_ray = Ray3d::new(camera, Dir3::new(head_world - camera).unwrap());
        let grab_hit = ray_sphere_hit(grab_ray, GLOBE_RADIUS).expect("ray through head hits globe");
        assert!(
            grab_hit.distance(initial_pin.world_pos()) > 0.05,
            "off-center head grab should produce a non-trivial chord grab_offset"
        );
        assert!(model.begin_drag("pin-0", grab_hit));

        // 1. Grab frame has zero jump in direction or altitude.
        assert!(model.update_drag(grab_hit));
        let p0 = model.preview_drop_state().unwrap().pins[0].clone();
        assert!(p0.dir.distance(initial_pin.dir) < 1e-5);
        assert!(p0.altitude.abs() < 1e-5);

        // 2. Gliding across multiple front-hemisphere points keeps altitude strictly flush at 0.0.
        let waypoints = [
            Vec3::new(-0.3, 1.2, 1.5).normalize() * GLOBE_RADIUS,
            Vec3::new(0.4, 0.8, 1.75).normalize() * GLOBE_RADIUS,
            Vec3::new(0.75, 0.5, 1.75).normalize() * GLOBE_RADIUS,
        ];
        for pt in waypoints {
            assert!(model.update_drag(pt));
            let cur = model.preview_drop_state().unwrap().pins[0].clone();
            assert!(
                cur.altitude.abs() < 1e-5,
                "surface glide drifted altitude to {} at {pt:?}",
                cur.altitude
            );
            assert!((cur.dir.length() - 1.0).abs() < 1e-5);
        }

        // 3. Switching mid-drag to radial axis causes zero jump, then lifts cleanly along normal.
        let before_shift = model.preview_drop_state().unwrap().pins[0].clone();
        let normal = Dir3::new(before_shift.dir).unwrap();
        assert!(model.set_active_space(DragSpace::axis(before_shift.world_pos(), normal)));
        let after_switch = model.preview_drop_state().unwrap().pins[0].clone();
        assert!(after_switch.altitude.abs() < 1e-5);
        assert!(after_switch.dir.distance(before_shift.dir) < 1e-5);

        // Lift along the radial axis from the point `set_active_space` resolved from `last.ray`.
        let axis_space = DragSpace::axis(before_shift.world_pos(), normal);
        let last_wp = *waypoints.last().unwrap();
        let axis_base = axis_space
            .resolve(Ray3d::new(last_wp, Dir3::NEG_Z))
            .unwrap_or_else(|| axis_space.project_point(last_wp));
        assert!(model.update_drag(axis_base + before_shift.dir * 0.65));
        let lifted = model.preview_drop_state().unwrap().pins[0].clone();
        assert!((lifted.altitude - 0.65).abs() < 1e-3);
        assert!(lifted.dir.distance(before_shift.dir) < 1e-4);

        // Overshoot clamps cleanly to MAX_ALTITUDE and pulls back accurately to 0.50.
        assert!(model.update_drag(axis_base + before_shift.dir * 4.0));
        assert!((model.preview_drop_state().unwrap().pins[0].altitude - MAX_ALTITUDE).abs() < 1e-4);
        assert!(model.update_drag(axis_base + before_shift.dir * 0.50));
        let pulled_back = model.preview_drop_state().unwrap().pins[0].clone();
        assert!((pulled_back.altitude - 0.50).abs() < 1e-3);

        // 4. Switching back to the elevated surface shell keeps altitude locked at 0.50 while gliding.
        let elevated_r = GLOBE_RADIUS + pulled_back.altitude;
        assert!(model.set_active_space(sphere_surface_space(elevated_r)));
        let post_return = model.preview_drop_state().unwrap().pins[0].clone();
        assert!((post_return.altitude - 0.50).abs() < 1e-3);
        let elevated_target = Vec3::new(-0.5, 0.2, 1.8).normalize() * elevated_r;
        assert!(model.update_drag(elevated_target));
        assert!(model.commit_drag().is_some());

        let final_pin = model.state().pins[0].clone();
        assert!((final_pin.altitude - 0.50).abs() < 1e-3);
        assert!(final_pin.dir.distance(before_shift.dir) > 0.1);
    }
}
