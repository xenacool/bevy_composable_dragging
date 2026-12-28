//! Pass-aware 3D courtyard combining `EvalPass`, GPU-instanced `ViewNode::instanced`,
//! `bevy_gradmesh::MeshData::to_bevy_mesh()`, and in-place `ViewNode::mesh_with_material` swaps.
//!
//! Drag any of the three glowing lantern stones between the six courtyard sockets:
//! - `EvalPass::Probe` emits only the draggable stone anchors so drop-slot probing stays cheap.
//! - `EvalPass::InteractiveDrag` swaps the centerpiece crystal in place to a faceted amber Draft
//!   `MeshData` handle and renders a sparse 64-instance Draft grove on one ECS entity.
//! - `EvalPass::Settled` swaps the centerpiece back in place to a smooth teal Final `MeshData`
//!   handle and blooms a 256-instance courtyard grove parted around the settled stones.
//!
//! Click the bottom HUD toggle to switch all 256 instanced crystals between `InstancedMesh::Shape`
//! and a custom pure-Rust `MeshData` crystal spire.
//!
//! Run with `cargo run --example instanced_grove --features shapes-3d`.

use std::f32::consts::{FRAC_PI_6, TAU};

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy_composable_dragging::hud::{
    DEFAULT_LAYER as HUD_LAYER, HudHost, HudOverlayCamera, HudPlugin, Screen,
};
use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};
use bevy_composable_dragging::ops::closest_states;
use bevy_composable_dragging::widgets::{WidgetStyle, pill_button};
use bevy_composable_dragging::{
    BatchInstance, BatchInstances, Bounds, DragModel, DraggablePlugin, EvalPass, InstancedBatch,
    InstancedMesh, MeshGeometry, NodeEntities, View, ViewNode,
};
use bevy_gradmesh::{MeshData, Shape, ShapeDetail, Style};

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Point, Tour, TourPlugin, node, through_camera};

const HUD_HEIGHT: f32 = 720.0;
const LABEL_LAYER: usize = 3;
const SOCKET_COUNT: usize = 6;
const SOCKET_RADIUS: f32 = 2.15;
const COURTYARD_RADIUS: f32 = 3.35;
const DRAFT_INSTANCES: usize = 64;
const SETTLED_INSTANCES: usize = 256;

const STONE_COLORS: [(Color, Color); 3] = [
    (Color::srgb(0.96, 0.56, 0.22), Color::srgb(0.62, 0.20, 0.10)),
    (Color::srgb(0.26, 0.84, 0.90), Color::srgb(0.10, 0.34, 0.54)),
    (Color::srgb(0.92, 0.42, 0.72), Color::srgb(0.46, 0.14, 0.42)),
];

#[derive(Clone, Debug)]
struct GroveAssets {
    draft_crystal: MeshGeometry,
    final_crystal: MeshGeometry,
    draft_mat: Handle<StandardMaterial>,
    final_mat: Handle<StandardMaterial>,
    custom_spire: MeshGeometry,
    draft_batch: InstancedBatch,
    settled_batch: InstancedBatch,
}

#[derive(Clone, Debug)]
struct GroveState {
    screen: Screen,
    slots: [usize; 3],
    use_mesh_data: bool,
    assets: Option<GroveAssets>,
}

impl PartialEq for GroveState {
    fn eq(&self, other: &Self) -> bool {
        self.screen == other.screen
            && self.slots == other.slots
            && self.use_mesh_data == other.use_mesh_data
    }
}

impl GroveState {
    fn initial() -> Self {
        Self {
            screen: Screen::default(),
            slots: [0, 2, 4],
            use_mesh_data: false,
            assets: None,
        }
    }
}

impl HudHost for GroveState {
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

fn socket_pos(slot: usize) -> Vec3 {
    let angle = TAU * slot as f32 / SOCKET_COUNT as f32 + FRAC_PI_6;
    Vec3::new(angle.cos() * SOCKET_RADIUS, 0.32, angle.sin() * SOCKET_RADIUS)
}

/// Builds a pure-Rust double-ended crystal mesh with `sides` vertical facets using `MeshData`.
fn build_crystal_mesh(sides: usize, radius: f32, half_height: f32, flat_facets: bool) -> Mesh {
    let top = Vec3::new(0.0, half_height, 0.0);
    let bottom = Vec3::new(0.0, -half_height, 0.0);
    let ring: Vec<Vec3> = (0..sides)
        .map(|i| {
            let a = TAU * i as f32 / sides as f32;
            Vec3::new(a.cos() * radius, 0.08 * half_height, a.sin() * radius)
        })
        .collect();

    let mut positions = Vec::new();
    let mut indices = Vec::new();
    if flat_facets {
        let mut push_tri = |a: Vec3, b: Vec3, c: Vec3| {
            let base = u32::try_from(positions.len()).unwrap_or(0);
            positions.extend_from_slice(&[a, b, c]);
            indices.extend_from_slice(&[base, base + 1, base + 2]);
        };
        for i in 0..sides {
            let a = ring[i];
            let b = ring[(i + 1) % sides];
            push_tri(a, top, b);
            push_tri(b, bottom, a);
        }
    } else {
        let crown_r = radius * 0.62;
        let crown_y = half_height * 0.56;
        let crown: Vec<Vec3> = (0..sides)
            .map(|i| {
                let a = TAU * (i as f32 + 0.5) / sides as f32;
                Vec3::new(a.cos() * crown_r, crown_y, a.sin() * crown_r)
            })
            .collect();
        positions.push(top);
        positions.push(bottom);
        let ring_start = 2u32;
        positions.extend_from_slice(&ring);
        let crown_start = ring_start + u32::try_from(sides).unwrap_or(0);
        positions.extend_from_slice(&crown);
        for i in 0..sides {
            let next = (i + 1) % sides;
            let ri = ring_start + u32::try_from(i).unwrap_or(0);
            let rn = ring_start + u32::try_from(next).unwrap_or(0);
            let ci = crown_start + u32::try_from(i).unwrap_or(0);
            let cn = crown_start + u32::try_from(next).unwrap_or(0);
            indices.extend_from_slice(&[0, cn, ci]);
            indices.extend_from_slice(&[ci, rn, ri]);
            indices.extend_from_slice(&[ci, cn, rn]);
            indices.extend_from_slice(&[1, ri, rn]);
        }
    }
    MeshData::new(positions, indices).to_bevy_mesh()
}

/// Builds a tapered 5-sided crystal spire via `MeshData` for `InstancedMesh::Mesh`.
fn build_spire_mesh() -> Mesh {
    let sides = 5usize;
    let base_r = 0.11;
    let height = 0.52;
    let tip = Vec3::new(0.0, height, 0.0);
    let ring: Vec<Vec3> = (0..sides)
        .map(|i| {
            let a = TAU * i as f32 / sides as f32;
            Vec3::new(a.cos() * base_r, 0.0, a.sin() * base_r)
        })
        .collect();
    let mut positions = Vec::with_capacity(sides * 3 + sides + 1);
    let mut indices = Vec::with_capacity(sides * 6);
    for i in 0..sides {
        let a = ring[i];
        let b = ring[(i + 1) % sides];
        let start = u32::try_from(positions.len()).unwrap_or(0);
        positions.extend_from_slice(&[a, tip, b]);
        indices.extend_from_slice(&[start, start + 1, start + 2]);
    }
    MeshData::new(positions, indices).to_bevy_mesh()
}

fn instanced_mesh(use_mesh_data: bool, custom_spire: &MeshGeometry) -> InstancedMesh {
    if use_mesh_data {
        InstancedMesh::Mesh(custom_spire.clone())
    } else {
        InstancedMesh::Shape(Shape::cone(0.11, 0.48, ShapeDetail::Low))
    }
}

fn build_scatter_instances(count: usize, slots: [usize; 3], draft: bool) -> Vec<BatchInstance> {
    let golden_angle = 2.399_963_2_f32;
    let stone_positions: [Vec2; 3] = slots.map(|s| {
        let p = socket_pos(s);
        Vec2::new(p.x, p.z)
    });

    (0..count)
        .map(|i| {
            let t = (i as f32 + 0.5) / count as f32;
            let r = 0.88 + t.sqrt() * (COURTYARD_RADIUS - 1.12);
            let a = i as f32 * golden_angle;
            let mut xz = Vec2::new(a.cos() * r, a.sin() * r);

            let mut closest_idx = 0usize;
            let mut closest_dist = f32::INFINITY;
            for (s_idx, &sp) in stone_positions.iter().enumerate() {
                let delta = xz - sp;
                let dist = delta.length();
                if dist < closest_dist {
                    closest_dist = dist;
                    closest_idx = s_idx;
                }
                if dist < 0.72 && dist > 1e-4 {
                    xz = sp + delta / dist * 0.72;
                }
            }

            let prox = (1.0 - (closest_dist / 2.2).clamp(0.0, 1.0)).powi(2);
            let (base_top, base_bot) = if draft {
                (Color::srgb(0.95, 0.72, 0.34), Color::srgb(0.45, 0.24, 0.14))
            } else {
                let (stone_hi, stone_lo) = STONE_COLORS[closest_idx];
                let cool_hi = Color::srgb(0.24, 0.76, 0.68);
                let cool_lo = Color::srgb(0.08, 0.22, 0.32);
                (
                    cool_hi.mix(&stone_hi, prox * 0.85),
                    cool_lo.mix(&stone_lo, prox * 0.70),
                )
            };

            let height_scale = if draft {
                0.70 + 0.35 * (i % 3) as f32 / 2.0
            } else {
                0.55 + 0.85 * prox + 0.25 * ((i * 7) % 5) as f32 / 4.0
            };
            let away = (xz - stone_positions[closest_idx]).normalize_or_zero();
            let tilt = Quat::from_axis_angle(
                Vec3::new(-away.y, 0.0, away.x).normalize_or(Vec3::X),
                prox * 0.28,
            );
            let yaw = Quat::from_rotation_y(a);
            let style = Style::dual_directional_up(base_bot, base_top);
            let y_base = if draft { 0.24 } else { 0.22 * height_scale };
            let transform = Transform::from_xyz(xz.x, y_base, xz.y)
                .with_rotation(tilt * yaw)
                .with_scale(Vec3::new(0.92, height_scale, 0.92));
            BatchInstance::with_style(transform, &style)
        })
        .collect()
}

impl GroveAssets {
    fn build(
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        batches: &mut Assets<BatchInstances>,
        slots: [usize; 3],
        use_mesh_data: bool,
    ) -> Self {
        let draft_mesh = meshes.add(build_crystal_mesh(4, 0.62, 0.92, true));
        let final_mesh = meshes.add(build_crystal_mesh(12, 0.62, 0.96, false));
        let crystal_bounds = Bounds::new(Vec3::ZERO, Vec3::new(0.65, 0.96, 0.65), false);
        let draft_crystal = MeshGeometry::from_handle(draft_mesh, crystal_bounds);
        let final_crystal = MeshGeometry::from_handle(final_mesh, crystal_bounds);

        let draft_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.96, 0.66, 0.22),
            emissive: LinearRgba::rgb(0.45, 0.22, 0.04),
            perceptual_roughness: 0.45,
            metallic: 0.10,
            ..default()
        });
        let final_mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.24, 0.88, 0.78),
            emissive: LinearRgba::rgb(0.06, 0.34, 0.30),
            perceptual_roughness: 0.18,
            metallic: 0.25,
            ..default()
        });

        let custom_spire = MeshGeometry::add(meshes, build_spire_mesh());
        let mesh_src = instanced_mesh(use_mesh_data, &custom_spire);
        let draft_batch = InstancedBatch::add(
            batches,
            mesh_src.clone(),
            build_scatter_instances(DRAFT_INSTANCES, slots, true),
        );
        let settled_batch = InstancedBatch::add(
            batches,
            mesh_src,
            build_scatter_instances(SETTLED_INSTANCES, slots, false),
        );

        Self {
            draft_crystal,
            final_crystal,
            draft_mat,
            final_mat,
            custom_spire,
            draft_batch,
            settled_batch,
        }
    }
}

fn stone_id(index: usize) -> String {
    format!("stone-{index}")
}

fn view(state: &GroveState, pass: EvalPass) -> View<GroveState> {
    let mut view = View::new();

    // Always emit the 3 draggable lantern stones so EvalPass::Probe can measure candidate slots
    // without building the courtyard, centerpiece mesh, or 256-instance scatter batch.
    for (stone_idx, &(hi, lo)) in STONE_COLORS.iter().enumerate() {
        let slot = state.slots[stone_idx];
        let node = ViewNode::sphere(stone_id(stone_idx), 0.30)
            .at(socket_pos(slot))
            .with_style(Style::dual_directional_up(lo, hi))
            .draggable_by(move |s: &GroveState| {
                let mut candidates = Vec::with_capacity(SOCKET_COUNT - 2);
                candidates.push(s.clone());
                for next_slot in 0..SOCKET_COUNT {
                    if !s.slots.contains(&next_slot) {
                        let mut next = s.clone();
                        next.slots[stone_idx] = next_slot;
                        candidates.push(next);
                    }
                }
                closest_states(candidates)
                    .with_floating()
                    .with_snap_radius(0.65)
            });
        view.push(node);
    }

    if pass == EvalPass::Probe {
        return view;
    }

    // Courtyard disc + socket rings.
    view.push(
        ViewNode::cylinder("courtyard", COURTYARD_RADIUS, 0.14)
            .at(Vec3::new(0.0, -0.07, 0.0))
            .with_style(Style::dual_directional_up(
                Color::srgb(0.11, 0.13, 0.19),
                Color::srgb(0.18, 0.22, 0.30),
            ))
            .pickable(false),
    );
    view.push(
        ViewNode::cylinder("pedestal", 0.72, 0.20)
            .at(Vec3::new(0.0, 0.10, 0.0))
            .with_style(Style::dual_directional_up(
                Color::srgb(0.16, 0.19, 0.27),
                Color::srgb(0.28, 0.33, 0.44),
            ))
            .pickable(false),
    );
    for slot in 0..SOCKET_COUNT {
        let pos = socket_pos(slot);
        view.push(
            ViewNode::ring(format!("socket-{slot}"), 0.40, 0.27)
                .at(Vec3::new(pos.x, 0.02, pos.z))
                .with_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2))
                .with_color(Color::srgba(0.55, 0.68, 0.85, 0.55))
                .casts_shadow(false)
                .pickable(false),
        );
    }

    // Centerpiece MeshData crystal + GPU-instanced grove, switched cleanly by EvalPass.
    if let Some(assets) = &state.assets {
        let (crystal_mesh, crystal_mat, batch, grove_yaw) = match pass {
            EvalPass::InteractiveDrag => {
                let slot_sum: usize = state.slots.iter().sum();
                (
                    assets.draft_crystal.clone(),
                    assets.draft_mat.clone(),
                    assets.draft_batch.clone(),
                    slot_sum as f32 * 0.22,
                )
            }
            EvalPass::Settled | EvalPass::Probe => (
                assets.final_crystal.clone(),
                assets.final_mat.clone(),
                assets.settled_batch.clone(),
                0.0,
            ),
        };
        view.push(
            ViewNode::mesh_with_material("centerpiece", crystal_mesh, crystal_mat)
                .at(Vec3::new(0.0, 1.15, 0.0))
                .pickable(false),
        );
        view.push(
            ViewNode::instanced("grove", batch)
                .with_rotation(Quat::from_rotation_y(grove_yaw))
                .pickable(false),
        );
    }

    // Bottom HUD controls (kept left-of-center so the bottom-right pass telemetry stays clear).
    let style = WidgetStyle::default().on_layer(HUD_LAYER).with_overshoot(0.05);
    let bottom_y = -HUD_HEIGHT * 0.5 + 42.0;
    pill_button(
        "btn-mesh",
        Vec2::new(-255.0, bottom_y),
        Vec2::new(210.0, 36.0),
        state.use_mesh_data,
        GroveState {
            use_mesh_data: !state.use_mesh_data,
            ..state.clone()
        },
    )
    .with_style(style.with_accent(Color::srgb(0.24, 0.72, 0.86)))
    .push_into(&mut view);
    pill_button(
        "btn-reset",
        Vec2::new(-86.0, bottom_y),
        Vec2::new(106.0, 36.0),
        false,
        GroveState {
            slots: [0, 2, 4],
            use_mesh_data: false,
            ..state.clone()
        },
    )
    .with_style(style.with_accent(Color::srgb(0.86, 0.44, 0.34)))
    .push_into(&mut view);

    view
}

fn labels(state: &GroveState, _view: &View<GroveState>) -> Vec<Label> {
    let mesh_text = if state.use_mesh_data {
        "Instanced: MeshData"
    } else {
        "Instanced: Shape"
    };
    vec![
        Label::new("lbl-mesh", mesh_text, "btn-mesh")
            .in_hud_layer(HUD_LAYER)
            .with_font_size(13.0),
        Label::new("lbl-reset", "Reset", "btn-reset")
            .in_hud_layer(HUD_LAYER)
            .with_font_size(13.0),
    ]
}

#[derive(Component)]
struct StatusText;

fn setup_scene_and_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut batches: ResMut<Assets<BatchInstances>>,
    mut model: ResMut<DragModel<GroveState>>,
) {
    common::spawn_perspective_scene(
        &mut commands,
        Vec3::new(0.0, 5.1, 6.2),
        Vec3::new(0.0, 0.30, 0.15),
    );
    let slots = model.state().slots;
    let use_mesh_data = model.state().use_mesh_data;
    let assets = GroveAssets::build(&mut meshes, &mut materials, &mut batches, slots, use_mesh_data);
    model.patch_state(|s| s.assets = Some(assets.clone()));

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
                bottom: Val::Px(14.0),
                right: Val::Px(18.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.08, 0.10, 0.16, 0.82)),
            UiTargetCamera(hud_cam),
            Pickable::IGNORE,
        ))
        .with_child((
            StatusText,
            Text::new("Pass: Settled | 256 inst / 1 entity"),
            TextFont {
                font_size: FontSize::Px(15.0),
                ..default()
            },
            TextColor(Color::srgb(0.84, 0.94, 0.96)),
            Pickable::IGNORE,
        ));
}

fn sync_grove_assets_and_status(
    mut batches: ResMut<Assets<BatchInstances>>,
    mut model: ResMut<DragModel<GroveState>>,
    entities: Res<NodeEntities<GroveState>>,
    mut last_key: Local<Option<([usize; 3], bool)>>,
    mut status_query: Query<&mut Text, With<StatusText>>,
) {
    let dragging = model.is_dragging();
    let key = (model.state().slots, model.state().use_mesh_data);
    if !dragging && *last_key != Some(key) && model.state().assets.is_some() {
        let (slots, use_mesh_data) = key;
        if let Some(spire) = model.state().assets.as_ref().map(|a| a.custom_spire.clone()) {
            let mesh_src = instanced_mesh(use_mesh_data, &spire);
            let next_draft = InstancedBatch::add(
                &mut batches,
                mesh_src.clone(),
                build_scatter_instances(DRAFT_INSTANCES, slots, true),
            );
            let next_settled = InstancedBatch::add(
                &mut batches,
                mesh_src,
                build_scatter_instances(SETTLED_INSTANCES, slots, false),
            );
            model.patch_state(|s| {
                if let Some(assets) = &mut s.assets {
                    assets.draft_batch = next_draft.clone();
                    assets.settled_batch = next_settled.clone();
                }
            });
            *last_key = Some(key);
        }
    }

    if let Ok(mut text) = status_query.single_mut() {
        let (pass_name, count) = if dragging {
            ("InteractiveDrag", DRAFT_INSTANCES)
        } else {
            ("Settled", SETTLED_INSTANCES)
        };
        let mesh_tag = if key.1 { "MeshData" } else { "Shape" };
        let total = entities.len();
        text.0 = format!("Pass: {pass_name} | {count} inst / 1 entity ({mesh_tag}, {total} ECS nodes)");
    }
}

fn world_pt(pos: Vec3) -> Point {
    through_camera::<SceneCamera>(move |_| Some(pos))
}

fn scripted_tour() -> Tour {
    Tour::new()
        .wait(0.35)
        // 1. Drag stone-0 from socket 0 to open socket 1, showing InteractiveDrag Draft swap
        //    followed by Settled 256-instance reflow.
        .drag(
            node::<GroveState, SceneCamera>("stone-0"),
            [world_pt(socket_pos(1))],
        )
        .wait(0.45)
        // 2. Switch all 256 instanced elements to custom MeshData crystal spires.
        .click(node::<GroveState, HudOverlayCamera>("btn-mesh"))
        .wait(0.40)
        // 3. Drag stone-2 from socket 4 to open socket 3.
        .drag(
            node::<GroveState, SceneCamera>("stone-2"),
            [world_pt(socket_pos(3))],
        )
        .wait(0.45)
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("instanced_grove"))
        .insert_resource(ClearColor(Color::srgb(0.055, 0.070, 0.115)))
        .add_plugins(DraggablePlugin::new_with_pass(GroveState::initial(), view))
        .add_plugins(
            HudPlugin::<GroveState>::new(HUD_HEIGHT)
                .with_overlay_camera(HUD_LAYER, 1)
                .camera::<SceneCamera>(),
        )
        .insert_resource(LabelsResource::<GroveState>::new(labels, LABEL_LAYER))
        .add_plugins(LabelPlugin::<GroveState>::default())
        .add_plugins(TourPlugin::new(scripted_tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_instanced_grove.gif")
                .with_title("instanced_grove")
                .with_description(
                    "Pass-aware EvalPass Draft/Final MeshData swaps and 256 GPU-instanced crystals on 1 entity",
                )
                .animation(600),
        )
        .add_systems(Startup, setup_scene_and_assets)
        .add_systems(Update, sync_grove_assets_and_status);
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
    use bevy_gradmesh::InstancedBatchData;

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
            .init_resource::<bevy_gradmesh::GradMeshMaterialPool>();

        let mut initial = GroveState::initial();
        let assets = {
            let world = app.world_mut();
            let mut meshes = world.remove_resource::<Assets<Mesh>>().unwrap();
            let mut materials = world.remove_resource::<Assets<StandardMaterial>>().unwrap();
            let mut batches = Assets::<BatchInstances>::default();
            let assets = GroveAssets::build(&mut meshes, &mut materials, &mut batches, initial.slots, false);
            world.insert_resource(meshes);
            world.insert_resource(materials);
            world.insert_resource(batches);
            assets
        };
        initial.assets = Some(assets);

        app.add_plugins(DraggablePlugin::new_with_pass(initial, view));
        app.update();
        app
    }

    #[test]
    fn eval_pass_probe_skips_heavy_geometry_and_drag_uses_draft_handles() {
        let app = headless_app();
        let state = app.world().resource::<DragModel<GroveState>>().state().clone();
        let assets = state.assets.as_ref().unwrap();

        let probe = view(&state, EvalPass::Probe);
        assert_eq!(probe.len(), 3, "Probe should emit only the 3 draggable stone anchors");
        assert!(probe.get("centerpiece").is_none());
        assert!(probe.get("grove").is_none());

        let drag = view(&state, EvalPass::InteractiveDrag);
        assert_eq!(
            drag.get("centerpiece").unwrap().geometry,
            bevy_composable_dragging::Geometry::Mesh(assets.draft_crystal.clone())
        );
        assert_eq!(
            drag.get("grove").unwrap().geometry,
            bevy_composable_dragging::Geometry::Instanced(assets.draft_batch.clone())
        );

        let settled = view(&state, EvalPass::Settled);
        assert_eq!(
            settled.get("centerpiece").unwrap().geometry,
            bevy_composable_dragging::Geometry::Mesh(assets.final_crystal.clone())
        );
        assert_eq!(
            settled.get("grove").unwrap().geometry,
            bevy_composable_dragging::Geometry::Instanced(assets.settled_batch.clone())
        );
    }

    #[test]
    fn drag_and_settle_swap_centerpiece_handle_in_place_with_256_instances_on_one_entity() {
        let mut app = headless_app();
        app.world_mut()
            .resource_mut::<DragModel<GroveState>>()
            .set_transition_duration(0.0);

        let (draft_id, final_id) = {
            let assets = app
                .world()
                .resource::<DragModel<GroveState>>()
                .state()
                .assets
                .as_ref()
                .unwrap();
            (
                assets.draft_crystal.handle().id(),
                assets.final_crystal.handle().id(),
            )
        };

        let centerpiece = app
            .world()
            .resource::<NodeEntities<GroveState>>()
            .get("centerpiece")
            .unwrap();
        let grove = app
            .world()
            .resource::<NodeEntities<GroveState>>()
            .get("grove")
            .unwrap();

        assert_eq!(
            app.world().get::<Mesh3d>(centerpiece).map(|m| m.0.id()),
            Some(final_id)
        );
        assert_eq!(
            app.world().get::<InstancedBatchData>(grove).unwrap().instance_count,
            u32::try_from(SETTLED_INSTANCES).unwrap()
        );
        assert_eq!(
            app.world_mut()
                .query::<&InstancedBatchData>()
                .iter(app.world())
                .count(),
            1,
            "all 256 instances must live on one ECS entity"
        );

        let start = socket_pos(0);
        assert!(
            app.world_mut()
                .resource_mut::<DragModel<GroveState>>()
                .begin_drag("stone-0", start)
        );
        assert!(
            app.world_mut()
                .resource_mut::<DragModel<GroveState>>()
                .update_drag(socket_pos(1))
        );
        app.update();

        assert_eq!(
            app.world()
                .resource::<NodeEntities<GroveState>>()
                .get("centerpiece"),
            Some(centerpiece),
            "centerpiece entity must survive Draft handle swap without despawning"
        );
        assert_eq!(
            app.world().get::<Mesh3d>(centerpiece).map(|m| m.0.id()),
            Some(draft_id)
        );
        assert_eq!(
            app.world().get::<InstancedBatchData>(grove).unwrap().instance_count,
            u32::try_from(DRAFT_INSTANCES).unwrap()
        );

        let committed = app
            .world_mut()
            .resource_mut::<DragModel<GroveState>>()
            .commit_drag()
            .unwrap();
        assert_eq!(committed.1.slots[0], 1);
        app.update();

        assert_eq!(
            app.world()
                .resource::<NodeEntities<GroveState>>()
                .get("centerpiece"),
            Some(centerpiece)
        );
        assert_eq!(
            app.world().get::<Mesh3d>(centerpiece).map(|m| m.0.id()),
            Some(final_id)
        );
        assert_eq!(
            app.world().get::<InstancedBatchData>(grove).unwrap().instance_count,
            u32::try_from(SETTLED_INSTANCES).unwrap()
        );
    }

    #[test]
    fn mesh_data_crystal_and_spire_have_finite_positions_and_valid_bounds() {
        for mesh in [
            build_crystal_mesh(4, 0.62, 0.92, true),
            build_crystal_mesh(12, 0.62, 0.96, false),
            build_spire_mesh(),
        ] {
            let mut assets = Assets::<Mesh>::default();
            let geom = MeshGeometry::add(&mut assets, mesh);
            let b = geom.bounds();
            assert!(b.center.is_finite() && b.half_extents.is_finite());
            assert!(b.half_extents.x > 0.05 && b.half_extents.y > 0.2);
        }
    }
}
