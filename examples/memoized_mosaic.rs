//! Hash-consed `Graph<N>` mosaic board demonstrating O(dirty) `View::push_subtree` memoization,
//! live `NodeEntities::{last_sync_visited, last_sync_skipped}` telemetry, and bounded entity
//! pooling (`DraggablePlugin::with_max_pooled_entities`).
//!
//! Twelve modular panels (204 board nodes total) are interned in a hash-consed `Graph<TileNode>`
//! and pushed via `View::push_subtree` with `.with_memo_key(graph_id)`. Drag any panel onto
//! another slot to swap panels, click a bottom HUD swatch to repaint the selected panel, or toggle
//! the 48 border pips to watch bounded entity recycling (`max_pooled_entities = 32`).
//!
//! Run with `cargo run --example memoized_mosaic --features gradmesh,shared-graph`.

use std::collections::HashSet;
use std::f32::consts::TAU;

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy_composable_dragging::graph::{Graph, Id, Node as GraphNode};
use bevy_composable_dragging::hud::{
    DEFAULT_LAYER as HUD_LAYER, HudHost, HudOverlayCamera, HudPlugin, Screen,
};
use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};
use bevy_composable_dragging::ops::closest_states;
use bevy_composable_dragging::widgets::{WidgetStyle, pill_button};
use bevy_composable_dragging::{
    DragModel, DraggablePlugin, NodeEntities, Rendering, SdfShape, View, ViewNode,
};

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Tour, TourPlugin, node};

const VIEWPORT_HEIGHT: f32 = 720.0;
const LABEL_LAYER: usize = 3;
const COLS: usize = 4;
const ROWS: usize = 3;
const PANEL_COUNT: usize = COLS * ROWS;
const PANEL_SIZE: Vec2 = Vec2::new(196.0, 140.0);
const GRID_STEP: Vec2 = Vec2::new(222.0, 162.0);
const BOARD_OFFSET_Y: f32 = 10.0;
const BORDER_PIP_COUNT: usize = 48;
const POOL_CAP: usize = 32;

const PALETTES: [(&str, &str, Color, Color); 4] = [
    (
        "swatch-coral",
        "Coral",
        Color::srgb(0.88, 0.34, 0.36),
        Color::srgb(0.98, 0.72, 0.42),
    ),
    (
        "swatch-teal",
        "Teal",
        Color::srgb(0.14, 0.62, 0.64),
        Color::srgb(0.46, 0.90, 0.80),
    ),
    (
        "swatch-gold",
        "Gold",
        Color::srgb(0.84, 0.58, 0.14),
        Color::srgb(0.98, 0.86, 0.44),
    ),
    (
        "swatch-violet",
        "Violet",
        Color::srgb(0.46, 0.32, 0.84),
        Color::srgb(0.82, 0.56, 0.98),
    ),
];

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum TileNode {
    Swatch(u8),
    Motif {
        pattern: u8,
        primary: Id,
        accent: Id,
    },
}

impl GraphNode for TileNode {
    fn children(&self) -> Vec<Id> {
        match self {
            Self::Swatch(_) => Vec::new(),
            Self::Motif { primary, accent, .. } => vec![*primary, *accent],
        }
    }

    fn with_children(&self, children: &[Id]) -> Self {
        match self {
            Self::Swatch(idx) => Self::Swatch(*idx),
            Self::Motif { pattern, .. } => Self::Motif {
                pattern: *pattern,
                primary: children[0],
                accent: children[1],
            },
        }
    }
}

#[derive(Clone, Debug)]
struct MosaicState {
    screen: Screen,
    graph: Graph<TileNode>,
    /// Graph `Id` stored at each grid slot.
    panels: [Id; PANEL_COUNT],
    /// Stable visual identity per slot so dragging moves one panel cleanly while untouched panels
    /// keep their node id and `memo_key`.
    uids: [usize; PANEL_COUNT],
    selected_uid: usize,
    show_border_pips: bool,
}

impl PartialEq for MosaicState {
    fn eq(&self, other: &Self) -> bool {
        self.screen == other.screen
            && self.panels == other.panels
            && self.uids == other.uids
            && self.selected_uid == other.selected_uid
            && self.show_border_pips == other.show_border_pips
    }
}

impl MosaicState {
    fn initial() -> Self {
        let mut graph = Graph::new();
        let swatches: [Id; 4] =
            std::array::from_fn(|i| graph.intern(TileNode::Swatch(u8::try_from(i).unwrap_or(0))));
        let panels: [Id; PANEL_COUNT] = std::array::from_fn(|slot| {
            let pattern = u8::try_from(slot % 4).unwrap_or(0);
            let primary = swatches[slot % 4];
            let accent = swatches[(slot + 1) % 4];
            graph.intern(TileNode::Motif {
                pattern,
                primary,
                accent,
            })
        });
        Self {
            screen: Screen::default(),
            graph,
            panels,
            uids: std::array::from_fn(|i| i),
            selected_uid: 0,
            show_border_pips: true,
        }
    }

    fn slot_of_uid(&self, uid: usize) -> usize {
        self.uids.iter().position(|&u| u == uid).unwrap_or(0)
    }

    fn with_swapped_slots(&self, a: usize, b: usize) -> Self {
        let mut next = self.clone();
        next.panels.swap(a, b);
        next.uids.swap(a, b);
        next.selected_uid = next.uids[b];
        next
    }

    fn with_repainted_selected(&self, palette_idx: u8) -> Self {
        let mut next = self.clone();
        let slot = next.slot_of_uid(next.selected_uid);
        let pattern = match next.graph.node(next.panels[slot]) {
            TileNode::Motif { pattern, .. } => *pattern,
            TileNode::Swatch(_) => 0,
        };
        let primary = next.graph.intern(TileNode::Swatch(palette_idx));
        let accent = next
            .graph
            .intern(TileNode::Swatch((palette_idx + 1) % 4));
        next.panels[slot] = next.graph.intern(TileNode::Motif {
            pattern,
            primary,
            accent,
        });
        next
    }

    fn unique_panel_ids(&self) -> usize {
        self.panels.iter().copied().collect::<HashSet<_>>().len()
    }
}

impl HudHost for MosaicState {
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

fn slot_center(slot: usize) -> Vec2 {
    let col = (slot % COLS) as f32 - (COLS as f32 - 1.0) * 0.5;
    let row = ((ROWS - 1) - (slot / COLS)) as f32 - (ROWS as f32 - 1.0) * 0.5;
    Vec2::new(col * GRID_STEP.x, row * GRID_STEP.y + BOARD_OFFSET_Y)
}

fn panel_colors(graph: &Graph<TileNode>, id: Id) -> (u8, Color, Color) {
    if let TileNode::Motif {
        pattern,
        primary,
        accent,
    } = graph.node(id)
    {
        let p_idx = match graph.node(*primary) {
            TileNode::Swatch(i) => usize::from(*i) % PALETTES.len(),
            TileNode::Motif { .. } => 0,
        };
        let a_idx = match graph.node(*accent) {
            TileNode::Swatch(i) => usize::from(*i) % PALETTES.len(),
            TileNode::Motif { .. } => 1,
        };
        (*pattern, PALETTES[p_idx].2, PALETTES[a_idx].3)
    } else {
        (0, PALETTES[0].2, PALETTES[0].3)
    }
}

fn sdf_disc(diameter: f32, color: Color) -> bevy_composable_dragging::SdfMaterial2d {
    SdfShape::ellipse(Vec2::splat(diameter)).with_color(color)
}

fn push_panel_subtree(view: &mut View<MosaicState>, state: &MosaicState, slot: usize) {
    let uid = state.uids[slot];
    let graph_id = state.panels[slot];
    let (pattern, primary, accent) = panel_colors(&state.graph, graph_id);
    let prefix = format!("panel-{uid}");

    let card = SdfShape::rect(PANEL_SIZE)
        .with_corner_radius(16.0)
        .with_color(Color::srgb(0.11, 0.135, 0.20))
        .with_border(2.0, primary);
    let root = ViewNode::sdf(prefix.clone(), card)
        .at(slot_center(slot).extend(0.0))
        .with_memo_key(graph_id)
        .draggable_by(move |s: &MosaicState| {
            let from_slot = s.slot_of_uid(uid);
            let candidates: Vec<MosaicState> = (0..PANEL_COUNT)
                .map(|target| {
                    if target == from_slot {
                        let mut stayed = s.clone();
                        stayed.selected_uid = uid;
                        stayed
                    } else {
                        s.with_swapped_slots(from_slot, target)
                    }
                })
                .collect();
            closest_states(candidates)
                .with_floating()
                .with_snap_radius(48.0)
        });

    view.push_subtree(root, |v| {
        // 1. Matte inner inset panel.
        let inset = SdfShape::rect(PANEL_SIZE - Vec2::splat(20.0))
            .with_corner_radius(10.0)
            .with_color(Color::srgb(0.075, 0.095, 0.145));
        v.push(
            ViewNode::sdf(format!("{prefix}-inset"), inset)
                .with_z(0.1)
                .pickable(false),
        );

        // 2. Four corner rivets.
        let corners = [
            Vec2::new(-80.0, 52.0),
            Vec2::new(80.0, 52.0),
            Vec2::new(-80.0, -52.0),
            Vec2::new(80.0, -52.0),
        ];
        for (c_idx, pos) in corners.into_iter().enumerate() {
            v.push(
                ViewNode::sdf(format!("{prefix}-rivet-{c_idx}"), sdf_disc(7.6, accent))
                    .at(pos.extend(0.2))
                    .pickable(false),
            );
        }

        // 3. Eleven pattern-specific geometric motif children (17 nodes per panel total).
        match pattern % 4 {
            0 => {
                // Sunburst: center disc + 10 radial petals.
                v.push(
                    ViewNode::sdf(format!("{prefix}-core"), sdf_disc(32.0, accent))
                        .at(Vec3::new(0.0, 0.0, 0.35))
                        .pickable(false),
                );
                for k in 0..10 {
                    let a = TAU * k as f32 / 10.0;
                    let col = if k % 2 == 0 { primary } else { accent };
                    let p = Vec2::from_angle(a) * 34.0;
                    v.push(
                        ViewNode::sdf(
                            format!("{prefix}-m-{k}"),
                            SdfShape::rect(Vec2::new(20.0, 7.0))
                                .with_corner_radius(3.5)
                                .with_color(col),
                        )
                        .at(p.extend(0.25))
                        .with_rotation_xy(a)
                        .pickable(false),
                    );
                }
            }
            1 => {
                // Woven bars: 11 vertical equalizer pills.
                for k in 0..11 {
                    let x = (k as f32 - 5.0) * 13.5;
                    let h = 24.0 + (1.0 - ((k as f32 - 5.0).abs() / 5.5)) * 56.0;
                    let col = if k % 2 == 0 { primary } else { accent };
                    v.push(
                        ViewNode::sdf(
                            format!("{prefix}-m-{k}"),
                            SdfShape::rect(Vec2::new(8.5, h))
                                .with_corner_radius(4.0)
                                .with_color(col),
                        )
                        .at(Vec3::new(x, 0.0, 0.25))
                        .pickable(false),
                    );
                }
            }
            2 => {
                // Concentric orbital cluster: 3 rings + 8 satellites.
                for (r_idx, radius) in [44.0_f32, 30.0, 15.0].into_iter().enumerate() {
                    let col = if r_idx % 2 == 0 { primary } else { accent };
                    let ring = SdfShape::ellipse(Vec2::splat(radius * 2.0))
                        .with_color(Color::srgba(0.08, 0.10, 0.16, 0.85))
                        .with_border(3.0, col);
                    v.push(
                        ViewNode::sdf(format!("{prefix}-ring-{r_idx}"), ring)
                            .at(Vec3::new(0.0, 0.0, 0.22 + r_idx as f32 * 0.04))
                            .pickable(false),
                    );
                }
                for k in 0..8 {
                    let a = TAU * k as f32 / 8.0;
                    let p = Vec2::from_angle(a) * 44.0;
                    v.push(
                        ViewNode::sdf(format!("{prefix}-m-{k}"), sdf_disc(11.0, accent))
                            .at(p.extend(0.38))
                            .pickable(false),
                    );
                }
            }
            _ => {
                // Diamond matrix: 3x3 rotated diamonds + 2 flanking bars.
                for k in 0..9 {
                    let gx = (k % 3) as f32 - 1.0;
                    let gy = (k / 3) as f32 - 1.0;
                    let col = if (k % 2) == 0 { primary } else { accent };
                    v.push(
                        ViewNode::sdf(
                            format!("{prefix}-m-{k}"),
                            SdfShape::rect(Vec2::splat(20.0))
                                .with_corner_radius(4.0)
                                .with_color(col),
                        )
                        .at(Vec3::new(gx * 34.0, gy * 28.0, 0.25))
                        .with_rotation_xy(std::f32::consts::FRAC_PI_4)
                        .pickable(false),
                    );
                }
                for (b_idx, sx) in [-64.0_f32, 64.0].into_iter().enumerate() {
                    v.push(
                        ViewNode::sdf(
                            format!("{prefix}-bar-{b_idx}"),
                            SdfShape::rect(Vec2::new(7.0, 62.0))
                                .with_corner_radius(3.5)
                                .with_color(accent),
                        )
                        .at(Vec3::new(sx, 0.0, 0.25))
                        .pickable(false),
                    );
                }
            }
        }
    });
}

fn view(state: &MosaicState) -> View<MosaicState> {
    let mut view = View::new();

    for slot in 0..PANEL_COUNT {
        push_panel_subtree(&mut view, state, slot);
    }

    // Standalone selection halo so changing selection never invalidates any panel's memo_key.
    let sel_slot = state.slot_of_uid(state.selected_uid);
    let halo = SdfShape::rect(PANEL_SIZE + Vec2::splat(10.0))
        .with_corner_radius(20.0)
        .with_color(Color::NONE)
        .with_border(3.0, Color::srgb(0.98, 0.94, 0.56));
    view.push(
        ViewNode::sdf("selection-halo", halo)
            .at(slot_center(sel_slot).extend(0.8))
            .pickable(false),
    );

    // 48 optional decorative border pips inside one memoized subtree, exercising both O(1)
    // skipping while visible and bounded entity pooling (`POOL_CAP = 32`) when toggled off.
    if state.show_border_pips {
        let pips_root = ViewNode::rectangle("border-pips", Vec2::ONE)
            .invisible()
            .pickable(false)
            .with_memo_key(1u64);
        let half_w = 468.0_f32;
        let half_h = 266.0_f32;
        view.push_subtree(pips_root, |v| {
            for i in 0..BORDER_PIP_COUNT {
                let side = i / 12;
                let t = (i % 12) as f32 / 11.0 * 2.0 - 1.0;
                let pos = match side {
                    0 => Vec2::new(t * half_w, half_h + BOARD_OFFSET_Y),
                    1 => Vec2::new(t * half_w, -half_h + BOARD_OFFSET_Y),
                    2 => Vec2::new(-half_w - 14.0, t * (half_h - 16.0) + BOARD_OFFSET_Y),
                    _ => Vec2::new(half_w + 14.0, t * (half_h - 16.0) + BOARD_OFFSET_Y),
                };
                let col = PALETTES[i % PALETTES.len()].3;
                v.push(
                    ViewNode::sdf(format!("pip-{i}"), sdf_disc(9.0, col))
                        .at(pos.extend(-0.2))
                        .pickable(false),
                );
            }
        });
    }

    // Centered bottom HUD controls: 4 swatch repainters + Border Pips toggle.
    let style = WidgetStyle::default().on_layer(HUD_LAYER).with_overshoot(0.05);
    let bottom_y = -VIEWPORT_HEIGHT * 0.5 + 38.0;
    for (idx, &(btn_id, _, col, _)) in PALETTES.iter().enumerate() {
        let x = -244.0 + idx as f32 * 106.0;
        let swatch = u8::try_from(idx).unwrap_or(0);
        pill_button(
            btn_id,
            Vec2::new(x, bottom_y),
            Vec2::new(96.0, 34.0),
            false,
            state.with_repainted_selected(swatch),
        )
        .with_style(style.with_accent(col))
        .push_into(&mut view);
    }

    pill_button(
        "btn-pips",
        Vec2::new(216.0, bottom_y),
        Vec2::new(152.0, 34.0),
        state.show_border_pips,
        MosaicState {
            show_border_pips: !state.show_border_pips,
            ..state.clone()
        },
    )
    .with_style(style.with_accent(Color::srgb(0.32, 0.72, 0.86)))
    .push_into(&mut view);

    view
}

fn labels(state: &MosaicState, _view: &View<MosaicState>) -> Vec<Label> {
    let mut out: Vec<Label> = PALETTES
        .iter()
        .map(|&(id, name, _, _)| {
            Label::new(format!("lbl-{id}"), name, id)
                .in_hud_layer(HUD_LAYER)
                .with_font_size(13.0)
        })
        .collect();
    out.push(
        Label::new(
            "lbl-pips",
            if state.show_border_pips {
                "Border Pips: ON"
            } else {
                "Border Pips: OFF"
            },
            "btn-pips",
        )
        .in_hud_layer(HUD_LAYER)
        .with_font_size(12.5),
    );
    out
}

#[derive(Component)]
struct TelemetryText;

fn setup_scene(mut commands: Commands) {
    common::spawn_cameras_2d(&mut commands, VIEWPORT_HEIGHT);

    let hud_cam = commands
        .spawn((
            Camera2d,
            RenderLayers::none(),
            Camera {
                order: 90,
                clear_color: ClearColorConfig::None,
                ..default()
            },
        ))
        .id();
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(14.0),
                right: Val::Px(18.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.08, 0.10, 0.16, 0.84)),
            UiTargetCamera(hud_cam),
            Pickable::IGNORE,
        ))
        .with_child((
            TelemetryText,
            Text::new("Visited: 0 | Skipped: 0 | Pool: 0/32"),
            TextFont {
                font_size: FontSize::Px(14.0),
                ..default()
            },
            TextColor(Color::srgb(0.86, 0.94, 0.96)),
            Pickable::IGNORE,
        ));
}

fn update_telemetry(
    entities: Res<NodeEntities<MosaicState>>,
    model: Res<DragModel<MosaicState>>,
    mut query: Query<&mut Text, With<TelemetryText>>,
) {
    if let Ok(mut text) = query.single_mut() {
        text.0 = format!(
            "Visited: {} | Skipped: {} | Pool: {}/{} | Unique graph IDs: {}",
            entities.last_sync_visited(),
            entities.last_sync_skipped(),
            entities.pooled_len(),
            POOL_CAP,
            model.state().unique_panel_ids(),
        );
    }
}

fn scripted_tour() -> Tour {
    Tour::new()
        .wait(0.35)
        // 1. Drag panel-0 to swap with panel-5 while untouched panels skip diffing in O(1).
        .drag(
            node::<MosaicState, SceneCamera>("panel-0"),
            [node::<MosaicState, SceneCamera>("panel-5")],
        )
        .wait(0.35)
        // 2. Repaint the selected panel via the Gold swatch (re-interns 1 panel, skips 11).
        .click(node::<MosaicState, HudOverlayCamera>("swatch-gold"))
        .wait(0.35)
        // 3. Toggle the 48 border pips off then on to exercise bounded entity pooling (cap 32).
        .click(node::<MosaicState, HudOverlayCamera>("btn-pips"))
        .wait(0.30)
        .click(node::<MosaicState, HudOverlayCamera>("btn-pips"))
        .wait(0.30)
        // 4. Swap panel-10 with panel-3.
        .drag(
            node::<MosaicState, SceneCamera>("panel-10"),
            [node::<MosaicState, SceneCamera>("panel-3")],
        )
        .wait(0.40)
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("memoized_mosaic"))
        .insert_resource(ClearColor(Color::srgb(0.055, 0.068, 0.105)))
        .add_plugins(
            DraggablePlugin::new(MosaicState::initial(), view)
                .with_rendering(Rendering::Flat)
                .with_transition_duration(0.0)
                .with_max_pooled_entities(POOL_CAP),
        )
        .add_plugins(
            HudPlugin::<MosaicState>::new(VIEWPORT_HEIGHT)
                .with_overlay_camera(HUD_LAYER, 1)
                .camera::<SceneCamera>(),
        )
        .insert_resource(LabelsResource::<MosaicState>::new(labels, LABEL_LAYER))
        .add_plugins(LabelPlugin::<MosaicState>::default())
        .add_plugins(TourPlugin::new(scripted_tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_memoized_mosaic.gif")
                .with_title("memoized_mosaic")
                .with_description(
                    "Hash-consed Graph<N> subtrees with O(dirty) memo_key skipping and bounded entity pooling",
                )
                .animation(600),
        )
        .add_systems(Startup, setup_scene)
        .add_systems(Update, update_telemetry);
}

fn main() {
    let mut app = App::new();
    run(&mut app);
    app.run();
}

#[cfg(test)]
mod tests {
    use bevy::asset::AssetPlugin;
    use bevy::scene::ScenePlugin;

    use super::*;

    fn headless_app() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), ScenePlugin));
        app.init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Shader>()
            .init_asset::<Image>()
            .init_asset::<bevy::sprite_render::ColorMaterial>()
            .init_asset::<bevy_gradmesh::GradMeshMaterial>()
            .init_asset::<bevy_gradmesh::GradMeshMaterial2d>()
            .init_asset::<bevy_gradmesh::SdfMaterial2d>()
            .init_resource::<bevy_gradmesh::GradMeshMaterialPool>()
            .add_plugins(
                DraggablePlugin::new(MosaicState::initial(), view)
                    .with_rendering(Rendering::Flat)
                    .with_max_pooled_entities(POOL_CAP),
            );
        app.update();
        app
    }

    #[test]
    fn equal_panels_intern_to_same_graph_id_and_repaint_mutates_only_target() {
        let initial = MosaicState::initial();
        assert_eq!(
            initial.panels[0], initial.panels[4],
            "identical pattern+palette panels must share one graph::Id"
        );
        assert_eq!(initial.unique_panel_ids(), 4);

        let repainted = initial.with_repainted_selected(2);
        assert_ne!(repainted.panels[0], initial.panels[0]);
        for slot in 1..PANEL_COUNT {
            assert_eq!(repainted.panels[slot], initial.panels[slot]);
        }
    }

    #[test]
    fn repainting_one_panel_skips_untouched_subtrees_in_o_dirty() {
        let mut app = headless_app();
        app.world_mut()
            .resource_mut::<DragModel<MosaicState>>()
            .set_transition_duration(0.0);

        let untouched_entities: Vec<Entity> = (1..PANEL_COUNT)
            .map(|uid| {
                app.world()
                    .resource::<NodeEntities<MosaicState>>()
                    .get(&format!("panel-{uid}"))
                    .unwrap()
            })
            .collect();

        let next = app
            .world()
            .resource::<DragModel<MosaicState>>()
            .state()
            .with_repainted_selected(2);
        app.world_mut()
            .resource_mut::<DragModel<MosaicState>>()
            .set_state(next);
        app.update();

        let entities = app.world().resource::<NodeEntities<MosaicState>>();
        assert!(
            entities.last_sync_skipped() > 11 * 17 + BORDER_PIP_COUNT,
            "expected 11 untouched panels + memoized border pips (236 nodes) skipped, got {}",
            entities.last_sync_skipped()
        );
        assert!(
            entities.last_sync_visited() <= 35,
            "expected O(dirty + HUD) visited, got {}",
            entities.last_sync_visited()
        );
        for (idx, expected) in untouched_entities.into_iter().enumerate() {
            assert_eq!(
                entities.get(&format!("panel-{}", idx + 1)),
                Some(expected)
            );
        }
    }

    #[test]
    fn hiding_border_pips_honors_max_pooled_entities_cap() {
        let mut app = headless_app();
        app.world_mut()
            .resource_mut::<DragModel<MosaicState>>()
            .set_transition_duration(0.0);

        let pips_entity = app
            .world()
            .resource::<NodeEntities<MosaicState>>()
            .get("border-pips")
            .unwrap();
        assert_eq!(
            app.world().get::<Transform>(pips_entity).unwrap().scale,
            Vec3::ONE,
            "border-pips parent must keep unit scale so child pips remain visible"
        );

        let mut next = app
            .world()
            .resource::<DragModel<MosaicState>>()
            .state()
            .clone();
        next.show_border_pips = false;
        app.world_mut()
            .resource_mut::<DragModel<MosaicState>>()
            .set_state(next);
        app.update();

        assert_eq!(
            app.world().resource::<NodeEntities<MosaicState>>().pooled_len(),
            POOL_CAP,
            "48 departing border pips must cap the recycle pool at POOL_CAP ({POOL_CAP})"
        );
    }
}
