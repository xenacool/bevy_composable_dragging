//! Integration tests and differential ECS oracle for `#47` and `#48`.

use std::collections::BTreeMap;

use bevy::asset::AssetPlugin;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy::scene::ScenePlugin;
use bevy::window::WindowEvent;
use bevy_composable_dragging::graph::{Graph, Id, Node};
use bevy_composable_dragging::ops::{closest, state};
use bevy_composable_dragging::{
    BatchInstance, BatchInstances, Bounds, DragModel, DragNode, DraggableConfig, DraggablePlugin,
    InstancedBatch, MeshGeometry, NodeEntities, Rendering, View, ViewNode,
};
use bevy_gradmesh::{InstancedBatchData, MeshData, Shape, ShapeDetail, Style};

fn base_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        TransformPlugin,
        ScenePlugin,
        bevy::input::InputPlugin,
    ))
    .add_message::<WindowEvent>();
    app.init_asset::<Mesh>();
    app.init_asset::<StandardMaterial>();
    app.init_asset::<BatchInstances>();
    app
}

fn finish_app<S: Clone + Send + Sync + 'static>(mut app: App, plugin: DraggablePlugin<S>) -> App {
    app.add_plugins(plugin.with_transition_duration(0.0));
    app.finish();
    app.cleanup();
    app.update();
    app
}

// --- #47: 500-node memoized drag & child invalidation ---

#[derive(Clone, PartialEq, Eq, Hash)]
enum SceneGraphNode {
    Prop(u8, u32),
    Room(Vec<Id>),
}

impl Node for SceneGraphNode {
    fn children(&self) -> Vec<Id> {
        match self {
            Self::Prop(..) => Vec::new(),
            Self::Room(props) => props.clone(),
        }
    }

    fn with_children(&self, children: &[Id]) -> Self {
        match self {
            Self::Prop(k, v) => Self::Prop(*k, *v),
            Self::Room(_) => Self::Room(children.to_vec()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct MultiRoomState {
    dragged_slot: usize,
    room_keys: [u64; 5],
    child_override_key: u64,
    child_override_x: f32,
    room3_opacity: f32,
    include_room4: bool,
}

fn build_500_node_view(s: &MultiRoomState) -> View<MultiRoomState> {
    let mut view = View::new();
    for room in 0..if s.include_room4 { 5 } else { 4 } {
        let mut root = ViewNode::group(format!("room-{room}")).with_memo_key(s.room_keys[room]);
        if room == 3 {
            root = root.with_opacity(s.room3_opacity);
        }
        view.push_subtree(root, |v| {
            for prop in 0..99usize {
                let (key, x) = if room == 2 && prop == 7 {
                    (s.child_override_key, s.child_override_x)
                } else {
                    ((room as u64) * 1000 + prop as u64, prop as f32 * 0.5)
                };
                v.push(
                    ViewNode::sphere(format!("room-{room}-prop-{prop}"), 0.15)
                        .at_xy(Vec2::new(x, room as f32 * 4.0))
                        .with_memo_key(key),
                );
            }
        });
    }
    let current = s.clone();
    view.push(
        ViewNode::cuboid("active-handle", Vec3::splat(0.4), 0.05)
            .at_xy(Vec2::new(s.dragged_slot as f32 * 2.0, -5.0))
            .draggable(move || {
                let base = current.clone();
                closest((0..8).map(move |dragged_slot| {
                    state(MultiRoomState { dragged_slot, ..base.clone() })
                }))
            }),
    );
    view
}

#[test]
fn memoized_500_node_drag_visits_only_dirty_nodes_and_invalidates_mutated_child() {
    let mut graph = Graph::new();
    let room_keys: [u64; 5] = std::array::from_fn(|r| {
        let props = (0..4)
            .map(|k| graph.intern(SceneGraphNode::Prop(u8::try_from(r).unwrap(), k)))
            .collect();
        let id = graph.intern(SceneGraphNode::Room(props));
        assert_eq!(u64::from(id), u64::from(id.raw()));
        u64::from(id)
    });

    let initial = MultiRoomState {
        dragged_slot: 0,
        room_keys,
        child_override_key: 2007,
        child_override_x: 3.5,
        room3_opacity: 1.0,
        include_room4: true,
    };
    let mut app = finish_app(base_app(), DraggablePlugin::new(initial, build_500_node_view));

    let entities = app.world().resource::<NodeEntities<MultiRoomState>>();
    assert_eq!((entities.len(), entities.last_sync_visited(), entities.last_sync_skipped()), (501, 501, 0));
    let room1_prop5 = entities.get("room-1-prop-5").unwrap();

    assert!(app.world_mut().resource_mut::<DragModel<MultiRoomState>>().begin_drag("active-handle", Vec3::new(0.0, -5.0, 0.0)));
    for slot in 1..7 {
        assert!(app.world_mut().resource_mut::<DragModel<MultiRoomState>>().update_drag(Vec3::new(slot as f32 * 2.0, -5.0, 0.0)));
        app.update();
        let entities = app.world().resource::<NodeEntities<MultiRoomState>>();
        assert_eq!((entities.last_sync_visited(), entities.last_sync_skipped()), (1, 500));
        assert_eq!(entities.get("room-1-prop-5"), Some(room1_prop5));
    }
    app.world_mut().resource_mut::<DragModel<MultiRoomState>>().commit_drag();
    app.update();

    // Mutate child key without changing room-2's raw memo_key.
    let mut next = app.world().resource::<DragModel<MultiRoomState>>().state().clone();
    next.child_override_key = 99_999;
    next.child_override_x = 42.0;
    app.world_mut().resource_mut::<DragModel<MultiRoomState>>().set_state(next.clone());
    app.update();
    let entities = app.world().resource::<NodeEntities<MultiRoomState>>();
    assert!(entities.last_sync_skipped() >= 490 && entities.last_sync_visited() <= 5);
    let tx = app.world().get::<Transform>(entities.get("room-2-prop-7").unwrap()).unwrap().translation.x;
    assert!((tx - 42.0).abs() < 1e-4);

    // Mutate room-3 opacity.
    next.room3_opacity = 0.5;
    app.world_mut().resource_mut::<DragModel<MultiRoomState>>().set_state(next.clone());
    app.update();
    let entities = app.world().resource::<NodeEntities<MultiRoomState>>();
    assert_eq!((entities.last_sync_skipped(), entities.last_sync_visited()), (400, 101));

    // Remove room-4 and confirm all 100 entities retire while rooms 0..3 skip.
    next.include_room4 = false;
    app.world_mut().resource_mut::<DragModel<MultiRoomState>>().set_state(next);
    app.update();
    let entities = app.world().resource::<NodeEntities<MultiRoomState>>();
    assert_eq!((entities.len(), entities.last_sync_skipped(), entities.last_sync_visited()), (401, 400, 1));
    assert!(entities.get("room-4").is_none() && entities.get("room-4-prop-0").is_none());
    assert_eq!(app.world_mut().query::<&DragNode<MultiRoomState>>().iter(app.world()).count(), 401);
}

// --- #48(a): External Handle<Mesh> + Handle<StandardMaterial> & MeshData bridge ---

#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PropMarker(u32);

#[derive(Clone)]
struct AsyncPropState {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
    bounds: Bounds,
}

#[test]
fn external_mesh_and_material_handles_swap_in_place_without_despawning() {
    let mut app = base_app();
    let draft_mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(Mesh::from(Cuboid::new(1.0, 1.0, 1.0)));
    let final_mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(Mesh::from(Cuboid::new(4.0, 2.0, 6.0)));
    let draft_mat = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::from_color(Color::srgb(0.6, 0.6, 0.6)));
    let final_mat = app.world_mut().resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::from_color(Color::srgb(0.2, 0.8, 0.3)));

    let initial = AsyncPropState {
        mesh: draft_mesh.clone(),
        material: draft_mat.clone(),
        bounds: Bounds::new(Vec3::ZERO, Vec3::splat(0.5), false),
    };
    let mut app = finish_app(
        app,
        DraggablePlugin::new(initial, |s: &AsyncPropState| {
            View::new().with(
                ViewNode::mesh_with_material("prop", MeshGeometry::from_handle(s.mesh.clone(), s.bounds), s.material.clone())
                    .with_scene(|| bsn! { PropMarker(1) }),
            )
        }),
    );

    let entity = app.world().resource::<NodeEntities<AsyncPropState>>().get("prop").unwrap();
    assert_eq!(app.world().get::<Mesh3d>(entity).map(|m| m.0.id()), Some(draft_mesh.id()));
    assert_eq!(app.world().get::<MeshMaterial3d<StandardMaterial>>(entity).map(|m| m.0.id()), Some(draft_mat.id()));
    assert!(app.world().get::<MeshMaterial3d<bevy_gradmesh::GradMeshMaterial>>(entity).is_none());
    app.world_mut().get_mut::<PropMarker>(entity).unwrap().0 = 77;

    // Swap mesh and material handles in place.
    app.world_mut().resource_mut::<DragModel<AsyncPropState>>().set_state(AsyncPropState {
        mesh: final_mesh.clone(),
        material: final_mat.clone(),
        bounds: Bounds::new(Vec3::ZERO, Vec3::new(2.0, 1.0, 3.0), false),
    });
    app.update();
    assert_eq!(app.world().resource::<NodeEntities<AsyncPropState>>().get("prop"), Some(entity));
    assert_eq!(app.world().get::<PropMarker>(entity), Some(&PropMarker(77)));
    assert_eq!(app.world().get::<Mesh3d>(entity).map(|m| m.0.id()), Some(final_mesh.id()));
    assert_eq!(app.world().get::<MeshMaterial3d<StandardMaterial>>(entity).map(|m| m.0.id()), Some(final_mat.id()));
    let aabb = app.world().get::<Aabb>(entity).unwrap();
    assert!((aabb.half_extents.x - 2.0).abs() < 1e-4 && (aabb.half_extents.z - 3.0).abs() < 1e-4);

    let sanitized = Bounds::new(Vec3::NAN, Vec3::INFINITY, true);
    assert!(sanitized.center.is_finite() && sanitized.half_extents.is_finite() && sanitized.round);
}

#[test]
fn bevy_gradmesh_mesh_data_bridges_to_external_handle_and_instanced_batch() {
    let mesh = MeshData::new(
        vec![Vec3::new(-1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 2.0, 0.0)],
        vec![0, 1, 2],
    )
    .to_bevy_mesh();

    let mut app = base_app();
    let geom = MeshGeometry::add(app.world_mut().resource_mut::<Assets<Mesh>>().as_mut(), mesh);
    let expected_mesh_id = geom.handle().id();
    let style = Style::dual_directional_up(Color::srgb(0.2, 0.3, 0.8), Color::srgb(0.9, 0.7, 0.2));
    let batch = InstancedBatch::add(
        app.world_mut().resource_mut::<Assets<BatchInstances>>().as_mut(),
        geom,
        vec![
            BatchInstance::with_style(Transform::from_xyz(0.0, 0.0, 0.0), &style),
            BatchInstance::with_style(Transform::from_xyz(3.0, 1.0, 0.0), &style),
        ],
    );
    let app = finish_app(
        app,
        DraggablePlugin::new(batch, |b: &InstancedBatch| {
            View::new().with(ViewNode::instanced("mesh-data-batch", b.clone()))
        }),
    );

    let entity = app.world().resource::<NodeEntities<InstancedBatch>>().get("mesh-data-batch").unwrap();
    let data = app.world().get::<InstancedBatchData>(entity).unwrap();
    assert_eq!((data.mesh_id, data.instance_count), (expected_mesh_id, 2));
    assert!(data.properties[0].direction.w > 0.0);
}

// --- #48(b): Instanced batch ViewNode ---

#[derive(Clone)]
struct ScatterState {
    chunk_x: f32,
    chunk_visible: bool,
    chunk_opacity: f32,
    as_normal_mesh: bool,
    present: bool,
    forest_batch: InstancedBatch,
    ext_batch: InstancedBatch,
}

#[test]
fn instanced_batch_view_node_renders_1000_instances_on_one_entity() {
    let mut app = base_app();
    let ext_mesh = MeshGeometry::add(
        app.world_mut().resource_mut::<Assets<Mesh>>().as_mut(),
        Mesh::from(Cuboid::new(0.4, 0.4, 0.4)),
    );
    let instances: Vec<BatchInstance> = (0..1000)
        .map(|i| {
            let style = Style::opaque(Color::srgba(0.2, 0.7, 0.4, 1.0));
            BatchInstance::with_style(Transform::from_xyz((i % 50) as f32 * 0.5, 0.0, (i / 50) as f32 * 0.5), &style)
        })
        .collect();
    let forest_batch = InstancedBatch::add(
        app.world_mut().resource_mut::<Assets<BatchInstances>>().as_mut(),
        Shape::cuboid(Vec3::splat(0.25), 0.0, ShapeDetail::Low),
        instances,
    );
    let ext_batch = InstancedBatch::add(
        app.world_mut().resource_mut::<Assets<BatchInstances>>().as_mut(),
        ext_mesh.clone(),
        vec![BatchInstance::new(Transform::from_xyz(1.0, 2.0, 3.0), Color::WHITE)],
    );

    let initial = ScatterState {
        chunk_x: 0.0,
        chunk_visible: true,
        chunk_opacity: 1.0,
        as_normal_mesh: false,
        present: true,
        forest_batch,
        ext_batch,
    };
    let mut app = finish_app(
        app,
        DraggablePlugin::new(initial.clone(), |s: &ScatterState| {
            let mut view = View::new().with(
                ViewNode::group("chunk")
                    .at(Vec3::new(s.chunk_x, 0.0, 0.0))
                    .visible(s.chunk_visible)
                    .with_opacity(s.chunk_opacity),
            );
            if s.present {
                if s.as_normal_mesh {
                    view.push(ViewNode::rectangle("forest", Vec2::ONE).with_parent("chunk"));
                } else {
                    view.push(ViewNode::instanced("forest", s.forest_batch.clone()).with_parent("chunk").with_memo_key(77u64));
                }
                view.push(ViewNode::instanced("ext-forest", s.ext_batch.clone()));
            }
            view
        }),
    );

    let entities = app.world().resource::<NodeEntities<ScatterState>>();
    let (forest, ext_forest) = (entities.get("forest").unwrap(), entities.get("ext-forest").unwrap());
    assert_eq!(entities.len(), 3);
    assert!(app.world().get::<Mesh3d>(forest).is_none());
    let data = app.world().get::<InstancedBatchData>(forest).unwrap();
    assert!(data.instance_count == 1000 && data.dirty && data.transforms[0].col3.x.abs() < 1e-4);
    assert_eq!(app.world().get::<InstancedBatchData>(ext_forest).unwrap().mesh_id, ext_mesh.handle().id());

    app.update();
    assert!(!app.world().get::<InstancedBatchData>(forest).unwrap().dirty);

    let mut moved = initial;
    moved.chunk_x = 12.0;
    moved.chunk_opacity = 0.5;
    app.world_mut().resource_mut::<DragModel<ScatterState>>().set_state(moved.clone());
    app.update();
    let data = app.world().get::<InstancedBatchData>(forest).unwrap();
    assert!(data.dirty && (data.transforms[0].col3.x - 12.0).abs() < 1e-4 && (data.properties[0].color.w - 0.5).abs() < 1e-4);

    let mut hidden = moved.clone();
    hidden.chunk_visible = false;
    app.world_mut().resource_mut::<DragModel<ScatterState>>().set_state(hidden);
    app.update();
    assert_eq!(app.world().get::<InstancedBatchData>(forest).unwrap().instance_count, 0);

    let mut normal = moved.clone();
    normal.as_normal_mesh = true;
    app.world_mut().resource_mut::<DragModel<ScatterState>>().set_state(normal);
    app.update();
    assert!(app.world().get::<InstancedBatchData>(forest).is_none() && app.world().get::<Mesh3d>(forest).is_some());

    app.world_mut().resource_mut::<DragModel<ScatterState>>().set_state(moved.clone());
    app.update();
    let mut removed = moved;
    removed.present = false;
    app.world_mut().resource_mut::<DragModel<ScatterState>>().set_state(removed);
    app.update();
    assert!(app.world().get::<InstancedBatchData>(forest).is_none());
}

// --- #48(c): Configurable entity pool cap ---

#[test]
fn configurable_entity_pool_cap_honors_draggable_config() {
    let build = |&count: &usize| {
        let mut view = View::new();
        for i in 0..count {
            view.push(ViewNode::rectangle(format!("item-{i}"), Vec2::ONE));
        }
        view
    };
    let mut app = finish_app(base_app(), DraggablePlugin::new(12usize, build).with_max_pooled_entities(4));
    assert_eq!(app.world().resource::<DraggableConfig<usize>>().max_pooled_entities(), 4);

    app.world_mut().resource_mut::<DragModel<usize>>().set_state(0);
    app.update();
    assert_eq!(app.world().resource::<NodeEntities<usize>>().pooled_len(), 4);

    app.world_mut().resource_mut::<DraggableConfig<usize>>().set_max_pooled_entities(2);
    app.update();
    assert_eq!(app.world().resource::<NodeEntities<usize>>().pooled_len(), 2);

    let mut zero_app = finish_app(base_app(), DraggablePlugin::new(6usize, build).with_max_pooled_entities(0));
    zero_app.world_mut().resource_mut::<DragModel<usize>>().set_state(0);
    zero_app.update();
    assert_eq!(zero_app.world().resource::<NodeEntities<usize>>().pooled_len(), 0);
}

// --- #47 Differential ECS Oracle (proptest) ---

#[cfg(not(target_arch = "wasm32"))]
mod differential_oracle {
    use std::hash::{Hash, Hasher};

    use proptest::prelude::*;

    use super::*;

    #[allow(clippy::struct_excessive_bools)]
    #[derive(Clone, Debug)]
    struct GroupSpec {
        present: bool,
        use_memo: bool,
        x: i8,
        opaque: bool,
        visible: bool,
        child_x: [i8; 3],
        child_visible: [bool; 3],
        child_present: [bool; 3],
        child_use_memo: [bool; 3],
        child_instanced: bool,
        parent_memo_stale: bool,
    }

    #[derive(Clone, Debug)]
    struct SceneStep {
        groups: [GroupSpec; 3],
        loose_x: i8,
        reverse_order: bool,
        rendering_flat: bool,
    }

    fn step_strategy() -> impl Strategy<Value = SceneStep> {
        let group = (
            any::<bool>(),
            any::<bool>(),
            -4i8..=4i8,
            any::<bool>(),
            any::<bool>(),
            prop::array::uniform3(-4i8..=4i8),
            prop::array::uniform3(any::<bool>()),
            prop::array::uniform3(any::<bool>()),
            prop::array::uniform3(any::<bool>()),
            any::<bool>(),
            any::<bool>(),
        )
            .prop_map(
                |(present, use_memo, x, opaque, visible, child_x, child_visible, child_present, child_use_memo, child_instanced, parent_memo_stale)| {
                    GroupSpec {
                        present,
                        use_memo,
                        x,
                        opaque,
                        visible,
                        child_x,
                        child_visible,
                        child_present,
                        child_use_memo,
                        child_instanced,
                        parent_memo_stale,
                    }
                },
            );
        (prop::array::uniform3(group), -4i8..=4i8, any::<bool>(), any::<bool>()).prop_map(
            |(groups, loose_x, reverse_order, rendering_flat)| SceneStep {
                groups,
                loose_x,
                reverse_order,
                rendering_flat,
            },
        )
    }

    fn hash_val<T: Hash>(value: T) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        value.hash(&mut h);
        h.finish()
    }

    fn make_batch_table(app: &mut App) -> Vec<InstancedBatch> {
        let shape = Shape::cuboid(Vec3::splat(0.3), 0.0, ShapeDetail::Low);
        let assets = app.world_mut().resource_mut::<Assets<BatchInstances>>().into_inner();
        (-4i8..=4i8)
            .map(|x| {
                InstancedBatch::add(
                    assets,
                    shape.clone(),
                    vec![BatchInstance::new(Transform::from_xyz(f32::from(x), 0.0, 0.0), Color::srgb(0.3, 0.6, 0.9))],
                )
            })
            .collect()
    }

    fn build_oracle_view(step: &SceneStep, batches: &[InstancedBatch], enable_memo: bool) -> View<SceneStep> {
        let mut view = View::new();
        for (g, spec) in step.groups.iter().enumerate() {
            if !spec.present {
                continue;
            }
            let gid = format!("g{g}");
            let mut root = ViewNode::group(gid.clone())
                .at(Vec3::new(f32::from(spec.x), g as f32 * 3.0, 0.0))
                .with_opacity(if spec.opaque { 1.0 } else { 0.5 })
                .visible(spec.visible);
            if enable_memo && spec.use_memo {
                let key = if spec.parent_memo_stale && spec.child_use_memo.iter().all(|&m| m) {
                    hash_val((g, 0xCAFE_u64))
                } else {
                    hash_val((g, spec.child_x, spec.child_visible, spec.child_present, spec.child_instanced))
                };
                root = root.with_memo_key(key);
            }
            let children: Vec<_> = (0..3)
                .filter(|&c| spec.child_present[c])
                .map(|c| {
                    let cid = format!("g{g}-c{c}");
                    let mut child = if spec.child_instanced && c == 2 {
                        let idx = usize::try_from(i32::from(spec.child_x[c]) + 4).unwrap();
                        ViewNode::instanced(cid, batches[idx].clone())
                    } else {
                        ViewNode::sphere(cid, 0.25)
                    }
                    .with_parent(gid.clone())
                    .at(Vec3::new(f32::from(spec.child_x[c]), c as f32, 0.0))
                    .visible(spec.child_visible[c]);
                    if enable_memo && spec.child_use_memo[c] {
                        child = child.with_memo_key(hash_val((g, c, spec.child_x[c], spec.child_visible[c], spec.child_instanced && c == 2)));
                    }
                    child
                })
                .collect();
            if step.reverse_order {
                for child in children.into_iter().rev() {
                    view.push(child);
                }
                view.push(root);
            } else {
                view.push_subtree(root, |v| {
                    for child in children {
                        v.push(child);
                    }
                });
            }
        }
        view.push(ViewNode::rectangle("loose", Vec2::ONE).at(Vec3::new(f32::from(step.loose_x), -4.0, 0.0)));
        view
    }

    #[allow(clippy::cast_possible_truncation)]
    fn q(v: f32) -> i32 {
        (v * 100.0).round() as i32
    }

    type InstSnapshot = Option<(u32, Option<i32>, Option<i32>)>;
    type NodeSnapshot = (Option<String>, [i32; 3], bool, bool, RenderLayers, bool, bool, InstSnapshot);

    fn snapshot(app: &mut App) -> BTreeMap<String, NodeSnapshot> {
        let pairs: Vec<_> = app.world().resource::<NodeEntities<SceneStep>>().iter().map(|(id, e)| (id.to_owned(), e)).collect();
        pairs
            .into_iter()
            .map(|(id, entity)| {
                let e = app.world().entity(entity);
                let parent = e.get::<ChildOf>().and_then(|c| app.world().get::<DragNode<SceneStep>>(c.parent()).map(|d| d.id().to_owned()));
                let t = e.get::<Transform>().copied().unwrap_or_default().translation;
                let inst = e.get::<InstancedBatchData>().map(|b| {
                    (b.instance_count, b.transforms.first().map(|tr| q(tr.col3.x)), b.properties.first().map(|pr| q(pr.color.w)))
                });
                (
                    id,
                    (
                        parent,
                        [q(t.x), q(t.y), q(t.z)],
                        e.get::<Visibility>().copied() != Some(Visibility::Hidden),
                        e.get::<Pickable>().copied() == Some(Pickable::IGNORE),
                        e.get::<RenderLayers>().cloned().unwrap_or_default(),
                        e.contains::<Mesh3d>(),
                        e.contains::<Mesh2d>(),
                        inst,
                    ),
                )
            })
            .collect()
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]

        #[test]
        fn memoized_sync_matches_unmemoized_reference_ecs_exactly(
            steps in prop::collection::vec(step_strategy(), 2..8),
        ) {
            let mut memo_base = base_app();
            let memo_batches = make_batch_table(&mut memo_base);
            let mut ref_base = base_app();
            let ref_batches = make_batch_table(&mut ref_base);

            let initial = steps[0].clone();
            let mut memo_app = finish_app(memo_base, DraggablePlugin::new(initial.clone(), move |s| build_oracle_view(s, &memo_batches, true)));
            let mut ref_app = finish_app(ref_base, DraggablePlugin::new(initial, move |s| build_oracle_view(s, &ref_batches, false)));

            for step in &steps {
                let rendering = if step.rendering_flat { Rendering::Flat } else { Rendering::Spatial };
                for app in [&mut memo_app, &mut ref_app] {
                    app.world_mut().resource_mut::<DraggableConfig<SceneStep>>().set_rendering(rendering);
                    app.world_mut().resource_mut::<DragModel<SceneStep>>().set_state(step.clone());
                    app.update();
                }
                prop_assert_eq!(snapshot(&mut memo_app), snapshot(&mut ref_app));
                let expected = memo_app.world().resource::<DragModel<SceneStep>>().view().len();
                let entities = memo_app.world().resource::<NodeEntities<SceneStep>>();
                prop_assert_eq!(entities.last_sync_visited() + entities.last_sync_skipped(), expected);
            }
        }
    }
}
