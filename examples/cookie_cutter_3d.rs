//! Live 3D extruded boolean carver built on `bevy_gradmesh` `path-ops` and `to_extruded_shape`.
//!
//! Drag the Star and Capsule cutter dies across the XZ workbench to carve beveled through-holes,
//! fuse overlapping cutouts into compound cavities, or notch the outer perimeter of a 3D slab in
//! real time. Pull the gold vertical handle on the right to stretch extrusion depth, or switch
//! modes (`Carve`, `Fuse`, `Invert`, `Rim`) from the bottom HUD bar.
//!
//! Run with `cargo run --example cookie_cutter_3d --features shapes-3d`.

use std::f32::consts::{FRAC_PI_2, TAU};

use bevy::prelude::*;
use bevy_composable_dragging::hud::{
    DEFAULT_LAYER as HUD_LAYER, HudHost, HudOverlayCamera, HudPlugin, Screen,
};
use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};
use bevy_composable_dragging::ops::{across_plane, along_axis};
use bevy_composable_dragging::widgets::{WidgetStyle, pill_button};
use bevy_composable_dragging::{
    DragHistory, DragHistoryPlugin, DragModel, DragSpace, DraggablePlugin, SdfShape, View,
    ViewNode,
};
use bevy_gradmesh::path_ops::{
    BoolOp, FillRule, LineJoin, OffsetOptions, Path2d, Polygon2d, StrokeOptions, boolean_paths,
    boolean_polygons, expand_stroke, normalize_path, offset_polygons,
};
use bevy_gradmesh::{Shape, ShapeDetail, Style};

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Point, Tour, TourPlugin, node, through_camera};

const HUD_HEIGHT: f32 = 720.0;
const LABEL_LAYER: usize = 3;
const TOL: f32 = 0.035;
const SLAB_HALF: Vec2 = Vec2::new(2.15, 1.42);
const DEPTH_MIN: f32 = 0.28;
const DEPTH_MAX: f32 = 1.15;
const CUTTER_MIN: Vec2 = Vec2::new(-2.8, -2.0);
const CUTTER_MAX: Vec2 = Vec2::new(2.8, 2.0);
const HANDLE_X: f32 = 2.75;

const MODES: [(BoolOp, &str, &str, Color); 3] = [
    (BoolOp::Subtract, "mode-carve", "Carve", Color::srgb(0.90, 0.36, 0.32)),
    (BoolOp::Union, "mode-fuse", "Fuse", Color::srgb(0.20, 0.72, 0.62)),
    (BoolOp::Xor, "mode-invert", "Invert", Color::srgb(0.56, 0.36, 0.92)),
];

#[derive(Clone, Debug, PartialEq)]
struct CarverState {
    screen: Screen,
    /// 2D slab-plane position `(x, -z)` of the Star cutter die.
    star_xy: Vec2,
    /// 2D slab-plane position `(x, -z)` of the Capsule cutter die.
    capsule_xy: Vec2,
    depth: f32,
    op: BoolOp,
    rim: bool,
}

impl CarverState {
    fn initial() -> Self {
        Self {
            screen: Screen::default(),
            star_xy: Vec2::new(-0.85, 0.05),
            capsule_xy: Vec2::new(0.85, -0.05),
            depth: 0.48,
            op: BoolOp::Subtract,
            rim: false,
        }
    }
}

impl HudHost for CarverState {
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

/// Maps 2D profile coordinates `(x, y)` onto the horizontal XZ tabletop `(x, height, -y)`.
fn profile_to_world(xy: Vec2, height: f32) -> Vec3 {
    Vec3::new(xy.x, height, -xy.y)
}

/// Maps an XZ tabletop delta back into 2D profile coordinates `(dx, -dz)`.
fn world_delta_to_profile(delta: Vec3) -> Vec2 {
    Vec2::new(delta.x, -delta.z)
}

/// Smooth rounded rectangle `Path2d` centered at origin.
fn rounded_rect_path(half: Vec2, radius: f32) -> Path2d {
    let corner = radius.min(half.x).min(half.y);
    let kappa = corner * 0.55228;
    let (half_w, half_h) = (half.x, half.y);
    let mut path = Path2d::new();
    path.move_to(Vec2::new(-half_w + corner, -half_h))
        .line_to(Vec2::new(half_w - corner, -half_h))
        .cubic_to(
            Vec2::new(half_w - corner + kappa, -half_h),
            Vec2::new(half_w, -half_h + corner - kappa),
            Vec2::new(half_w, -half_h + corner),
        )
        .line_to(Vec2::new(half_w, half_h - corner))
        .cubic_to(
            Vec2::new(half_w, half_h - corner + kappa),
            Vec2::new(half_w - corner + kappa, half_h),
            Vec2::new(half_w - corner, half_h),
        )
        .line_to(Vec2::new(-half_w + corner, half_h))
        .cubic_to(
            Vec2::new(-half_w + corner - kappa, half_h),
            Vec2::new(-half_w, half_h - corner + kappa),
            Vec2::new(-half_w, half_h - corner),
        )
        .line_to(Vec2::new(-half_w, -half_h + corner))
        .cubic_to(
            Vec2::new(-half_w, -half_h + corner - kappa),
            Vec2::new(-half_w + corner - kappa, -half_h),
            Vec2::new(-half_w + corner, -half_h),
        )
        .close();
    path
}

/// 5-point star `Path2d` centered at `center`.
fn star_path(center: Vec2, outer_r: f32, inner_r: f32) -> Path2d {
    let pts: Vec<Vec2> = (0..10)
        .map(|i| {
            let a = TAU * i as f32 / 10.0 + FRAC_PI_2;
            let r = if i % 2 == 0 { outer_r } else { inner_r };
            center + Vec2::from_angle(a) * r
        })
        .collect();
    Path2d::from_points(&pts, true)
}

/// Tilted capsule / stadium slot `Path2d` centered at `center`.
fn capsule_path(center: Vec2, half_len: f32, radius: f32, angle: f32) -> Path2d {
    let rot = Vec2::from_angle(angle);
    let steps = 12;
    let mut pts = Vec::with_capacity(steps * 2);
    for i in 0..steps {
        let a = -FRAC_PI_2 + std::f32::consts::PI * i as f32 / (steps - 1) as f32;
        pts.push(center + rot.rotate(Vec2::new(half_len + a.cos() * radius, a.sin() * radius)));
    }
    for i in 0..steps {
        let a = FRAC_PI_2 + std::f32::consts::PI * i as f32 / (steps - 1) as f32;
        pts.push(center + rot.rotate(Vec2::new(-half_len + a.cos() * radius, a.sin() * radius)));
    }
    Path2d::from_points(&pts, true)
}

fn compute_workpiece(
    state: &CarverState,
) -> (Vec<Polygon2d>, Vec<Polygon2d>, Vec<Polygon2d>, Vec<Polygon2d>) {
    let slab_path = rounded_rect_path(SLAB_HALF, 0.34);
    let star = star_path(state.star_xy, 0.78, 0.38);
    let capsule = capsule_path(state.capsule_xy, 0.42, 0.30, 0.45);

    let slab_polys = normalize_path(&slab_path, FillRule::NonZero, TOL).unwrap_or_default();
    let ring_opts = StrokeOptions::new(0.085)
        .with_join(LineJoin::Round)
        .with_tolerance(TOL);
    let star_rings = expand_stroke(&star, ring_opts.clone()).unwrap_or_default();
    let cap_rings = expand_stroke(&capsule, ring_opts).unwrap_or_default();
    let cutters = boolean_paths(&star, &capsule, BoolOp::Union, FillRule::NonZero, TOL)
        .unwrap_or_default();
    let body = boolean_polygons(&slab_polys, &cutters, state.op, FillRule::NonZero)
        .unwrap_or_default();

    let rim = if state.rim {
        let expanded = offset_polygons(
            &body,
            0.16,
            OffsetOptions::new(LineJoin::Round).with_tolerance(TOL),
        )
        .unwrap_or_default();
        boolean_polygons(&expanded, &body, BoolOp::Subtract, FillRule::NonZero).unwrap_or_default()
    } else {
        Vec::new()
    };

    (body, rim, star_rings, cap_rings)
}

fn push_table_and_workpiece(
    view: &mut View<CarverState>,
    state: &CarverState,
    body: &[Polygon2d],
    rim: &[Polygon2d],
) {
    let flat_rot = Quat::from_rotation_x(-FRAC_PI_2);

    // Matte studio tabletop pad so carved through-holes reveal dark depth underneath.
    view.push(
        ViewNode::grad("workbench", Shape::cuboid(Vec3::new(6.8, 0.12, 4.4), 0.04, ShapeDetail::Low))
            .at(Vec3::new(0.0, -0.07, 0.0))
            .with_style(Style::dual_directional_up(
                Color::srgb(0.08, 0.10, 0.14),
                Color::srgb(0.13, 0.16, 0.22),
            ))
            .pickable(false),
    );

    // Extruded polygons lie in XY with extrusion depth along local +Z. Rotating by -FRAC_PI_2
    // around X maps local +Z to world +Y, so using Vec3::Z produces a true bottom-to-top gradient
    // along cavity walls and outer bevels.
    let body_style = match state.op {
        BoolOp::Subtract => Style::dual_directional(
            Color::srgb(0.42, 0.16, 0.12),
            Color::srgb(0.95, 0.66, 0.40),
            Vec3::Z,
        ),
        BoolOp::Union => Style::dual_directional(
            Color::srgb(0.06, 0.30, 0.36),
            Color::srgb(0.40, 0.90, 0.78),
            Vec3::Z,
        ),
        _ => Style::dual_directional(
            Color::srgb(0.24, 0.12, 0.46),
            Color::srgb(0.86, 0.48, 0.90),
            Vec3::Z,
        ),
    }
    .with_rim(Color::srgb(1.0, 0.94, 0.84), 0.85);

    for (idx, poly) in body.iter().enumerate() {
        let shape = poly.to_extruded_shape(state.depth, 0.08, ShapeDetail::Low);
        view.push(
            ViewNode::grad(format!("slab-{idx}"), shape)
                .with_transform(
                    Transform::from_xyz(0.0, state.depth * 0.5, 0.0).with_rotation(flat_rot),
                )
                .with_style(body_style.clone())
                .pickable(false),
        );
    }

    let rim_style = Style::dual_directional(
        Color::srgb(0.20, 0.24, 0.34),
        Color::srgb(0.76, 0.84, 0.94),
        Vec3::Z,
    );
    let rim_depth = state.depth + 0.10;
    for (idx, poly) in rim.iter().enumerate() {
        let shape = poly.to_extruded_shape(rim_depth, 0.05, ShapeDetail::Low);
        view.push(
            ViewNode::grad(format!("rim-{idx}"), shape)
                .with_transform(
                    Transform::from_xyz(0.0, rim_depth * 0.5, 0.0).with_rotation(flat_rot),
                )
                .with_style(rim_style.clone())
                .pickable(false),
        );
    }
}

fn push_cutters_and_depth_handle(
    view: &mut View<CarverState>,
    state: &CarverState,
    star_rings: &[Polygon2d],
    cap_rings: &[Polygon2d],
) {
    let flat_rot = Quat::from_rotation_x(-FRAC_PI_2);
    let ring_h = 0.12;
    let ring_y = state.depth + 0.12;

    // Hollow `expand_stroke` cookie-cutter rims hover cleanly above the slab so carved holes
    // stay completely unobstructed down to the dark workbench.
    let star_style = Style::dual_directional(
        Color::srgb(0.76, 0.20, 0.28),
        Color::srgb(1.0, 0.62, 0.48),
        Vec3::Z,
    );
    for (idx, poly) in star_rings.iter().enumerate() {
        view.push(
            ViewNode::grad(
                format!("cutter-star-rim-{idx}"),
                poly.to_extruded_shape(ring_h, 0.02, ShapeDetail::Low),
            )
            .with_transform(Transform::from_xyz(0.0, ring_y, 0.0).with_rotation(flat_rot))
            .with_style(star_style.clone())
            .pickable(false),
        );
    }

    let cap_style = Style::dual_directional(
        Color::srgb(0.14, 0.44, 0.82),
        Color::srgb(0.44, 0.92, 0.98),
        Vec3::Z,
    );
    for (idx, poly) in cap_rings.iter().enumerate() {
        view.push(
            ViewNode::grad(
                format!("cutter-cap-rim-{idx}"),
                poly.to_extruded_shape(ring_h, 0.02, ShapeDetail::Low),
            )
            .with_transform(Transform::from_xyz(0.0, ring_y, 0.0).with_rotation(flat_rot))
            .with_style(cap_style.clone())
            .pickable(false),
        );
    }

    // Draggable top finials centered in each cookie-cutter rim.
    let knob_y = ring_y + 0.16;
    view.push(
        ViewNode::sphere("cutter-star", 0.20)
            .at(profile_to_world(state.star_xy, knob_y))
            .with_style(
                Style::shaded(Color::srgb(0.98, 0.44, 0.42), 0.78)
                    .with_rim(Color::srgb(1.0, 0.85, 0.76), 1.4),
            )
            .draggable_in(DragSpace::plane(Vec3::Y * knob_y, Dir3::Y), || {
                across_plane(|s: &CarverState, d| CarverState {
                    star_xy: (s.star_xy + world_delta_to_profile(d)).clamp(CUTTER_MIN, CUTTER_MAX),
                    ..s.clone()
                })
                .into()
            }),
    );

    view.push(
        ViewNode::sphere("cutter-capsule", 0.20)
            .at(profile_to_world(state.capsule_xy, knob_y))
            .with_style(
                Style::shaded(Color::srgb(0.30, 0.78, 0.98), 0.78)
                    .with_rim(Color::srgb(0.80, 0.96, 1.0), 1.4),
            )
            .draggable_in(DragSpace::plane(Vec3::Y * knob_y, Dir3::Y), || {
                across_plane(|s: &CarverState, d| CarverState {
                    capsule_xy: (s.capsule_xy + world_delta_to_profile(d))
                        .clamp(CUTTER_MIN, CUTTER_MAX),
                    ..s.clone()
                })
                .into()
            }),
    );

    // Vertical extrusion-depth rail + handle beside the right edge of the slab.
    view.push(
        ViewNode::cylinder("depth-rail", 0.03, DEPTH_MAX)
            .at(Vec3::new(HANDLE_X, DEPTH_MAX * 0.5, 0.0))
            .with_style(Style::shaded(Color::srgb(0.32, 0.38, 0.48), 0.7))
            .pickable(false)
            .casts_shadow(false),
    );
    let handle_pos = Vec3::new(HANDLE_X, state.depth, 0.0);
    view.push(
        ViewNode::cylinder("depth-handle", 0.22, 0.14)
            .at(handle_pos)
            .with_style(
                Style::shaded(Color::srgb(0.98, 0.78, 0.24), 0.75)
                    .with_rim(Color::srgb(1.0, 0.95, 0.72), 1.3),
            )
            .draggable_in(DragSpace::axis(handle_pos, Dir3::Y), || {
                along_axis(|s: &CarverState, dy| CarverState {
                    depth: (s.depth + dy).clamp(DEPTH_MIN, DEPTH_MAX),
                    ..s.clone()
                })
                .into()
            }),
    );
}

fn push_hud(view: &mut View<CarverState>, state: &CarverState) {
    let bar = SdfShape::rect(Vec2::new(560.0, 62.0))
        .with_corner_radius(18.0)
        .with_color(Color::srgba(0.09, 0.11, 0.17, 0.92))
        .with_border(1.5, Color::srgba(0.42, 0.54, 0.74, 0.45));
    view.push(
        ViewNode::sdf("hud-bar", bar)
            .at_xy(Vec2::new(0.0, -300.0))
            .with_z(0.0)
            .on_layer(HUD_LAYER)
            .pickable(false)
            .casts_shadow(false),
    );

    let style = WidgetStyle::default().on_layer(HUD_LAYER).with_overshoot(0.06);
    for (idx, (op, id, _, accent)) in MODES.into_iter().enumerate() {
        let x = -195.0 + idx as f32 * 130.0;
        pill_button(
            id,
            Vec2::new(x, -300.0),
            Vec2::new(114.0, 36.0),
            state.op == op,
            CarverState { op, ..state.clone() },
        )
        .with_style(style.with_accent(accent))
        .push_into(view);
    }

    pill_button(
        "btn-rim",
        Vec2::new(195.0, -300.0),
        Vec2::new(114.0, 36.0),
        state.rim,
        CarverState {
            rim: !state.rim,
            ..state.clone()
        },
    )
    .with_style(style.with_accent(Color::srgb(0.72, 0.78, 0.90)))
    .push_into(view);
}

fn view(state: &CarverState) -> View<CarverState> {
    let mut view = View::new();
    let (body, rim, star_polys, cap_polys) = compute_workpiece(state);
    push_table_and_workpiece(&mut view, state, &body, &rim);
    push_cutters_and_depth_handle(&mut view, state, &star_polys, &cap_polys);
    push_hud(&mut view, state);
    view
}

fn labels(state: &CarverState, _view: &View<CarverState>) -> Vec<Label> {
    let (body, _, _, _) = compute_workpiece(state);
    let holes: usize = body.iter().map(|p| p.holes.len()).sum();

    let mut out = vec![
        Label::new("lbl-depth", format!("H {:.2}", state.depth), "depth-handle")
            .with_offset(Vec2::new(48.0, 0.0))
            .with_font_size(12.5),
        Label::new("lbl-rim", if state.rim { "Rim: ON" } else { "Rim: OFF" }, "btn-rim")
            .in_hud_layer(HUD_LAYER)
            .with_font_size(12.5),
        Label::at(
            "lbl-status",
            format!(
                "Solids: {}   |   Through-holes: {}   |   Drag dies on XZ or lift gold height knob",
                body.len(),
                holes
            ),
            Vec3::new(0.0, -252.0, 0.0),
        )
        .in_hud_layer(HUD_LAYER)
        .with_font_size(12.0)
        .with_color(Color::srgb(0.70, 0.78, 0.90)),
    ];

    for (_, id, title, _) in MODES {
        out.push(
            Label::new(format!("lbl-{id}"), title, id)
                .in_hud_layer(HUD_LAYER)
                .with_font_size(13.0),
        );
    }
    out
}

fn handle_undo_redo(
    keys: Res<ButtonInput<KeyCode>>,
    mut model: ResMut<DragModel<CarverState>>,
    mut history: ResMut<DragHistory<CarverState>>,
) {
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    if keys.just_pressed(KeyCode::KeyZ) {
        if shift {
            history.redo(&mut model);
        } else {
            history.undo(&mut model);
        }
    } else if keys.just_pressed(KeyCode::KeyY) {
        history.redo(&mut model);
    }
}

fn world_pt(p: Vec3) -> Point {
    through_camera::<SceneCamera>(move |_| Some(p))
}

fn scripted_tour() -> Tour {
    Tour::new()
        .wait(0.25)
        // 1. Slide Capsule left into Star so both cutouts fuse into one compound beveled cavity.
        .drag(
            node::<CarverState, SceneCamera>("cutter-capsule"),
            [world_pt(profile_to_world(Vec2::new(-0.20, 0.02), 0.76))],
        )
        .wait(0.2)
        // 2. Pull Star across the front-left perimeter to carve a beveled edge notch.
        .drag(
            node::<CarverState, SceneCamera>("cutter-star"),
            [world_pt(profile_to_world(Vec2::new(-1.85, -0.85), 0.76))],
        )
        .wait(0.2)
        // 3. Lift the gold vertical depth handle to stretch the machined 3D part taller.
        .drag(
            node::<CarverState, SceneCamera>("depth-handle"),
            [world_pt(Vec3::new(HANDLE_X, 0.96, 0.0))],
        )
        .wait(0.2)
        // 4. Toggle Fuse (Union) and add the offset beveled collar rim.
        .click(node::<CarverState, HudOverlayCamera>("mode-fuse"))
        .wait(0.25)
        .click(node::<CarverState, HudOverlayCamera>("btn-rim"))
        .wait(0.4)
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("cookie_cutter_3d"))
        .insert_resource(ClearColor(Color::srgb(0.05, 0.065, 0.10)))
        .add_plugins(DraggablePlugin::new(CarverState::initial(), view))
        .add_plugins(
            HudPlugin::<CarverState>::new(HUD_HEIGHT)
                .with_overlay_camera(HUD_LAYER, 1)
                .camera::<SceneCamera>(),
        )
        .add_plugins(DragHistoryPlugin::<CarverState>::new(64))
        .insert_resource(LabelsResource::<CarverState>::new(labels, LABEL_LAYER))
        .add_plugins(LabelPlugin::<CarverState>::default())
        .add_plugins(TourPlugin::new(scripted_tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_cookie_cutter_3d.gif")
                .with_title("cookie_cutter_3d")
                .with_description("Live 2D path-ops booleans and offsets extruded to beveled 3D solids")
                .animation(600),
        )
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_perspective_scene(
                &mut commands,
                Vec3::new(0.0, 4.9, 5.5),
                Vec3::new(0.15, 0.0, 0.25),
            );
        })
        .add_systems(Update, handle_undo_redo);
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
    fn separated_overlapping_and_edge_cutters_update_holes_and_area() {
        let separated = CarverState::initial();
        let (body_sep, _, _, _) = compute_workpiece(&separated);
        assert_eq!(body_sep.len(), 1);
        assert_eq!(body_sep[0].holes.len(), 2, "two separated interior cutters carve 2 holes");

        let mut merged = separated.clone();
        merged.capsule_xy = Vec2::new(-0.35, 0.05);
        let (body_merged, _, _, _) = compute_workpiece(&merged);
        assert_eq!(body_merged.len(), 1);
        assert_eq!(
            body_merged[0].holes.len(),
            1,
            "overlapping cutters merge into one compound hole"
        );

        let mut notched = separated;
        notched.star_xy = Vec2::new(-2.0, 0.0);
        notched.capsule_xy = Vec2::new(2.0, 0.0);
        let (body_notched, _, _, _) = compute_workpiece(&notched);
        assert_eq!(body_notched.len(), 1);
        assert_eq!(body_notched[0].holes.len(), 0, "edge cutters carve perimeter notches");
    }

    #[test]
    fn union_has_larger_area_than_subtract_and_rim_adds_positive_collar() {
        let mut state = CarverState::initial();
        state.star_xy = Vec2::new(-2.0, 0.0);
        state.op = BoolOp::Subtract;
        let (sub_body, _, _, _) = compute_workpiece(&state);
        let sub_area: f32 = sub_body.iter().map(Polygon2d::area).sum();

        state.op = BoolOp::Union;
        state.rim = true;
        let (union_body, rim_polys, _, _) = compute_workpiece(&state);
        let union_area: f32 = union_body.iter().map(Polygon2d::area).sum();
        let rim_area: f32 = rim_polys.iter().map(Polygon2d::area).sum();

        assert!(union_area > sub_area);
        assert!(rim_area > 0.5, "offset rim collar should have positive area");
    }

    #[test]
    fn depth_handle_drag_clamps_and_updates_extrusion_bounds() {
        let mut model = DragModel::new(CarverState::initial(), view);
        model.set_transition_duration(0.0);

        let handle = model.view().world_position("depth-handle").expect("depth handle");
        assert!(model.begin_drag("depth-handle", handle));
        assert!(model.update_drag(handle + Vec3::Y * 5.0));
        let (_, committed) = model.commit_drag().expect("commit depth drag");
        assert!((committed.depth - DEPTH_MAX).abs() < 1e-3);

        let slab = model
            .view()
            .nodes()
            .iter()
            .find(|n| &*n.id == "slab-0")
            .expect("extruded slab node");
        assert!((slab.geometry.bounds().half_extents.z - DEPTH_MAX * 0.5).abs() < 0.05);

        let saved = model.state().clone();
        let star = model.view().world_position("cutter-star").expect("star knob");
        assert!(model.begin_drag("cutter-star", star));
        assert!(model.update_drag(star + Vec3::X * 0.6));
        assert!(model.cancel_drag());
        assert_eq!(model.state(), &saved);
    }
}
