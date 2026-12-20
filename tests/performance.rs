//! Deterministic caching and allocation invariants for a crowded interface made of
//! `bevy_gradmesh` shapes: verifying compile-time-only branch rendering, single-build mesh and
//! material sharing, one-time scene construction, idle label skip, and stable entity reuse across
//! state transitions.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use bevy::asset::AssetPlugin;
use bevy::math::{Vec2, Vec3};
use bevy::prelude::*;
use bevy::transform::TransformPlugin;
use bevy::window::WindowEvent;
use bevy_composable_dragging::label::{Label, LabelMarker, LabelPlugin, LabelsResource};
use bevy_composable_dragging::ops::{closest, state};
use bevy_composable_dragging::{
    DragContext, DragModel, DragSpec, DraggablePlugin, NodeEntities, Pointer, View, ViewNode,
};
use bevy_gradmesh::{GradMeshMaterial, GradMeshMaterialPool};

/// Nodes of the interface, about the size of the kart editor's track.
const NODES: usize = 240;

/// Branches that `closest` evaluates for every pointer move.
const BRANCHES: usize = 20;

/// The state: how far the interface is shifted.
#[derive(Clone, Debug, PartialEq)]
struct Shift(usize);

fn build_view(shift: &Shift) -> View<Shift> {
    let mut view = View::new();
    for index in 0..NODES {
        let x = (index + shift.0) as f32 * 0.5;
        let node = if index % 3 == 0 {
            ViewNode::cuboid(format!("n{index}"), Vec3::splat(0.4), 0.05)
        } else {
            ViewNode::sphere(format!("n{index}"), 0.2)
        };
        view.push(node.at_xy(Vec2::new(x, (index % 7) as f32)));
    }
    view.push(
        ViewNode::sphere("held", 0.3)
            .at_xy(Vec2::new(shift.0 as f32 * 0.5, -2.0))
            .draggable(|| closest((0..BRANCHES).map(|index| state(Shift(index))))),
    );
    view
}

#[test]
fn a_pointer_move_over_many_branches_evaluates_without_rerendering() {
    static VIEW_RENDERS: AtomicUsize = AtomicUsize::new(0);
    fn counted_view(shift: &Shift) -> View<Shift> {
        VIEW_RENDERS.fetch_add(1, Ordering::Relaxed);
        build_view(shift)
    }

    const MOVES: usize = 50;
    VIEW_RENDERS.store(0, Ordering::Relaxed);
    let spec: DragSpec<Shift> = closest((0..BRANCHES).map(|index| state(Shift(index))));
    let context = DragContext::new(counted_view, "held".into(), Shift(0));
    let mut behavior = spec.compile(&context);

    let after_compile = VIEW_RENDERS.load(Ordering::Relaxed);
    assert_eq!(
        after_compile, BRANCHES,
        "each branch view should be rendered once at compile time"
    );

    let mut last_shift = 0_usize;
    for index in 0..MOVES {
        let frame = behavior(Pointer::from(Vec2::new(index as f32 * 0.4, -2.0)));
        assert!(frame.gap.is_finite());
        assert!(
            frame.drop_state.0 >= last_shift,
            "sweeping right must advance monotonically across branch targets"
        );
        last_shift = frame.drop_state.0;
    }

    assert_eq!(
        VIEW_RENDERS.load(Ordering::Relaxed),
        after_compile,
        "pointer moves across precompiled branches must trigger zero additional view renders"
    );
    assert_eq!(last_shift, BRANCHES - 1);
}

/// A headless app that draws `build_view` with `bevy_gradmesh` shapes, without a GPU.
fn app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        TransformPlugin,
        bevy::input::InputPlugin,
        DraggablePlugin::new(Shift(0), build_view).with_transition_duration(0.0),
    ))
    .add_message::<WindowEvent>();
    app.finish();
    app.cleanup();
    app.update();
    app
}

/// What the shown interface holds: the nodes, the meshes that were built for them, and the
/// gradmesh materials that something still refers to.
#[derive(Debug, PartialEq, Eq)]
struct Census {
    nodes: usize,
    meshes: usize,
    live_materials: usize,
}

fn census(app: &mut App) -> Census {
    let world = app.world_mut();
    let nodes = world.query::<&Name>().iter(world).count();
    let meshes = world.resource::<Assets<Mesh>>().len();
    let live_materials = world
        .resource::<GradMeshMaterialPool>()
        .live_len(world.resource::<Assets<GradMeshMaterial>>());
    Census {
        nodes,
        meshes,
        live_materials,
    }
}

#[test]
fn a_shown_interface_builds_each_shape_once_and_reuses_entities() {
    const FRAMES: usize = 120;
    let mut app = app();
    let warm = census(&mut app);
    assert_eq!(warm.nodes, NODES + 1, "every node has an entity");
    assert_eq!(
        warm.meshes, 3,
        "the cuboid, the small sphere and the held sphere are built once and shared by all nodes of that shape"
    );
    let initial_entities: HashMap<String, Entity> = {
        let lookup = app.world().resource::<NodeEntities<Shift>>();
        (0..NODES)
            .map(|i| {
                let id = format!("n{i}");
                let entity = lookup.get(&id).expect("node entity must exist");
                (id, entity)
            })
            .collect()
    };

    for frame in 0..FRAMES {
        app.world_mut()
            .resource_mut::<DragModel<Shift>>()
            .set_state(Shift(frame % BRANCHES));
        app.update();
    }

    let after = census(&mut app);
    assert_eq!(
        after, warm,
        "moving the interface builds no mesh and no material, and keeps every entity"
    );
    let lookup = app.world().resource::<NodeEntities<Shift>>();
    for (id, entity) in &initial_entities {
        assert_eq!(
            lookup.get(id),
            Some(*entity),
            "node `{id}` must reuse its existing entity across state changes"
        );
    }
}

/// A component that the app puts on every node with a scene.
#[derive(Component, Default, Clone)]
struct Tagged;

#[test]
fn scenes_are_built_when_a_node_appears_and_not_when_the_interface_moves() {
    static SCENE_BUILDS: AtomicUsize = AtomicUsize::new(0);
    fn tagged_view(shift: &Shift) -> View<Shift> {
        let mut view = View::new();
        for index in 0..NODES {
            view.push(
                ViewNode::sphere(format!("n{index}"), 0.2)
                    .at_xy(Vec2::new((index + shift.0) as f32 * 0.5, 0.0))
                    .with_scene(|| {
                        SCENE_BUILDS.fetch_add(1, Ordering::Relaxed);
                        bsn! { Tagged }
                    }),
            );
        }
        view
    }

    const FRAMES: usize = 120;
    SCENE_BUILDS.store(0, Ordering::Relaxed);
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        TransformPlugin,
        bevy::input::InputPlugin,
        DraggablePlugin::new(Shift(0), tagged_view).with_transition_duration(0.0),
    ))
    .add_message::<WindowEvent>();
    app.finish();
    app.cleanup();

    app.update();
    app.update();
    let warm = census(&mut app);
    let tagged = app.world_mut().query::<&Tagged>().iter(app.world()).count();
    assert_eq!(tagged, NODES, "every node got its scene");
    assert_eq!(
        SCENE_BUILDS.load(Ordering::Relaxed),
        NODES,
        "each node scene must be built exactly once on appearance"
    );

    for frame in 0..FRAMES {
        app.world_mut()
            .resource_mut::<DragModel<Shift>>()
            .set_state(Shift(frame % BRANCHES));
        app.update();
    }

    assert_eq!(census(&mut app), warm, "moving spawns and builds nothing");
    assert_eq!(
        SCENE_BUILDS.load(Ordering::Relaxed),
        NODES,
        "moving nodes must trigger zero additional scene builds"
    );
}

/// Labels that follow the nodes of the interface.
const LABELS: usize = 10_000;

fn labelled_view(shift: &Shift) -> View<Shift> {
    let mut view = View::new();
    for index in 0..LABELS {
        view.push(ViewNode::sphere(format!("n{index}"), 0.2).at_xy(Vec2::new(
            (index % 100 + shift.0) as f32 * 0.1,
            (index / 100) as f32 * 0.1,
        )));
    }
    view
}

#[test]
fn many_labels_skip_work_while_idle_and_reuse_entities_while_moving() {
    static LABEL_FN_CALLS: AtomicUsize = AtomicUsize::new(0);
    fn counted_labels(_state: &Shift, view: &View<Shift>) -> Vec<Label> {
        LABEL_FN_CALLS.fetch_add(1, Ordering::Relaxed);
        view.nodes()
            .iter()
            .map(|node| Label::new(format!("label-{}", node.id), "text", node.id.to_string()))
            .collect()
    }

    const FRAMES: usize = 20;
    LABEL_FN_CALLS.store(0, Ordering::Relaxed);
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        TransformPlugin,
        WindowPlugin::default(),
        bevy::input::InputPlugin,
        DraggablePlugin::new(Shift(0), labelled_view).with_transition_duration(0.0),
    ))
    .add_message::<WindowEvent>()
    .insert_resource(LabelsResource::<Shift>::new(counted_labels, 3))
    .add_plugins(LabelPlugin::<Shift>::default());
    app.add_systems(Startup, |mut commands: Commands| {
        commands.spawn((
            Camera3d::default(),
            Projection::Orthographic(OrthographicProjection::default_3d()),
            Transform::from_xyz(5.0, 5.0, 10.0),
        ));
    });
    app.finish();
    app.cleanup();
    app.update();
    app.update();

    let initial_entities: Vec<Entity> = app
        .world_mut()
        .query_filtered::<Entity, With<LabelMarker>>()
        .iter(app.world())
        .collect();
    assert_eq!(initial_entities.len(), LABELS, "every label has an entity");
    let calls_after_init = LABEL_FN_CALLS.load(Ordering::Relaxed);
    assert_eq!(calls_after_init, 1, "labels function runs once on startup");

    for _ in 0..FRAMES {
        app.update();
    }
    assert_eq!(
        LABEL_FN_CALLS.load(Ordering::Relaxed),
        calls_after_init,
        "idle frames must not re-invoke the labels function"
    );

    for frame in 1..=FRAMES {
        app.world_mut()
            .resource_mut::<DragModel<Shift>>()
            .set_state(Shift(frame % BRANCHES));
        app.update();
    }
    assert_eq!(
        LABEL_FN_CALLS.load(Ordering::Relaxed),
        calls_after_init + FRAMES,
        "labels function runs exactly once per state change"
    );
    let final_entities: Vec<Entity> = app
        .world_mut()
        .query_filtered::<Entity, With<LabelMarker>>()
        .iter(app.world())
        .collect();
    assert_eq!(
        final_entities, initial_entities,
        "moving labels must update existing Text2d entities in place without respawning"
    );
}
