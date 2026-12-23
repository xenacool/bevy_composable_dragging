//! Interactive 2D Bezier boolean studio built on `bevy_gradmesh` `path-ops`.
//!
//! Drag shapes A and B (or spin B's orbital rotate handle) across a live canvas to compute
//! `Union`, `Intersect`, `Subtract`, `Xor`, and `Divide` in real time. In `Divide` mode, drag
//! the `Explode` slider to bloom the disjoint planar pieces radially apart with stable
//! region-based gradients. Press `Z` / `Shift+Z` (or `Y`) to undo and redo.
//!
//! Run with `cargo run --example path_boolean_studio --features shapes-2d`.

use std::f32::consts::{FRAC_PI_2, TAU};

use bevy::prelude::*;
use bevy_composable_dragging::hud::{
    DEFAULT_LAYER as HUD_LAYER, HudHost, HudOverlayCamera, HudPlugin, Screen,
};
use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};
use bevy_composable_dragging::ops::{Lens, across_plane, around_axis};
use bevy_composable_dragging::widgets::{WidgetStyle, pill_button, slider, wire};
use bevy_composable_dragging::{
    DragHistory, DragHistoryPlugin, DragModel, DragSpace, DraggablePlugin, Rendering, SdfShape,
    View, ViewNode,
};
use bevy_gradmesh::path_ops::{BoolOp, FillRule, Path2d, Polygon2d, boolean_paths, normalize_path};
use bevy_gradmesh::{BlendMode, ShapeDetail, Style};

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Point, Tour, TourPlugin, node, through_camera};

const VIEWPORT_HEIGHT: f32 = 720.0;
const LABEL_LAYER: usize = 3;
const FLAT_TOL: f32 = 1.0;
const STAGE_MIN: Vec2 = Vec2::new(-440.0, -145.0);
const STAGE_MAX: Vec2 = Vec2::new(440.0, 200.0);
const ROT_HANDLE_DIST: f32 = 108.0;

const OPS: [(BoolOp, &str, &str, Color); 5] = [
    (BoolOp::Union, "op-union", "Union", Color::srgb(0.16, 0.72, 0.64)),
    (BoolOp::Intersect, "op-intersect", "Intersect", Color::srgb(0.92, 0.62, 0.16)),
    (BoolOp::Subtract, "op-subtract", "Subtract", Color::srgb(0.88, 0.28, 0.44)),
    (BoolOp::Xor, "op-xor", "Xor", Color::srgb(0.56, 0.34, 0.92)),
    (BoolOp::Divide, "op-divide", "Divide", Color::srgb(0.28, 0.62, 0.96)),
];

#[derive(Clone, Debug, PartialEq)]
struct BooleanStudio {
    screen: Screen,
    pos_a: Vec2,
    pos_b: Vec2,
    angle_b: f32,
    op: BoolOp,
    fill_rule: FillRule,
    explode: f32,
}

impl BooleanStudio {
    fn initial() -> Self {
        Self {
            screen: Screen::default(),
            pos_a: Vec2::new(-70.0, 35.0),
            pos_b: Vec2::new(72.0, 35.0),
            angle_b: 0.25,
            op: BoolOp::Union,
            fill_rule: FillRule::NonZero,
            explode: 0.0,
        }
    }

    fn rot_handle_pos(&self) -> Vec2 {
        self.pos_b + Vec2::from_angle(self.angle_b) * ROT_HANDLE_DIST
    }
}

impl HudHost for BooleanStudio {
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

/// Smooth 4-lobe cubic Bezier quatrefoil centered at `center`.
fn bezier_blossom(center: Vec2, radius: f32) -> Path2d {
    let lobes = 8;
    let pts: Vec<Vec2> = (0..lobes)
        .map(|i| {
            let a = TAU * i as f32 / lobes as f32;
            let r = if i % 2 == 0 { radius } else { radius * 0.74 };
            center + Vec2::from_angle(a) * r
        })
        .collect();
    let mut path = Path2d::new();
    path.move_to(pts[0]);
    for i in 0..lobes {
        let p0 = pts[i];
        let p3 = pts[(i + 1) % lobes];
        let prev = pts[(i + lobes - 1) % lobes];
        let next = pts[(i + 2) % lobes];
        path.cubic_to(p0 + (p3 - prev) * 0.24, p3 - (next - p0) * 0.24, p3);
    }
    path.close();
    path
}

/// Smooth cubic Bezier lens centered at `center` and rotated by `angle`.
fn bezier_lens(center: Vec2, rx: f32, ry: f32, angle: f32) -> Path2d {
    let rot = Vec2::from_angle(angle);
    let tx = |v: Vec2| center + rot.rotate(v);
    let mut path = Path2d::new();
    path.move_to(tx(Vec2::new(-rx, 0.0)))
        .cubic_to(
            tx(Vec2::new(-rx * 0.45, ry * 1.15)),
            tx(Vec2::new(rx * 0.45, ry * 1.15)),
            tx(Vec2::new(rx, 0.0)),
        )
        .cubic_to(
            tx(Vec2::new(rx * 0.45, -ry * 1.15)),
            tx(Vec2::new(-rx * 0.45, -ry * 1.15)),
            tx(Vec2::new(-rx, 0.0)),
        )
        .close();
    path
}

fn ring_centroid_and_area(ring: &[Vec2]) -> (Vec2, f32) {
    let n = ring.len();
    if n < 3 {
        return (Vec2::ZERO, 0.0);
    }
    let mut double_area = 0.0;
    let mut cx = 0.0;
    let mut cy = 0.0;
    for i in 0..n {
        let a = ring[i];
        let b = ring[(i + 1) % n];
        let cross = a.x * b.y - b.x * a.y;
        double_area += cross;
        cx += (a.x + b.x) * cross;
        cy += (a.y + b.y) * cross;
    }
    if double_area.abs() < 1e-4 {
        let mean = ring.iter().copied().sum::<Vec2>() / n as f32;
        return (mean, 0.0);
    }
    (Vec2::new(cx, cy) / (3.0 * double_area), double_area * 0.5)
}

fn polygon_centroid(poly: &Polygon2d) -> Vec2 {
    let (mut c, mut total) = ring_centroid_and_area(&poly.outer);
    c *= total;
    for hole in &poly.holes {
        let (hc, ha) = ring_centroid_and_area(hole);
        c += hc * ha;
        total += ha;
    }
    if total.abs() > 1e-4 { c / total } else { Vec2::ZERO }
}

fn ring_contains(ring: &[Vec2], point: Vec2) -> bool {
    let len = ring.len();
    if len < 3 {
        return false;
    }
    let mut inside = false;
    let mut prev = len - 1;
    for idx in 0..len {
        let (start, end) = (ring[idx], ring[prev]);
        if ((start.y > point.y) != (end.y > point.y))
            && (point.x < (end.x - start.x) * (point.y - start.y) / (end.y - start.y) + start.x)
        {
            inside = !inside;
        }
        prev = idx;
    }
    inside
}

fn polys_contain(polys: &[Polygon2d], p: Vec2) -> bool {
    polys.iter().any(|poly| {
        ring_contains(&poly.outer, p) && !poly.holes.iter().any(|h| ring_contains(h, p))
    })
}

fn interior_sample(poly: &Polygon2d, centroid: Vec2) -> Vec2 {
    if polys_contain(std::slice::from_ref(poly), centroid) {
        return centroid;
    }
    let n = poly.outer.len();
    for i in 0..n {
        let (a, b) = (poly.outer[i], poly.outer[(i + 1) % n]);
        let edge = b - a;
        let len = edge.length();
        if len > 1e-3 {
            let inward = Vec2::new(-edge.y, edge.x) / len;
            let probe = (a + b) * 0.5 + inward * 1.5;
            if polys_contain(std::slice::from_ref(poly), probe) {
                return probe;
            }
        }
    }
    centroid
}

fn compute_boolean(studio: &BooleanStudio) -> (Vec<Polygon2d>, Vec<Polygon2d>, Vec<Polygon2d>) {
    let path_a = bezier_blossom(studio.pos_a, 158.0);
    let path_b = bezier_lens(studio.pos_b, 98.0, 66.0, studio.angle_b);
    let norm_a = normalize_path(&path_a, studio.fill_rule, FLAT_TOL).unwrap_or_default();
    let norm_b = normalize_path(&path_b, studio.fill_rule, FLAT_TOL).unwrap_or_default();
    let result = boolean_paths(&path_a, &path_b, studio.op, studio.fill_rule, FLAT_TOL)
        .unwrap_or_default();
    (norm_a, norm_b, result)
}

fn grad_style(c0: Color, c1: Color) -> Style {
    Style::dual_directional(c0, c1, Vec3::new(0.45, 0.89, 0.0).normalize())
}

fn op_style(op: BoolOp) -> Style {
    match op {
        BoolOp::Union => grad_style(Color::srgb(0.10, 0.62, 0.58), Color::srgb(0.42, 0.95, 0.76)),
        BoolOp::Intersect => {
            grad_style(Color::srgb(0.92, 0.48, 0.12), Color::srgb(1.0, 0.90, 0.36))
        }
        BoolOp::Subtract => {
            grad_style(Color::srgb(0.84, 0.22, 0.42), Color::srgb(1.0, 0.62, 0.48))
        }
        BoolOp::Xor => grad_style(Color::srgb(0.46, 0.26, 0.90), Color::srgb(0.95, 0.44, 0.84)),
        BoolOp::Divide => grad_style(Color::srgb(0.24, 0.56, 0.96), Color::srgb(0.44, 0.90, 0.96)),
    }
}

fn divide_style(in_a: bool, in_b: bool) -> Style {
    match (in_a, in_b) {
        (true, false) => grad_style(Color::srgb(0.90, 0.30, 0.40), Color::srgb(1.0, 0.68, 0.46)),
        (true, true) => grad_style(Color::srgb(0.96, 0.74, 0.18), Color::srgb(0.62, 0.94, 0.44)),
        (false, true) => grad_style(Color::srgb(0.20, 0.58, 0.96), Color::srgb(0.42, 0.90, 0.95)),
        (false, false) => grad_style(Color::srgb(0.60, 0.36, 0.92), Color::srgb(0.92, 0.52, 0.84)),
    }
}

fn push_ghosts(
    view: &mut View<BooleanStudio>,
    studio: &BooleanStudio,
    norm_a: &[Polygon2d],
    norm_b: &[Polygon2d],
) {
    let fade = if studio.op == BoolOp::Divide {
        (1.0 - studio.explode * 2.5).clamp(0.0, 1.0)
    } else {
        1.0
    };
    if fade <= 0.01 {
        return;
    }
    let ghost_a = Style::dual_directional_up(
        Color::srgba(0.95, 0.38, 0.36, 0.18 * fade),
        Color::srgba(1.0, 0.70, 0.42, 0.22 * fade),
    )
    .with_blend_mode(BlendMode::Transparent);
    let ghost_b = Style::dual_directional_up(
        Color::srgba(0.24, 0.62, 0.98, 0.18 * fade),
        Color::srgba(0.44, 0.92, 0.96, 0.22 * fade),
    )
    .with_blend_mode(BlendMode::Transparent);

    for (idx, poly) in norm_a.iter().enumerate() {
        view.push(
            ViewNode::grad(format!("ghost-a-{idx}"), poly.to_shape(ShapeDetail::Low))
                .with_z(0.15)
                .with_style(ghost_a.clone())
                .casts_shadow(false)
                .draggable_in(DragSpace::world_plane(0.15), || {
                    across_plane(|s: &BooleanStudio, d| BooleanStudio {
                        pos_a: (s.pos_a + d.truncate()).clamp(STAGE_MIN, STAGE_MAX),
                        ..s.clone()
                    })
                    .into()
                }),
        );
    }
    for (idx, poly) in norm_b.iter().enumerate() {
        view.push(
            ViewNode::grad(format!("ghost-b-{idx}"), poly.to_shape(ShapeDetail::Low))
                .with_z(0.20)
                .with_style(ghost_b.clone())
                .casts_shadow(false)
                .draggable_in(DragSpace::world_plane(0.20), || {
                    across_plane(|s: &BooleanStudio, d| BooleanStudio {
                        pos_b: (s.pos_b + d.truncate()).clamp(STAGE_MIN, STAGE_MAX),
                        ..s.clone()
                    })
                    .into()
                }),
        );
    }
}

fn push_result(
    view: &mut View<BooleanStudio>,
    studio: &BooleanStudio,
    norm_a: &[Polygon2d],
    norm_b: &[Polygon2d],
    result: &[Polygon2d],
) {
    let center_mid = studio.pos_a.midpoint(studio.pos_b);
    for (idx, poly) in result.iter().enumerate() {
        let (style, offset) = if studio.op == BoolOp::Divide {
            let centroid = polygon_centroid(poly);
            let probe = interior_sample(poly, centroid);
            let style = divide_style(polys_contain(norm_a, probe), polys_contain(norm_b, probe));
            (style, (centroid - center_mid) * studio.explode)
        } else {
            (op_style(studio.op), Vec2::ZERO)
        };
        view.push(
            ViewNode::grad(format!("res-{idx}"), poly.to_shape(ShapeDetail::Low))
                .at_xy(offset)
                .with_z(0.45 + idx as f32 * 0.01)
                .with_style(style)
                .pickable(false)
                .casts_shadow(false),
        );
    }
}

fn push_handles(view: &mut View<BooleanStudio>, studio: &BooleanStudio) {
    let grab_a_mat = SdfShape::ellipse(Vec2::splat(34.0))
        .with_color(Color::srgba(0.10, 0.13, 0.19, 0.85))
        .with_border(2.5, Color::srgb(1.0, 0.56, 0.44));
    view.push(
        ViewNode::sdf("grab-a", grab_a_mat)
            .at_xy(studio.pos_a)
            .with_z(1.0)
            .casts_shadow(false)
            .draggable_in(DragSpace::world_plane(1.0), || {
                across_plane(|s: &BooleanStudio, d| BooleanStudio {
                    pos_a: (s.pos_a + d.truncate()).clamp(STAGE_MIN, STAGE_MAX),
                    ..s.clone()
                })
                .into()
            }),
    );

    let rot_pos = studio.rot_handle_pos();
    for node in wire("rot-tether", studio.pos_b, rot_pos)
        .with_thickness(2.0)
        .with_color(Color::srgba(0.56, 0.86, 1.0, 0.55))
        .on_layer(0)
        .at_depth(0.95)
        .build()
    {
        view.push(node);
    }

    let grab_b_mat = SdfShape::ellipse(Vec2::splat(34.0))
        .with_color(Color::srgba(0.10, 0.13, 0.19, 0.85))
        .with_border(2.5, Color::srgb(0.42, 0.84, 1.0));
    view.push(
        ViewNode::sdf("grab-b", grab_b_mat)
            .at_xy(studio.pos_b)
            .with_z(1.05)
            .casts_shadow(false)
            .draggable_in(DragSpace::world_plane(1.05), || {
                across_plane(|s: &BooleanStudio, d| BooleanStudio {
                    pos_b: (s.pos_b + d.truncate()).clamp(STAGE_MIN, STAGE_MAX),
                    ..s.clone()
                })
                .into()
            }),
    );

    let pivot = studio.pos_b.extend(1.1);
    let rot_mat = SdfShape::ellipse(Vec2::splat(20.0))
        .with_color(Color::srgb(0.94, 0.97, 1.0))
        .with_border(2.5, Color::srgb(0.38, 0.82, 1.0));
    view.push(
        ViewNode::sdf("rot-b", rot_mat)
            .at_xy(rot_pos)
            .with_z(1.1)
            .casts_shadow(false)
            .draggable_in(DragSpace::plane(pivot, Dir3::Z), || {
                around_axis(|s: &BooleanStudio, delta| BooleanStudio {
                    angle_b: s.angle_b + delta,
                    ..s.clone()
                })
                .into()
            }),
    );
}

fn push_hud(view: &mut View<BooleanStudio>, studio: &BooleanStudio) {
    let bar = SdfShape::rect(Vec2::new(1120.0, 68.0))
        .with_corner_radius(20.0)
        .with_color(Color::srgba(0.09, 0.11, 0.17, 0.94))
        .with_border(1.5, Color::srgba(0.40, 0.52, 0.72, 0.45));
    view.push(
        ViewNode::sdf("hud-bar", bar)
            .at_xy(Vec2::new(0.0, -296.0))
            .with_z(0.0)
            .on_layer(HUD_LAYER)
            .pickable(false)
            .casts_shadow(false),
    );

    let base_style = WidgetStyle::default().on_layer(HUD_LAYER).with_overshoot(0.05);
    for (idx, (op, id, _, accent)) in OPS.into_iter().enumerate() {
        let x = -486.0 + idx as f32 * 116.0;
        pill_button(
            id,
            Vec2::new(x, -296.0),
            Vec2::new(104.0, 38.0),
            studio.op == op,
            BooleanStudio {
                op,
                ..studio.clone()
            },
        )
        .with_style(base_style.with_accent(accent))
        .push_into(view);
    }

    let next_rule = match studio.fill_rule {
        FillRule::NonZero => FillRule::EvenOdd,
        FillRule::EvenOdd => FillRule::NonZero,
    };
    pill_button(
        "btn-fill",
        Vec2::new(112.0, -296.0),
        Vec2::new(106.0, 38.0),
        studio.fill_rule == FillRule::EvenOdd,
        BooleanStudio {
            fill_rule: next_rule,
            ..studio.clone()
        },
    )
    .with_style(base_style.with_accent(Color::srgb(0.45, 0.62, 0.88)))
    .push_into(view);

    slider(
        "explode-slider",
        Vec2::new(365.0, -296.0),
        270.0,
        (0.0, 0.65),
        Lens::new(
            |s: &BooleanStudio| s.explode,
            |s: &BooleanStudio, explode| BooleanStudio {
                explode,
                ..s.clone()
            },
        ),
    )
    .with_style(base_style.with_accent(Color::srgb(0.32, 0.70, 0.98)))
    .push_into(studio, view);
}

fn view(studio: &BooleanStudio) -> View<BooleanStudio> {
    let mut view = View::new();
    let (norm_a, norm_b, result) = compute_boolean(studio);

    push_ghosts(&mut view, studio, &norm_a, &norm_b);
    push_result(&mut view, studio, &norm_a, &norm_b, &result);
    push_handles(&mut view, studio);
    push_hud(&mut view, studio);
    view
}

fn labels(studio: &BooleanStudio, _view: &View<BooleanStudio>) -> Vec<Label> {
    let (_, _, result) = compute_boolean(studio);
    let holes: usize = result.iter().map(|p| p.holes.len()).sum();
    let rule_name = match studio.fill_rule {
        FillRule::NonZero => "NonZero",
        FillRule::EvenOdd => "EvenOdd",
    };

    let mut out = vec![
        Label::new("lbl-a", "A", "grab-a").with_font_size(14.0),
        Label::new("lbl-b", "B", "grab-b").with_font_size(14.0),
        Label::new("lbl-fill", rule_name, "btn-fill")
            .in_hud_layer(HUD_LAYER)
            .with_font_size(12.5),
        Label::at(
            "lbl-explode",
            format!("Explode: {:.0}%", studio.explode * 100.0),
            Vec3::new(365.0, -271.0, 0.0),
        )
        .in_hud_layer(HUD_LAYER)
        .with_font_size(11.5)
        .with_color(Color::srgb(0.76, 0.84, 0.96)),
        Label::at(
            "lbl-status",
            format!(
                "Pieces: {}   |   Holes: {}   |   Drag A, B, or rotate knob   |   Z / Y Undo",
                result.len(),
                holes
            ),
            Vec3::new(0.0, -242.0, 0.0),
        )
        .in_hud_layer(HUD_LAYER)
        .with_font_size(12.0)
        .with_color(Color::srgb(0.68, 0.76, 0.88)),
    ];

    for (_, id, title, _) in OPS {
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
    mut model: ResMut<DragModel<BooleanStudio>>,
    mut history: ResMut<DragHistory<BooleanStudio>>,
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

fn scene_pt(xy: Vec2) -> Point {
    through_camera::<SceneCamera>(move |_| Some(xy.extend(0.0)))
}

fn hud_pt(xy: Vec2) -> Point {
    through_camera::<HudOverlayCamera>(move |_| Some(xy.extend(0.0)))
}

fn scripted_tour() -> Tour {
    Tour::new()
        .wait(0.2)
        // 1. Slide B across A in Union mode.
        .drag(
            node::<BooleanStudio, SceneCamera>("grab-b"),
            [scene_pt(Vec2::new(-58.0, 35.0))],
        )
        .wait(0.2)
        // 2. Switch to Subtract to carve a clean interior hole, then sweep B toward A's rim.
        .click(node::<BooleanStudio, HudOverlayCamera>("op-subtract"))
        .wait(0.3)
        .drag(
            node::<BooleanStudio, SceneCamera>("grab-b"),
            [scene_pt(Vec2::new(56.0, 52.0)), scene_pt(Vec2::new(-64.0, 35.0))],
        )
        .wait(0.2)
        // 3. Preview Xor with interior hole, then shift B half-out for balanced Divide.
        .click(node::<BooleanStudio, HudOverlayCamera>("op-xor"))
        .wait(0.25)
        .drag(
            node::<BooleanStudio, SceneCamera>("grab-b"),
            [scene_pt(Vec2::new(38.0, 35.0))],
        )
        // 4. Switch to Divide, pull Explode open, then rotate B live while exploded.
        .click(node::<BooleanStudio, HudOverlayCamera>("op-divide"))
        .wait(0.15)
        .drag(
            node::<BooleanStudio, HudOverlayCamera>("explode-slider-thumb"),
            [hud_pt(Vec2::new(430.0, -296.0))],
        )
        .wait(0.15)
        .drag(
            node::<BooleanStudio, SceneCamera>("rot-b"),
            [scene_pt(Vec2::new(38.0, 145.0 + FRAC_PI_2))],
        )
        .wait(0.35)
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("path_boolean_studio"))
        .insert_resource(ClearColor(Color::srgb(0.055, 0.068, 0.105)))
        .add_plugins(
            DraggablePlugin::new(BooleanStudio::initial(), view).with_rendering(Rendering::Flat),
        )
        .add_plugins(
            HudPlugin::<BooleanStudio>::new(VIEWPORT_HEIGHT)
                .with_overlay_camera(HUD_LAYER, 1)
                .camera::<SceneCamera>(),
        )
        .add_plugins(DragHistoryPlugin::<BooleanStudio>::new(64))
        .insert_resource(LabelsResource::<BooleanStudio>::new(labels, LABEL_LAYER))
        .add_plugins(LabelPlugin::<BooleanStudio>::default())
        .add_plugins(TourPlugin::new(scripted_tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_path_boolean_studio.gif")
                .with_title("path_boolean_studio")
                .with_description("Interactive 2D Bezier Union, Intersect, Subtract, Xor & Divide")
                .animation(600),
        )
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_cameras_2d(&mut commands, VIEWPORT_HEIGHT);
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
    fn divide_conserves_union_area_and_produces_disjoint_pieces() {
        let mut studio = BooleanStudio::initial();
        studio.op = BoolOp::Union;
        let (_, _, union_polys) = compute_boolean(&studio);
        let union_area: f32 = union_polys.iter().map(Polygon2d::area).sum();

        studio.op = BoolOp::Divide;
        let (_, _, divide_polys) = compute_boolean(&studio);
        assert!(divide_polys.len() >= 3, "overlapping A and B divide into >= 3 pieces");
        let divide_area: f32 = divide_polys.iter().map(Polygon2d::area).sum();
        assert!(
            (divide_area - union_area).abs() / union_area < 0.01,
            "divide area {divide_area} should match union area {union_area}"
        );

        for (i, piece) in divide_polys.iter().enumerate() {
            let probe = interior_sample(piece, polygon_centroid(piece));
            for (j, other) in divide_polys.iter().enumerate() {
                if i != j {
                    assert!(
                        !polys_contain(std::slice::from_ref(other), probe),
                        "divide pieces {i} and {j} must have disjoint interiors"
                    );
                }
            }
        }
    }

    #[test]
    fn subtract_interior_clip_carves_hole_and_cancel_restores_state() {
        let mut studio = BooleanStudio::initial();
        studio.op = BoolOp::Subtract;
        // Center a smaller clip well inside A by placing B at A's center.
        studio.pos_b = studio.pos_a;
        let path_a = bezier_blossom(studio.pos_a, 148.0);
        let small_clip = bezier_lens(studio.pos_a, 46.0, 34.0, 0.0);
        let holed = boolean_paths(&path_a, &small_clip, BoolOp::Subtract, FillRule::NonZero, 1.0)
            .expect("subtract interior clip");
        assert_eq!(holed.len(), 1);
        assert_eq!(holed[0].holes.len(), 1);

        let mut model = DragModel::new(BooleanStudio::initial(), view);
        model.set_transition_duration(0.0);
        let saved = model.state().clone();

        assert!(model.begin_drag("grab-b", saved.pos_b.extend(1.05)));
        assert!(model.update_drag(Vec2::new(20.0, 80.0).extend(1.05)));
        assert!(model.cancel_drag());
        assert_eq!(model.state(), &saved);
    }

    #[test]
    fn hud_pills_and_explode_slider_commit_and_undo_atomically() {
        let mut model = DragModel::new(BooleanStudio::initial(), view);
        model.set_transition_duration(0.0);
        let mut history = DragHistory::new(16);

        let divide_pos = model.view().world_position("op-divide").expect("divide pill");
        assert!(model.begin_drag("op-divide", divide_pos));
        assert!(model.update_drag(divide_pos));
        let (_, committed) = model.commit_drag().expect("commit divide click");
        history.record_events(&mut model);
        assert_eq!(committed.op, BoolOp::Divide);

        let thumb = model
            .view()
            .world_position("explode-slider-thumb")
            .expect("explode thumb");
        assert!(model.begin_drag("explode-slider-thumb", thumb));
        assert!(model.update_drag(thumb + Vec3::X * 140.0));
        let (_, after_slide) = model.commit_drag().expect("commit explode slide");
        history.record_events(&mut model);
        assert!(after_slide.explode > 0.25 && after_slide.explode <= 0.65);

        assert!(history.undo(&mut model));
        assert_eq!(model.state().explode, 0.0);
        assert!(history.undo(&mut model));
        assert_eq!(model.state().op, BoolOp::Union);
    }
}
