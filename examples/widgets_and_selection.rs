//! Interactive 2D node-graph & parameter studio showcasing the new 0.3.16 APIs together:
//!
//! - **2D SDF Widgets (`widgets`)**: `slider`, `range_slider` (with draggable width-conserving
//!   span), `xy_pad`, `pill_button`, and curved `wire` with directional SDF arrowheads.
//! - **Automatic HUD overlay camera (`HudPlugin::with_overlay_camera`)** + **2D HUD-layer labels
//!   (`LabelSpace::HudLayer`)** sharing one `LabelPlugin` with scene-layer labels.
//! - **Multi-selection (`Selection`, `ops::marquee_select`, `ops::toggle_or_drag`)** +
//!   **group drag (`ops::group_translate`)** with optional grid snap.
//! - **Typed-port DAG wiring (`ops::wire_port`, `ops::would_create_cycle`)**: cyan `Float` ports
//!   magnetically snap to compatible acyclic targets, highlight valid ports live, and reject
//!   cycles or incompatible magenta `Color` ports.
//! - **Opt-in undo/redo (`DragHistoryPlugin`)**: press `Z` / `Shift+Z` (or `Y`) to undo/redo whole
//!   drags cleanly.
//!
//! Run with `cargo run --example widgets_and_selection --features shapes-2d`.

use bevy::prelude::*;
use bevy_composable_dragging::hud::{
    DEFAULT_LAYER as HUD_LAYER, HudHost, HudOverlayCamera, HudPlugin, Screen,
};
use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};
use bevy_composable_dragging::ops::{
    Lens, MarqueeOptions, Selection, Snap, WireTarget, group_translate, marquee_select_with,
    toggle_or_drag, wire_port, would_create_cycle,
};
use bevy_composable_dragging::widgets::{
    WidgetStyle, pill_button, range_slider, slider, wire, xy_pad,
};
use bevy_composable_dragging::{
    DragHistory, DragHistoryPlugin, DragModel, DragSpace, DraggablePlugin, Rendering, SdfShape,
    View, ViewNode,
};

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Tour, TourPlugin, node, through_camera};

const HUD_HEIGHT: f32 = 720.0;
const LABEL_LAYER: usize = 3;
const CARD_BASE_SIZE: Vec2 = Vec2::new(136.0, 56.0);
const PORT_RADIUS: f32 = 9.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PortType {
    Float,
    Color,
}

impl PortType {
    fn color(self) -> Color {
        match self {
            Self::Float => Color::srgb(0.24, 0.78, 0.96),
            Self::Color => Color::srgb(0.92, 0.36, 0.72),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct GraphNode {
    name: &'static str,
    kind: PortType,
    pos: Vec2,
}

#[derive(Clone, Debug, PartialEq)]
struct Studio {
    screen: Screen,
    nodes: Vec<GraphNode>,
    edges: Vec<(usize, usize)>,
    selected: Selection<usize>,
    scale: f32,
    alpha_band: (f32, f32),
    tint_xy: Vec2,
    snap_grid: bool,
    shift_held: bool,
}

impl Studio {
    fn initial() -> Self {
        Self {
            screen: Screen::default(),
            nodes: vec![
                GraphNode {
                    name: "Input A",
                    kind: PortType::Float,
                    pos: Vec2::new(-90.0, 150.0),
                },
                GraphNode {
                    name: "Gain",
                    kind: PortType::Float,
                    pos: Vec2::new(170.0, 165.0),
                },
                GraphNode {
                    name: "Mix",
                    kind: PortType::Float,
                    pos: Vec2::new(170.0, -35.0),
                },
                GraphNode {
                    name: "Output",
                    kind: PortType::Float,
                    pos: Vec2::new(430.0, 65.0),
                },
                GraphNode {
                    name: "Palette",
                    kind: PortType::Color,
                    pos: Vec2::new(-90.0, -145.0),
                },
            ],
            edges: vec![(0, 1), (1, 3), (2, 3)],
            selected: Selection::new(),
            scale: 1.0,
            alpha_band: (0.45, 0.92),
            tint_xy: Vec2::new(0.25, 0.15),
            snap_grid: false,
            shift_held: false,
        }
    }

    fn card_size(&self) -> Vec2 {
        CARD_BASE_SIZE * self.scale
    }

    fn in_port_pos(&self, idx: usize) -> Vec2 {
        self.nodes[idx].pos - Vec2::X * (self.card_size().x * 0.5)
    }

    fn out_port_pos(&self, idx: usize) -> Vec2 {
        self.nodes[idx].pos + Vec2::X * (self.card_size().x * 0.5)
    }

    fn card_accent(&self, kind: PortType) -> Color {
        let base = kind.color().to_srgba();
        let warm = self.tint_xy.x * 0.14;
        let lift = self.tint_xy.y * 0.12;
        Color::srgba(
            (base.red + warm + lift).clamp(0.12, 0.98),
            (base.green + lift * 0.5).clamp(0.12, 0.98),
            (base.blue - warm + lift).clamp(0.12, 0.98),
            self.alpha_band.1,
        )
    }
}

impl HudHost for Studio {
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

fn view(studio: &Studio) -> View<Studio> {
    let mut view = View::new();
    let card_size = studio.card_size();
    let hud_style = WidgetStyle::default().on_layer(HUD_LAYER).with_overshoot(0.06);

    // --- Left HUD Inspector Panel (on HUD_LAYER, drawn by HudPlugin::with_overlay_camera) ---
    let panel_x = -465.0;
    let panel_mat = SdfShape::rect(Vec2::new(300.0, 575.0))
        .with_corner_radius(18.0)
        .with_color(Color::srgba(0.10, 0.13, 0.20, 0.94))
        .with_border(1.5, Color::srgba(0.45, 0.58, 0.80, 0.55));
    view.push(
        ViewNode::sdf("hud-panel", panel_mat)
            .at_xy(Vec2::new(panel_x, -25.0))
            .with_z(0.0)
            .on_layer(HUD_LAYER)
            .pickable(false)
            .casts_shadow(false),
    );

    slider(
        "scale-slider",
        Vec2::new(panel_x, 185.0),
        220.0,
        (0.75, 1.35),
        Lens::new(
            |s: &Studio| s.scale,
            |s: &Studio, v| Studio {
                scale: v,
                ..s.clone()
            },
        ),
    )
    .with_style(hud_style)
    .push_into(studio, &mut view);

    range_slider(
        "alpha-range",
        Vec2::new(panel_x, 95.0),
        220.0,
        (0.25, 1.0),
        Lens::new(
            |s: &Studio| s.alpha_band,
            |s: &Studio, v| Studio {
                alpha_band: v,
                ..s.clone()
            },
        ),
    )
    .with_min_gap(0.15)
    .with_style(hud_style.with_accent(Color::srgb(0.30, 0.78, 0.62)))
    .push_into(studio, &mut view);

    xy_pad(
        "tint-pad",
        Vec2::new(panel_x, -50.0),
        Vec2::new(200.0, 145.0),
        (-1.0, 1.0),
        (-1.0, 1.0),
        Lens::new(
            |s: &Studio| s.tint_xy,
            |s: &Studio, v| Studio {
                tint_xy: v,
                ..s.clone()
            },
        ),
    )
    .with_style(hud_style.with_accent(Color::srgb(0.86, 0.52, 0.28)))
    .push_into(studio, &mut view);

    pill_button(
        "btn-snap",
        Vec2::new(panel_x - 62.0, -185.0),
        Vec2::new(112.0, 34.0),
        studio.snap_grid,
        Studio {
            snap_grid: !studio.snap_grid,
            ..studio.clone()
        },
    )
    .with_style(hud_style)
    .push_into(&mut view);

    pill_button(
        "btn-clear",
        Vec2::new(panel_x + 62.0, -185.0),
        Vec2::new(112.0, 34.0),
        !studio.selected.is_empty(),
        Studio {
            selected: Selection::new(),
            ..studio.clone()
        },
    )
    .with_style(hud_style.with_accent(Color::srgb(0.76, 0.34, 0.42)))
    .push_into(&mut view);

    // --- Right 2D Node-Graph Canvas (layer 0) ---
    let canvas_mat = SdfShape::rect(Vec2::new(840.0, 575.0))
        .with_corner_radius(18.0)
        .with_color(Color::srgba(0.09, 0.11, 0.17, 0.96))
        .with_border(1.5, Color::srgba(0.30, 0.40, 0.58, 0.45));
    let shift_marquee = studio.shift_held;
    view.push(
        ViewNode::sdf("canvas", canvas_mat)
            .at_xy(Vec2::new(155.0, -25.0))
            .with_z(-1.0)
            .on_layer(0)
            .casts_shadow(false)
            .draggable_in(DragSpace::world_plane(0.0), move || {
                marquee_select_with(
                    MarqueeOptions::new()
                        .with_fill_color(Color::srgba(0.28, 0.64, 0.98, 0.22))
                        .with_lift(1.6),
                    move |s: &Studio, hits| {
                        let ids = hits
                            .iter()
                            .filter_map(|id| id.strip_prefix("node-")?.parse::<usize>().ok());
                        let selected = if shift_marquee {
                            s.selected.unioned(ids)
                        } else {
                            s.selected.replaced(ids)
                        };
                        Studio {
                            selected,
                            ..s.clone()
                        }
                    },
                )
                .with_filter(|id| id.starts_with("node-"))
                .into()
            }),
    );

    // Existing curved SDF wires with directional arrowheads (layer 0).
    for (edge_idx, &(from_idx, to_idx)) in studio.edges.iter().enumerate() {
        let a = studio.out_port_pos(from_idx);
        let b = studio.in_port_pos(to_idx);
        let bow = ((b.y - a.y).abs() * 0.18 + 26.0).min(70.0);
        let color = studio.card_accent(studio.nodes[from_idx].kind);
        wire(format!("edge-{edge_idx}"), a, b)
            .bowed(bow)
            .with_thickness(3.5)
            .with_color(color)
            .with_arrow(7.5)
            .with_arrow_t(0.56)
            .on_layer(0)
            .at_depth(0.15)
            .push_into(&mut view);
    }

    // Graph node cards + typed input/output ports (layer 0).
    let snap_grid = studio.snap_grid;
    for (idx, node) in studio.nodes.iter().enumerate() {
        let is_selected = studio.selected.contains(&idx);
        let accent = studio.card_accent(node.kind);
        let fill = if is_selected {
            Color::srgba(0.18, 0.26, 0.40, studio.alpha_band.1)
        } else {
            Color::srgba(0.14, 0.18, 0.27, studio.alpha_band.0.max(0.55))
        };
        let border = if is_selected {
            Color::srgb(0.98, 0.82, 0.30)
        } else {
            accent
        };
        let card_mat = SdfShape::rect(card_size)
            .with_corner_radius(12.0)
            .with_shade(0.14)
            .with_color(fill)
            .with_border(if is_selected { 2.6 } else { 1.6 }, border);

        let group_ids = studio.selected.ensure_selected(idx).to_vec();
        let mut translate = group_translate(
            group_ids,
            |s: &Studio, &i| s.nodes.get(i).map(|n| n.pos.extend(0.0)),
            |s: &mut Studio, &i, p| {
                if let Some(n) = s.nodes.get_mut(i) {
                    n.pos = p.truncate().clamp(Vec2::new(-185.0, -255.0), Vec2::new(495.0, 205.0));
                }
            },
        );
        if snap_grid {
            translate = translate.snap(Snap::step(24.0));
        }
        let card_spec = toggle_or_drag(
            studio.shift_held,
            move |s: &Studio| Studio {
                selected: s.selected.toggled(idx),
                ..s.clone()
            },
            translate.into(),
        );
        view.push(
            ViewNode::sdf(format!("node-{idx}"), card_mat)
                .at_xy(node.pos)
                .with_z(0.4)
                .on_layer(0)
                .casts_shadow(false)
                .draggable_in(DragSpace::world_plane(0.0), move || card_spec.clone()),
        );

        // Input port on left edge.
        let in_mat = SdfShape::ellipse(Vec2::splat(PORT_RADIUS * 2.0))
            .with_color(Color::srgb(0.12, 0.16, 0.24))
            .with_border(2.2, accent);
        view.push(
            ViewNode::sdf(format!("in-{idx}"), in_mat)
                .at_xy(studio.in_port_pos(idx))
                .with_z(0.75)
                .on_layer(0)
                .pickable(false)
                .casts_shadow(false),
        );

        // Output port on right edge with `ops::wire_port` + cycle & type filtering.
        let targets: Vec<WireTarget<usize, PortType>> = studio
            .nodes
            .iter()
            .enumerate()
            .map(|(dst, dst_node)| {
                WireTarget::new(dst, dst_node.kind).at_xy(studio.in_port_pos(dst))
            })
            .collect();
        let edges_for_cycle = studio.edges.clone();
        let port_color = accent;
        let wire_spec = wire_port(idx, node.kind, targets, |s: &Studio, &from, &to| {
            let mut next = s.clone();
            if !next.edges.contains(&(from, to)) {
                next.edges.push((from, to));
            }
            next
        })
        .from_position(studio.out_port_pos(idx).extend(0.8))
        .with_snap_radius(36.0)
        .with_compatible(|src, dst| src == dst)
        .reject_if(move |&from, &to| {
            edges_for_cycle.contains(&(from, to))
                || would_create_cycle(from, to, |&n| {
                    edges_for_cycle
                        .iter()
                        .filter_map(move |&(u, v)| (u == n).then_some(v))
                })
        })
        .with_overlay(move |preview| {
            let a = preview.from.truncate();
            let b = preview.tip.truncate();
            let bow = ((b.y - a.y).abs() * 0.18 + 26.0).min(70.0);
            let mut nodes = wire("live-wire", a, b)
                .bowed(bow)
                .with_thickness(4.2)
                .with_color(if preview.snapped.is_some() {
                    Color::srgb(0.98, 0.85, 0.30)
                } else {
                    port_color
                })
                .with_arrow(8.0)
                .with_arrow_t(0.56)
                .on_layer(0)
                .at_depth(1.4)
                .build();
            for (dst_id, pos) in &preview.valid_targets {
                let halo = SdfShape::ellipse(Vec2::splat(PORT_RADIUS * 3.1))
                    .with_rim(2.5)
                    .with_color(Color::srgb(0.98, 0.85, 0.30));
                nodes.push(
                    ViewNode::sdf(format!("valid-target-{dst_id}"), halo)
                        .at_xy(pos.truncate())
                        .with_z(1.3)
                        .on_layer(0)
                        .pickable(false)
                        .casts_shadow(false),
                );
            }
            nodes
        });

        let out_mat = SdfShape::ellipse(Vec2::splat(PORT_RADIUS * 2.0))
            .with_color(accent)
            .with_border(2.0, Color::WHITE);
        view.push(
            ViewNode::sdf(format!("out-{idx}"), out_mat)
                .at_xy(studio.out_port_pos(idx))
                .with_z(0.85)
                .on_layer(0)
                .casts_shadow(false)
                .draggable_in(DragSpace::world_plane(0.0), move || {
                    wire_spec.clone().into()
                }),
        );
    }

    view
}

fn labels(studio: &Studio, _view: &View<Studio>) -> Vec<Label> {
    let mut out = vec![
        // HUD-layer labels (positioned via LabelSpace::HudLayer(HUD_LAYER), crisp pixels!)
        Label::at("lbl-inspector", "INSPECTOR (HUD)", Vec3::new(-465.0, 240.0, 0.0))
            .in_hud_layer(HUD_LAYER)
            .with_font_size(14.0)
            .with_color(Color::srgb(0.75, 0.86, 1.0)),
        Label::at(
            "lbl-scale",
            format!("Card Scale: {:.2}x", studio.scale),
            Vec3::new(-465.0, 212.0, 0.0),
        )
        .in_hud_layer(HUD_LAYER)
        .with_font_size(12.0),
        Label::at(
            "lbl-range",
            format!(
                "Alpha Band: {:.2} .. {:.2}",
                studio.alpha_band.0, studio.alpha_band.1
            ),
            Vec3::new(-465.0, 122.0, 0.0),
        )
        .in_hud_layer(HUD_LAYER)
        .with_font_size(12.0),
        Label::at(
            "lbl-pad",
            format!("Tint XY: ({:+.2}, {:+.2})", studio.tint_xy.x, studio.tint_xy.y),
            Vec3::new(-465.0, 42.0, 0.0),
        )
        .in_hud_layer(HUD_LAYER)
        .with_font_size(12.0),
        Label::new(
            "lbl-snap",
            if studio.snap_grid { "Snap: ON" } else { "Snap: OFF" },
            "btn-snap",
        )
        .in_hud_layer(HUD_LAYER)
        .with_font_size(12.0),
        Label::new("lbl-clear", "Clear Sel", "btn-clear")
            .in_hud_layer(HUD_LAYER)
            .with_font_size(12.0),
        Label::at(
            "lbl-status",
            format!(
                "Selected: {}  |  Wires: {}  |  Z/Y Undo",
                studio.selected.len(),
                studio.edges.len()
            ),
            Vec3::new(-465.0, -245.0, 0.0),
        )
        .in_hud_layer(HUD_LAYER)
        .with_font_size(11.5)
        .with_color(Color::srgb(0.66, 0.74, 0.88)),
    ];

    // Scene-layer node card labels (projected through layer-0 SceneCamera).
    for (idx, node) in studio.nodes.iter().enumerate() {
        let kind_tag = match node.kind {
            PortType::Float => "f32",
            PortType::Color => "rgb",
        };
        out.push(
            Label::new(
                format!("lbl-node-{idx}"),
                format!("{} ({kind_tag})", node.name),
                format!("node-{idx}"),
            )
            .with_font_size(13.0),
        );
    }
    out
}

fn handle_keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    mut model: ResMut<DragModel<Studio>>,
    mut history: ResMut<DragHistory<Studio>>,
) {
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    if model.state().shift_held != shift {
        model.patch_state(|s| s.shift_held = shift);
    }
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

fn scene_pt(xy: Vec2) -> common::tour::Point {
    through_camera::<SceneCamera>(move |_| Some(xy.extend(0.0)))
}

fn hud_pt(xy: Vec2) -> common::tour::Point {
    through_camera::<HudOverlayCamera>(move |_| Some(xy.extend(0.0)))
}

fn scripted_tour() -> Tour {
    Tour::new()
        .wait(0.2)
        // 1. Marquee-select Input A and Gain together.
        .drag(
            scene_pt(Vec2::new(-185.0, 225.0)),
            [scene_pt(Vec2::new(265.0, 85.0))],
        )
        .wait(0.2)
        // 2. Group-translate both selected cards downward together.
        .drag(
            node::<Studio, SceneCamera>("node-0"),
            [scene_pt(Vec2::new(-55.0, 95.0))],
        )
        .wait(0.2)
        // 3. Wire Input A's Float output to Mix's Float input (magnetic snap + valid port halos).
        .drag(
            node::<Studio, SceneCamera>("out-0"),
            [node::<Studio, SceneCamera>("in-2")],
        )
        .wait(0.2)
        // 4. Drag the HUD scale slider right.
        .drag(
            node::<Studio, HudOverlayCamera>("scale-slider-thumb"),
            [hud_pt(Vec2::new(-410.0, 185.0))],
        )
        .wait(0.35)
}

fn spawn_scene_camera(mut commands: Commands) {
    common::spawn_cameras_2d(&mut commands, HUD_HEIGHT);
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("widgets_and_selection"))
        .insert_resource(ClearColor(Color::srgb(0.06, 0.08, 0.13)))
        .add_plugins(
            DraggablePlugin::new(Studio::initial(), view).with_rendering(Rendering::Flat),
        )
        .add_plugins(
            HudPlugin::<Studio>::new(HUD_HEIGHT)
                .with_overlay_camera(HUD_LAYER, 1)
                .camera::<SceneCamera>(),
        )
        .add_plugins(DragHistoryPlugin::<Studio>::new(64))
        .insert_resource(LabelsResource::<Studio>::new(labels, LABEL_LAYER))
        .add_plugins(LabelPlugin::<Studio>::default())
        .add_plugins(TourPlugin::new(scripted_tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_widgets_and_selection.gif")
                .with_title("widgets_and_selection")
                .with_description("2D SDF widgets, marquee selection, group drag & typed port wiring")
                .animation(600),
        )
        .add_systems(Startup, spawn_scene_camera)
        .add_systems(Update, handle_keyboard);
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
    fn studio_supports_marquee_group_drag_typed_wiring_widgets_and_history() {
        let mut model = DragModel::new(Studio::initial(), view);
        model.set_transition_duration(0.0);
        let mut history = DragHistory::new(32);

        // 1. Marquee select nodes 0 and 1.
        assert!(model.begin_drag("canvas", Vec3::new(-190.0, 220.0, 0.0)));
        assert!(model.update_drag(Vec3::new(260.0, 90.0, 0.0)));
        assert!(model.commit_drag().is_some());
        history.record_events(&mut model);
        assert_eq!(model.state().selected, Selection::from_items([0, 1]));

        // 2. Group drag moves both nodes 0 and 1 by (+30, -20) while node 2 stays fixed.
        let p0 = model.state().nodes[0].pos;
        let p1 = model.state().nodes[1].pos;
        let p2 = model.state().nodes[2].pos;
        assert!(model.begin_drag("node-0", p0.extend(0.0)));
        assert!(model.update_drag((p0 + Vec2::new(30.0, -20.0)).extend(0.0)));
        assert!(model.commit_drag().is_some());
        history.record_events(&mut model);
        assert!(model.state().nodes[0].pos.distance(p0 + Vec2::new(30.0, -20.0)) < 1e-3);
        assert!(model.state().nodes[1].pos.distance(p1 + Vec2::new(30.0, -20.0)) < 1e-3);
        assert!(model.state().nodes[2].pos.distance(p2) < 1e-3);

        // 3. Port wiring rejects cycles (`out-3` -> `in-0` closes 0->1->3->0) and incompatible types (`out-0` -> `in-4`).
        let out3 = model.state().out_port_pos(3);
        let in0 = model.state().in_port_pos(0);
        assert!(model.begin_drag("out-3", out3.extend(0.0)));
        assert!(model.update_drag(in0.extend(0.0)));
        assert!(model.commit_drag().is_some());
        assert!(!model.state().edges.contains(&(3, 0)));

        let out0 = model.state().out_port_pos(0);
        let in4 = model.state().in_port_pos(4);
        assert!(model.begin_drag("out-0", out0.extend(0.0)));
        assert!(model.update_drag(in4.extend(0.0)));
        assert!(model.commit_drag().is_some());
        assert!(!model.state().edges.contains(&(0, 4)));

        // Valid Float -> Float acyclic connection (`out-0` -> `in-2`) commits cleanly.
        let in2 = model.state().in_port_pos(2);
        assert!(model.begin_drag("out-0", out0.extend(0.0)));
        assert!(model.update_drag((in2 + Vec2::new(10.0, -8.0)).extend(0.0)));
        assert!(model.commit_drag().is_some());
        history.record_events(&mut model);
        assert!(model.state().edges.contains(&(0, 2)));

        // 4. Undo removes the new wire cleanly.
        assert!(history.undo(&mut model));
        assert!(!model.state().edges.contains(&(0, 2)));
        assert!(history.redo(&mut model));
        assert!(model.state().edges.contains(&(0, 2)));

        // 5. HUD widgets (slider, range slider span, XY pad, pill buttons) update Studio state.
        let scale_pos = model.view().world_position("scale-slider-thumb").unwrap();
        assert!(model.begin_drag("scale-slider-thumb", scale_pos));
        assert!(model.update_drag(scale_pos + Vec3::new(44.0, 0.0, 0.0)));
        assert!(model.commit_drag().is_some());
        assert!(model.state().scale > 1.1);

        let before_band = model.state().alpha_band;
        let span_pos = model.view().world_position("alpha-range-span").unwrap();
        assert!(model.begin_drag("alpha-range-span", span_pos));
        assert!(model.update_drag(span_pos + Vec3::new(-22.0, 0.0, 0.0)));
        assert!(model.commit_drag().is_some());
        let after_band = model.state().alpha_band;
        assert!(after_band.0 < before_band.0);
        assert!(((after_band.1 - after_band.0) - (before_band.1 - before_band.0)).abs() < 1e-3);

        let pad_pos = model.view().world_position("tint-pad-thumb").unwrap();
        assert!(model.begin_drag("tint-pad-thumb", pad_pos));
        assert!(model.update_drag(pad_pos + Vec3::new(20.0, -15.0, 0.0)));
        assert!(model.commit_drag().is_some());
        assert!(model.state().tint_xy.x > 0.25);
        assert!(model.state().tint_xy.y < 0.15);

        assert!(!model.state().snap_grid);
        let snap_pos = model.view().world_position("btn-snap").unwrap();
        assert!(model.begin_drag("btn-snap", snap_pos));
        assert!(model.update_drag(snap_pos));
        assert!(model.commit_drag().is_some());
        assert!(model.state().snap_grid);

        assert!(!model.state().selected.is_empty());
        let clear_pos = model.view().world_position("btn-clear").unwrap();
        assert!(model.begin_drag("btn-clear", clear_pos));
        assert!(model.update_drag(clear_pos));
        assert!(model.commit_drag().is_some());
        assert!(model.state().selected.is_empty());
    }
}
