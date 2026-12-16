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
                        Box::new(move |pointer| {
                            let mut next = start.clone();
                            if let Some(pin) = next.pins.get_mut(idx) {
                                let p = pointer.point;
                                let len = p.length();
                                if len > 1e-4 {
                                    pin.dir = p / len;
                                    pin.altitude = (len - GLOBE_RADIUS).clamp(0.0, MAX_ALTITUDE);
                                }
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
            Label::new(format!("lbl-pin-{idx}"), text, format!("pin-{idx}-head"))
                .with_offset(Vec2::new(0.0, 18.0))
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
}
