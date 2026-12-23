//! Interactive 2D stroke expansion and polygon offsetting lab built on `bevy_gradmesh` `path-ops`.
//!
//! Left stage: drag the 4 control handles of a curved corner path (`p0`, Bezier `ctrl`, `corner`,
//! and `p2`) while adjusting `Width`, `Cap` (`Butt`, `Round`, `Square`), and `Join` (`Bevel`,
//! `Miter`, `Round`) with `expand_stroke`.
//!
//! Right stage: scrub `Offset` negative or positive with `offset_polygons`, and drag the dumbbell's
//! gold `Waist` handle to watch inward deflation pinch cleanly into two islands and re-bridge.
//!
//! Run with `cargo run --example stroke_and_offset_lab --features shapes-2d`.

use bevy::prelude::*;
use bevy_composable_dragging::hud::{
    DEFAULT_LAYER as HUD_LAYER, HudHost, HudOverlayCamera, HudPlugin, Screen,
};
use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};
use bevy_composable_dragging::ops::{Lens, across_plane, along_axis};
use bevy_composable_dragging::widgets::{WidgetStyle, pill_button, slider, wire};
use bevy_composable_dragging::{
    DragHistory, DragHistoryPlugin, DragModel, DragSpace, DraggablePlugin, Rendering, SdfShape,
    View, ViewNode,
};
use bevy_gradmesh::path_ops::{
    LineCap, LineJoin, OffsetOptions, Path2d, Polygon2d, StrokeOptions, expand_stroke,
    offset_polygons,
};
use bevy_gradmesh::{ShapeDetail, Style};

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Point, Tour, TourPlugin, node, through_camera};

const VIEWPORT_HEIGHT: f32 = 720.0;
const LABEL_LAYER: usize = 3;
const LEFT_CENTER: Vec2 = Vec2::new(-295.0, 26.0);
const RIGHT_CENTER: Vec2 = Vec2::new(295.0, 26.0);
const LEFT_MIN: Vec2 = Vec2::new(-525.0, -170.0);
const LEFT_MAX: Vec2 = Vec2::new(-65.0, 220.0);
const WAIST_MIN: f32 = 16.0;
const WAIST_MAX: f32 = 66.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JoinChoice {
    Bevel,
    Miter,
    Round,
}

impl JoinChoice {
    fn to_line_join(self) -> LineJoin {
        match self {
            Self::Bevel => LineJoin::Bevel,
            Self::Miter => LineJoin::Miter(5.0),
            Self::Round => LineJoin::Round,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct LabState {
    screen: Screen,
    p0: Vec2,
    ctrl: Vec2,
    corner: Vec2,
    p2: Vec2,
    stroke_width: f32,
    cap: LineCap,
    join: JoinChoice,
    waist_half: f32,
    offset: f32,
}

impl LabState {
    fn initial() -> Self {
        Self {
            screen: Screen::default(),
            p0: LEFT_CENTER + Vec2::new(-165.0, -70.0),
            ctrl: LEFT_CENTER + Vec2::new(-95.0, 125.0),
            corner: LEFT_CENTER + Vec2::new(25.0, 55.0),
            p2: LEFT_CENTER + Vec2::new(160.0, -75.0),
            stroke_width: 24.0,
            cap: LineCap::Butt,
            join: JoinChoice::Bevel,
            waist_half: 22.0,
            offset: 16.0,
        }
    }

    fn stroke_path(&self) -> Path2d {
        let mut path = Path2d::new();
        path.move_to(self.p0)
            .quad_to(self.ctrl, self.corner)
            .line_to(self.p2);
        path
    }

    fn expand_curve(&self) -> Vec<Polygon2d> {
        expand_stroke(
            &self.stroke_path(),
            StrokeOptions::new(self.stroke_width)
                .with_caps(self.cap)
                .with_join(self.join.to_line_join())
                .with_tolerance(0.8),
        )
        .unwrap_or_default()
    }

    fn dumbbell(&self) -> Polygon2d {
        let w = self.waist_half;
        let pts = [
            Vec2::new(-168.0, -78.0),
            Vec2::new(-54.0, -78.0),
            Vec2::new(-32.0, -w),
            Vec2::new(32.0, -w),
            Vec2::new(54.0, -78.0),
            Vec2::new(168.0, -78.0),
            Vec2::new(168.0, 78.0),
            Vec2::new(54.0, 78.0),
            Vec2::new(32.0, w),
            Vec2::new(-32.0, w),
            Vec2::new(-54.0, 78.0),
            Vec2::new(-168.0, 78.0),
        ]
        .into_iter()
        .map(|p| RIGHT_CENTER + p)
        .collect();
        Polygon2d::new(pts)
    }

    fn offset_result(&self) -> Vec<Polygon2d> {
        let base = [self.dumbbell()];
        offset_polygons(
            &base,
            self.offset,
            OffsetOptions::new(self.join.to_line_join()).with_tolerance(0.8),
        )
        .unwrap_or_default()
    }
}

impl HudHost for LabState {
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

fn grad_style(c0: Color, c1: Color) -> Style {
    Style::dual_directional(c0, c1, Vec3::new(0.45, 0.89, 0.0).normalize())
}

fn push_stage_cards(view: &mut View<LabState>) {
    let card = SdfShape::rect(Vec2::new(556.0, 476.0))
        .with_corner_radius(20.0)
        .with_color(Color::srgba(0.085, 0.105, 0.16, 0.96))
        .with_border(1.5, Color::srgba(0.32, 0.42, 0.60, 0.42));
    view.push(
        ViewNode::sdf("card-left", card.clone())
            .at_xy(LEFT_CENTER)
            .with_z(0.0)
            .pickable(false)
            .casts_shadow(false),
    );
    view.push(
        ViewNode::sdf("card-right", card)
            .at_xy(RIGHT_CENTER)
            .with_z(0.0)
            .pickable(false)
            .casts_shadow(false),
    );
}

type PointSetter = fn(&LabState, Vec2) -> LabState;

fn push_stroke_stage(view: &mut View<LabState>, lab: &LabState) {
    let ribbon_style = grad_style(Color::srgb(0.12, 0.64, 0.66), Color::srgb(0.45, 0.96, 0.80));
    for (idx, poly) in lab.expand_curve().into_iter().enumerate() {
        view.push(
            ViewNode::grad(format!("stroke-{idx}"), poly.to_shape(ShapeDetail::Low))
                .with_z(0.35 + idx as f32 * 0.01)
                .with_style(ribbon_style.clone())
                .pickable(false)
                .casts_shadow(false),
        );
    }

    // Subtle control levers connecting p0 -> ctrl -> corner -> p2.
    let lever_color = Color::srgba(0.75, 0.84, 0.98, 0.35);
    for (id, a, b) in [
        ("lever-0", lab.p0, lab.ctrl),
        ("lever-1", lab.ctrl, lab.corner),
        ("lever-2", lab.corner, lab.p2),
    ] {
        for n in wire(id, a, b)
            .with_thickness(1.8)
            .with_color(lever_color)
            .on_layer(0)
            .at_depth(0.55)
            .build()
        {
            view.push(n);
        }
    }

    let handles: [(&str, Vec2, Color, PointSetter); 4] = [
        ("pt-p0", lab.p0, Color::srgb(0.35, 0.85, 1.0), |s, p| LabState { p0: p, ..s.clone() }),
        ("pt-ctrl", lab.ctrl, Color::srgb(0.98, 0.74, 0.28), |s, p| {
            LabState { ctrl: p, ..s.clone() }
        }),
        ("pt-corner", lab.corner, Color::srgb(0.96, 0.40, 0.56), |s, p| LabState {
            corner: p,
            ..s.clone()
        }),
        ("pt-p2", lab.p2, Color::srgb(0.35, 0.85, 1.0), |s, p| LabState { p2: p, ..s.clone() }),
    ];

    for (id, pos, accent, setter) in handles {
        let mat = SdfShape::ellipse(Vec2::splat(22.0))
            .with_color(Color::srgb(0.95, 0.97, 1.0))
            .with_border(2.8, accent);
        view.push(
            ViewNode::sdf(id, mat)
                .at_xy(pos)
                .with_z(0.9)
                .casts_shadow(false)
                .draggable_in(DragSpace::world_plane(0.9), move || {
                    across_plane(move |s: &LabState, d| {
                        let base = match id {
                            "pt-p0" => s.p0,
                            "pt-ctrl" => s.ctrl,
                            "pt-corner" => s.corner,
                            _ => s.p2,
                        };
                        setter(s, (base + d.truncate()).clamp(LEFT_MIN, LEFT_MAX))
                    })
                    .into()
                }),
        );
    }
}

fn push_offset_stage(view: &mut View<LabState>, lab: &LabState) {
    let base = lab.dumbbell();
    let offset_polys = lab.offset_result();
    let base_style = grad_style(Color::srgb(0.17, 0.21, 0.29), Color::srgb(0.25, 0.30, 0.40));
    let inflate_style = grad_style(Color::srgb(0.18, 0.46, 0.94), Color::srgb(0.38, 0.86, 0.96));
    let deflate_style = grad_style(Color::srgb(0.94, 0.54, 0.14), Color::srgb(1.0, 0.90, 0.38));

    let (base_z, offset_z, offset_style) = if lab.offset >= 0.0 {
        (0.35, 0.20, inflate_style)
    } else {
        (0.20, 0.35, deflate_style)
    };

    view.push(
        ViewNode::grad("dumbbell-base", base.to_shape(ShapeDetail::Low))
            .with_z(base_z)
            .with_style(base_style)
            .pickable(false)
            .casts_shadow(false),
    );
    for (idx, poly) in offset_polys.into_iter().enumerate() {
        view.push(
            ViewNode::grad(format!("offset-{idx}"), poly.to_shape(ShapeDetail::Low))
                .with_z(offset_z + idx as f32 * 0.01)
                .with_style(offset_style.clone())
                .pickable(false)
                .casts_shadow(false),
        );
    }

    // Draggable waist handle along vertical Y axis controlling neck thickness.
    let waist_pos = RIGHT_CENTER + Vec2::new(0.0, lab.waist_half);
    let mirror_pos = RIGHT_CENTER + Vec2::new(0.0, -lab.waist_half);
    for n in wire("waist-guide", mirror_pos, waist_pos)
        .with_thickness(2.0)
        .with_color(Color::srgba(1.0, 0.86, 0.40, 0.45))
        .on_layer(0)
        .at_depth(0.55)
        .build()
    {
        view.push(n);
    }

    let waist_mat = SdfShape::ellipse(Vec2::splat(24.0))
        .with_color(Color::srgb(1.0, 0.95, 0.78))
        .with_border(2.8, Color::srgb(0.96, 0.64, 0.16));
    view.push(
        ViewNode::sdf("waist-handle", waist_mat)
            .at_xy(waist_pos)
            .with_z(0.9)
            .casts_shadow(false)
            .draggable_in(DragSpace::axis(waist_pos.extend(0.9), Dir3::Y), || {
                along_axis(|s: &LabState, dy| LabState {
                    waist_half: (s.waist_half + dy).clamp(WAIST_MIN, WAIST_MAX),
                    ..s.clone()
                })
                .into()
            }),
    );
}

fn push_hud(view: &mut View<LabState>, lab: &LabState) {
    let bar = SdfShape::rect(Vec2::new(1152.0, 78.0))
        .with_corner_radius(20.0)
        .with_color(Color::srgba(0.09, 0.11, 0.17, 0.94))
        .with_border(1.5, Color::srgba(0.40, 0.52, 0.72, 0.45));
    view.push(
        ViewNode::sdf("hud-bar", bar)
            .at_xy(Vec2::new(0.0, -292.0))
            .with_z(0.0)
            .on_layer(HUD_LAYER)
            .pickable(false)
            .casts_shadow(false),
    );

    let style = WidgetStyle::default().on_layer(HUD_LAYER).with_overshoot(0.05);

    slider(
        "width-slider",
        Vec2::new(-465.0, -300.0),
        165.0,
        (10.0, 44.0),
        Lens::new(
            |s: &LabState| s.stroke_width,
            |s: &LabState, stroke_width| LabState {
                stroke_width,
                ..s.clone()
            },
        ),
    )
    .with_style(style.with_accent(Color::srgb(0.20, 0.80, 0.76)))
    .push_into(lab, view);

    let caps = [
        (LineCap::Butt, "cap-butt", -312.0),
        (LineCap::Round, "cap-round", -240.0),
        (LineCap::Square, "cap-square", -168.0),
    ];
    for (cap, id, x) in caps {
        pill_button(
            id,
            Vec2::new(x, -300.0),
            Vec2::new(66.0, 32.0),
            lab.cap == cap,
            LabState { cap, ..lab.clone() },
        )
        .with_style(style.with_accent(Color::srgb(0.24, 0.70, 0.94)))
        .push_into(view);
    }

    let joins = [
        (JoinChoice::Bevel, "join-bevel", -68.0),
        (JoinChoice::Miter, "join-miter", 4.0),
        (JoinChoice::Round, "join-round", 76.0),
    ];
    for (join, id, x) in joins {
        pill_button(
            id,
            Vec2::new(x, -300.0),
            Vec2::new(66.0, 32.0),
            lab.join == join,
            LabState { join, ..lab.clone() },
        )
        .with_style(style.with_accent(Color::srgb(0.92, 0.42, 0.56)))
        .push_into(view);
    }

    slider(
        "offset-slider",
        Vec2::new(355.0, -300.0),
        340.0,
        (-34.0, 34.0),
        Lens::new(
            |s: &LabState| s.offset,
            |s: &LabState, offset| LabState { offset, ..s.clone() },
        ),
    )
    .with_style(style.with_accent(Color::srgb(0.96, 0.64, 0.16)))
    .push_into(lab, view);
}

fn view(lab: &LabState) -> View<LabState> {
    let mut view = View::new();
    push_stage_cards(&mut view);
    push_stroke_stage(&mut view, lab);
    push_offset_stage(&mut view, lab);
    push_hud(&mut view, lab);
    view
}

fn labels(lab: &LabState, _view: &View<LabState>) -> Vec<Label> {
    let islands = lab.offset_result().len();
    let offset_note = match islands {
        0 => "Offset: vanished".to_string(),
        1 => format!("Offset: {:+.0} px  |  1 contour", lab.offset),
        n => format!("Offset: {:+.0} px  |  {n} pinched islands", lab.offset),
    };

    vec![
        Label::at("lbl-stage-l", "EXPAND STROKE (drag handles)", Vec3::new(LEFT_CENTER.x, 236.0, 0.0))
            .with_font_size(13.0)
            .with_color(Color::srgb(0.72, 0.88, 0.94)),
        Label::at("lbl-stage-r", "OFFSET POLYGONS (drag gold waist)", Vec3::new(RIGHT_CENTER.x, 236.0, 0.0))
            .with_font_size(13.0)
            .with_color(Color::srgb(0.96, 0.84, 0.58)),
        Label::at("lbl-islands", offset_note, Vec3::new(RIGHT_CENTER.x, -182.0, 0.0))
            .with_font_size(12.5)
            .with_color(Color::srgb(0.84, 0.88, 0.96)),
        Label::at(
            "lbl-width",
            format!("Stroke Width: {:.0} px", lab.stroke_width),
            Vec3::new(-465.0, -270.0, 0.0),
        )
        .in_hud_layer(HUD_LAYER)
        .with_font_size(11.5)
        .with_color(Color::srgb(0.74, 0.84, 0.95)),
        Label::at("lbl-caps", "Caps", Vec3::new(-240.0, -270.0, 0.0))
            .in_hud_layer(HUD_LAYER)
            .with_font_size(11.5)
            .with_color(Color::srgb(0.74, 0.84, 0.95)),
        Label::at("lbl-joins", "Joins", Vec3::new(4.0, -270.0, 0.0))
            .in_hud_layer(HUD_LAYER)
            .with_font_size(11.5)
            .with_color(Color::srgb(0.74, 0.84, 0.95)),
        Label::at(
            "lbl-offset",
            format!("Offset Delta: {:+.0} px (negative pinches off)", lab.offset),
            Vec3::new(355.0, -270.0, 0.0),
        )
        .in_hud_layer(HUD_LAYER)
        .with_font_size(11.5)
        .with_color(Color::srgb(0.95, 0.82, 0.56)),
        Label::new("lbl-cb", "Butt", "cap-butt").in_hud_layer(HUD_LAYER).with_font_size(12.0),
        Label::new("lbl-cr", "Round", "cap-round").in_hud_layer(HUD_LAYER).with_font_size(12.0),
        Label::new("lbl-cs", "Square", "cap-square").in_hud_layer(HUD_LAYER).with_font_size(12.0),
        Label::new("lbl-jb", "Bevel", "join-bevel").in_hud_layer(HUD_LAYER).with_font_size(12.0),
        Label::new("lbl-jm", "Miter", "join-miter").in_hud_layer(HUD_LAYER).with_font_size(12.0),
        Label::new("lbl-jr", "Round", "join-round").in_hud_layer(HUD_LAYER).with_font_size(12.0),
    ]
}

fn handle_undo_redo(
    keys: Res<ButtonInput<KeyCode>>,
    mut model: ResMut<DragModel<LabState>>,
    mut history: ResMut<DragHistory<LabState>>,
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
        // 1. Pull the corner apex higher to create a sharp bend.
        .drag(
            node::<LabState, SceneCamera>("pt-corner"),
            [scene_pt(LEFT_CENTER + Vec2::new(15.0, 145.0))],
        )
        .wait(0.15)
        // 2. Switch join Bevel -> Miter -> Round and cap Butt -> Round.
        .click(node::<LabState, HudOverlayCamera>("join-miter"))
        .wait(0.25)
        .click(node::<LabState, HudOverlayCamera>("join-round"))
        .wait(0.2)
        .click(node::<LabState, HudOverlayCamera>("cap-round"))
        .wait(0.15)
        // 3. Widen the stroke live.
        .drag(
            node::<LabState, HudOverlayCamera>("width-slider-thumb"),
            [hud_pt(Vec2::new(-405.0, -300.0))],
        )
        .wait(0.2)
        // 4. Scrub Offset negative so the dumbbell cleanly pinches off into 2 islands.
        .drag(
            node::<LabState, HudOverlayCamera>("offset-slider-thumb"),
            [hud_pt(Vec2::new(220.0, -300.0))],
        )
        .wait(0.25)
        // 5. Pull the gold waist handle upward to widen the neck and re-bridge into 1 island.
        .drag(
            node::<LabState, SceneCamera>("waist-handle"),
            [scene_pt(RIGHT_CENTER + Vec2::new(0.0, 52.0))],
        )
        .wait(0.35)
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("stroke_and_offset_lab"))
        .insert_resource(ClearColor(Color::srgb(0.055, 0.068, 0.105)))
        .add_plugins(
            DraggablePlugin::new(LabState::initial(), view).with_rendering(Rendering::Flat),
        )
        .add_plugins(
            HudPlugin::<LabState>::new(VIEWPORT_HEIGHT)
                .with_overlay_camera(HUD_LAYER, 1)
                .camera::<SceneCamera>(),
        )
        .add_plugins(DragHistoryPlugin::<LabState>::new(64))
        .insert_resource(LabelsResource::<LabState>::new(labels, LABEL_LAYER))
        .add_plugins(LabelPlugin::<LabState>::default())
        .add_plugins(TourPlugin::new(scripted_tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_stroke_and_offset_lab.gif")
                .with_title("stroke_and_offset_lab")
                .with_description("Interactive Bezier expand_stroke caps/joins and offset_polygons pinch-off")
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
    fn expand_stroke_area_grows_with_width_and_caps() {
        let mut lab = LabState::initial();
        lab.stroke_width = 14.0;
        lab.cap = LineCap::Butt;
        let narrow_butt: f32 = lab.expand_curve().iter().map(Polygon2d::area).sum();

        lab.cap = LineCap::Round;
        let narrow_round: f32 = lab.expand_curve().iter().map(Polygon2d::area).sum();

        lab.cap = LineCap::Square;
        let narrow_square: f32 = lab.expand_curve().iter().map(Polygon2d::area).sum();

        lab.stroke_width = 36.0;
        lab.cap = LineCap::Butt;
        let wide_butt: f32 = lab.expand_curve().iter().map(Polygon2d::area).sum();

        assert!(narrow_round > narrow_butt);
        assert!(narrow_square > narrow_round);
        assert!(wide_butt > narrow_butt * 2.0);
    }

    #[test]
    fn dumbbell_deflation_pinches_into_two_islands_and_over_deflation_vanishes_cleanly() {
        let mut lab = LabState::initial();
        lab.waist_half = 20.0;

        lab.offset = 0.0;
        assert_eq!(lab.offset_result().len(), 1);

        lab.offset = -26.0;
        assert_eq!(
            lab.offset_result().len(),
            2,
            "deflating past waist half-height must pinch cleanly into 2 islands"
        );

        lab.waist_half = 52.0;
        assert_eq!(
            lab.offset_result().len(),
            1,
            "widening waist past |offset| must bridge back into 1 island"
        );

        lab.offset = -120.0;
        assert!(
            lab.offset_result().is_empty(),
            "deflating past lobe inradius returns an empty contour list cleanly"
        );
    }

    #[test]
    fn dragging_handles_and_waist_clamps_and_cancels_cleanly() {
        let mut model = DragModel::new(LabState::initial(), view);
        model.set_transition_duration(0.0);

        let waist = model.view().world_position("waist-handle").expect("waist handle");
        assert!(model.begin_drag("waist-handle", waist));
        assert!(model.update_drag(waist + Vec3::Y * 200.0));
        let (_, committed) = model.commit_drag().expect("commit waist drag");
        assert!((committed.waist_half - WAIST_MAX).abs() < 1e-3);

        let saved = model.state().clone();
        let corner = model.view().world_position("pt-corner").expect("corner handle");
        assert!(model.begin_drag("pt-corner", corner));
        assert!(model.update_drag(corner + Vec3::new(40.0, 60.0, 0.0)));
        assert!(model.cancel_drag());
        assert_eq!(model.state(), &saved);
    }
}
