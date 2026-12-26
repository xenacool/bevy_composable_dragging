//! Keeps Bevy entities in sync with the view of the [`DragModel`].

use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;

use bevy::camera::visibility::RenderLayers;
use bevy::ecs::entity::Entities;
use bevy::prelude::*;

use crate::core::{NodeId, ViewNode};
use crate::geometry::Geometry;
#[cfg(feature = "gradmesh")]
use crate::geometry::RenderConfig;
use crate::rendering::{NodeMaterial, Rendering};
use crate::runtime::config::DraggableConfig;
use crate::runtime::model::DragModel;
use crate::runtime::shapes::Looks;

/// Tracks declarative node visibility alongside temporary hiding while a dragged node is absent
/// from a speculative preview.
#[derive(Clone, Copy, PartialEq, Eq)]
struct NodeVisibility {
    declared: bool,
    hidden_by_preview: bool,
}

impl NodeVisibility {
    fn to_bevy(self) -> Visibility {
        if self.declared && !self.hidden_by_preview {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        }
    }
}

/// Marks the entity that renders the view node with the given id.
#[derive(Component)]
pub struct DragNode<S: 'static> {
    pub(crate) id: NodeId,
    parent: Option<NodeId>,
    geometry: Geometry,
    color: LinearRgba,
    #[cfg(feature = "gradmesh")]
    style: Option<bevy_gradmesh::Style>,
    /// The opacity the node was drawn with, multiplied through its ancestors.
    opacity: f32,
    casts_shadow: bool,
    /// Whether the pointer can hit the entity.
    pickable: bool,
    /// Declarative and preview-removal visibility state.
    visibility: NodeVisibility,
    /// The rendering mode the entity was drawn with.
    mode: Rendering,
    /// The render layer of the entity.
    layer: usize,
    /// How material components on the entity are managed.
    material: NodeMaterial,
    /// Whether the scene of the node is on the entity.
    scene: SceneState,
    state: PhantomData<fn() -> S>,
}

impl<S: 'static> DragNode<S> {
    /// Returns the view node id rendered by this entity.
    #[must_use]
    pub fn id(&self) -> &str {
        self.id.as_ref()
    }
}

/// Whether the scene of a node is on its entity.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SceneState {
    /// The settled view has no scene for the node yet, so there is none to apply.
    Waiting,
    /// The scene is on the entity.
    Applied,
}

/// Maximum number of idle, scene-free entities kept warm in [`NodeEntities`]'s recycle pool.
const MAX_POOLED_ENTITIES: usize = 256;

/// Maps node ids to the entities that render them, with an internal recycle pool for dynamic
/// views that add and remove scene-free node ids across frames.
#[derive(Resource)]
pub struct NodeEntities<S: 'static> {
    active: HashMap<NodeId, Entity>,
    pool: Vec<Entity>,
    marker: PhantomData<fn() -> S>,
}

impl<S> Default for NodeEntities<S> {
    fn default() -> Self {
        Self {
            active: HashMap::new(),
            pool: Vec::new(),
            marker: PhantomData,
        }
    }
}

impl<S: 'static> NodeEntities<S> {
    /// Looks up the ECS entity currently rendering `id` in O(1).
    #[must_use]
    pub fn get(&self, id: &str) -> Option<Entity> {
        self.active.get(id).copied()
    }

    /// Iterates over all `(node_id, entity)` pairs currently managed by the plugin.
    pub fn iter(&self) -> impl Iterator<Item = (&str, Entity)> {
        self.active.iter().map(|(id, entity)| (id.as_ref(), *entity))
    }

    /// Number of currently active tracked node entities.
    #[must_use]
    pub fn len(&self) -> usize {
        self.active.len()
    }

    /// Whether no active node entities are currently tracked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    /// Number of idle entities currently parked in the internal recycle pool.
    #[must_use]
    pub fn pooled_len(&self) -> usize {
        self.pool.len()
    }
}

/// The picking behavior of a node: hit as usual when pickable and declaratively visible, or
/// ignored by the pointer altogether.
fn pickable(pickable: bool, visible: bool) -> Pickable {
    if pickable && visible {
        Pickable::default()
    } else {
        Pickable::IGNORE
    }
}

/// Whether the gradient style of `node` differs from the one it was drawn with.
fn style_changed<S: 'static>(marker: &DragNode<S>, node: &ViewNode<S>) -> bool {
    #[cfg(feature = "gradmesh")]
    return marker.style != node.style;
    #[cfg(not(feature = "gradmesh"))]
    {
        let _ = (marker, node);
        false
    }
}

fn look_changed<S>(
    marker: &DragNode<S>,
    node: &ViewNode<S>,
    opacity: f32,
    mode: Rendering,
) -> bool {
    marker.geometry != node.geometry
        || marker.color != node.color
        || style_changed(marker, node)
        || (marker.opacity - opacity).abs() > f32::EPSILON
        || marker.casts_shadow != node.casts_shadow
        || marker.pickable != node.pickable
        || marker.mode != mode
        || marker.layer != node.layer
        || marker.material != node.material
}

#[expect(
    clippy::too_many_arguments,
    reason = "cohesive per-node ECS update helper factored out of sync_nodes"
)]
fn update_existing_node<S: Clone + Send + Sync + 'static>(
    commands: &mut Commands,
    looks: &mut Looks,
    settled: &HashMap<&str, &ViewNode<S>>,
    entity: Entity,
    marker: &mut DragNode<S>,
    transform: &mut Transform,
    node: &ViewNode<S>,
    opacity: f32,
    parent: Option<NodeId>,
    mode: Rendering,
    #[cfg(feature = "gradmesh")] render_config: RenderConfig,
    reparent: &mut Vec<(Entity, Option<NodeId>)>,
) {
    if *transform != node.transform {
        *transform = node.transform;
    }
    let visibility_changed =
        marker.visibility.hidden_by_preview || marker.visibility.declared != node.visible;
    if visibility_changed {
        let declared_changed = marker.visibility.declared != node.visible;
        marker.visibility = NodeVisibility {
            declared: node.visible,
            hidden_by_preview: false,
        };
        let mut entity_commands = commands.entity(entity);
        entity_commands.insert(marker.visibility.to_bevy());
        if declared_changed {
            entity_commands.insert(pickable(node.pickable, node.visible));
        }
    }
    // A node that first showed up in a preview the settled view has no scene for gets it once the
    // settled view has one, and what the engine writes is written over it again.
    if marker.scene == SceneState::Waiting
        && let Some(scene) = settled
            .get(node.id.as_ref())
            .and_then(|settled_node| settled_node.scene.as_ref())
    {
        let apply = scene();
        commands
            .entity(entity)
            .queue(move |mut entity: EntityWorldMut| apply(&mut entity))
            .insert(node.transform);
        marker.scene = SceneState::Applied;
    }
    if look_changed(marker, node, opacity, mode) {
        let mut entity_commands = commands.entity(entity);
        if marker.geometry != node.geometry || marker.mode != mode {
            looks.apply_mesh(&mut entity_commands, &node.geometry, mode);
        }
        if marker.layer != node.layer {
            entity_commands.insert(RenderLayers::layer(node.layer));
        }
        looks.sync_material(
            &mut entity_commands,
            Some(&marker.material),
            node,
            opacity,
            mode,
            #[cfg(feature = "gradmesh")]
            render_config,
        );
        marker.geometry.clone_from(&node.geometry);
        marker.color = node.color;
        marker.opacity = opacity;
        marker.casts_shadow = node.casts_shadow;
        if marker.pickable != node.pickable {
            entity_commands.insert(pickable(node.pickable, node.visible));
            marker.pickable = node.pickable;
        }
        marker.mode = mode;
        marker.layer = node.layer;
        marker.material.clone_from(&node.material);
        #[cfg(feature = "gradmesh")]
        marker.style.clone_from(&node.style);
    }
    if marker.parent != parent {
        marker.parent.clone_from(&parent);
        reparent.push((entity, parent));
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "cohesive node spawn/recycle helper factored out of sync_nodes"
)]
fn spawn_or_recycle_node<S: Clone + Send + Sync + 'static>(
    commands: &mut Commands,
    all_entities: &Entities,
    entities: &mut NodeEntities<S>,
    looks: &mut Looks,
    settled: &HashMap<&str, &ViewNode<S>>,
    node: &ViewNode<S>,
    opacity: f32,
    parent: Option<NodeId>,
    mode: Rendering,
    #[cfg(feature = "gradmesh")] render_config: RenderConfig,
    reparent: &mut Vec<(Entity, Option<NodeId>)>,
) {
    let scene = settled
        .get(node.id.as_ref())
        .and_then(|settled_node| settled_node.scene.as_ref());
    let next_visibility = NodeVisibility {
        declared: node.visible,
        hidden_by_preview: false,
    };
    let recycled = loop {
        let Some(candidate) = entities.pool.pop() else {
            break None;
        };
        if all_entities.contains(candidate) {
            break Some(candidate);
        }
    };
    let mut entity_commands = if let Some(entity) = recycled {
        commands.entity(entity)
    } else {
        commands.spawn_empty()
    };
    // The scene goes on first, so that what the engine writes is written over it.
    if let Some(scene) = scene {
        let apply = scene();
        entity_commands.queue(move |mut entity: EntityWorldMut| apply(&mut entity));
    }
    entity_commands.insert((
        Name::new(node.id.to_string()),
        node.transform,
        DragNode::<S> {
            id: node.id.clone(),
            parent: parent.clone(),
            geometry: node.geometry.clone(),
            color: node.color,
            #[cfg(feature = "gradmesh")]
            style: node.style.clone(),
            opacity,
            casts_shadow: node.casts_shadow,
            pickable: node.pickable,
            visibility: next_visibility,
            mode,
            layer: node.layer,
            material: node.material.clone(),
            scene: if scene.is_some() {
                SceneState::Applied
            } else {
                SceneState::Waiting
            },
            state: PhantomData,
        },
        next_visibility.to_bevy(),
        RenderLayers::layer(node.layer),
        pickable(node.pickable, node.visible),
    ));
    looks.apply_mesh(&mut entity_commands, &node.geometry, mode);
    looks.sync_material(
        &mut entity_commands,
        None,
        node,
        opacity,
        mode,
        #[cfg(feature = "gradmesh")]
        render_config,
    );
    let entity = entity_commands.id();
    entities.active.insert(node.id.clone(), entity);
    if parent.is_some() {
        reparent.push((entity, parent));
    }
}

fn retire_missing_nodes<S: Clone + Send + Sync + 'static>(
    commands: &mut Commands,
    entities: &mut NodeEntities<S>,
    nodes: &mut Query<(&mut DragNode<S>, &mut Transform)>,
    ids: &HashSet<&str>,
    dragged: Option<&str>,
) {
    // The entity being dragged keeps receiving pointer events, so it must outlive a preview that
    // removes its node (for example while hovering a trash bin). It is hidden instead.
    let mut to_despawn = Vec::new();
    let mut to_pool = Vec::new();
    let pooled_now = entities.pool.len();
    entities.active.retain(|id, entity| {
        if ids.contains(id.as_ref()) {
            return true;
        }
        if dragged == Some(id.as_ref()) {
            if let Ok((mut marker, _)) = nodes.get_mut(*entity)
                && !marker.visibility.hidden_by_preview
            {
                marker.visibility.hidden_by_preview = true;
                commands.entity(*entity).insert(Visibility::Hidden);
            }
            return true;
        }
        if let Ok((marker, _)) = nodes.get(*entity)
            && marker.scene == SceneState::Waiting
            && pooled_now + to_pool.len() < MAX_POOLED_ENTITIES
        {
            let mut entity_commands = commands.entity(*entity);
            // Detach before any former parent is despawned, remove `DragNode<S>` and `Name` so
            // active queries never match parked entities, and strip meshes/materials so unused
            // assets still free cleanly.
            entity_commands
                .remove::<(DragNode<S>, ChildOf, Name)>()
                .insert((Visibility::Hidden, Pickable::IGNORE));
            Looks::remove_mesh(&mut entity_commands);
            Looks::remove_managed_materials(&mut entity_commands);
            if let NodeMaterial::Custom(prev_custom) = &marker.material {
                prev_custom.remove(&mut entity_commands);
            }
            to_pool.push(*entity);
            return false;
        }
        to_despawn.push(*entity);
        false
    });
    entities.pool.extend(to_pool);
    for entity in to_despawn {
        // A node whose ancestor is removed too goes down with it, so its entity may already be gone.
        commands.entity(entity).try_despawn();
    }
}

/// Spawns, updates and despawns entities so they show the current view.
pub(crate) fn sync_nodes<S: Clone + Send + Sync + 'static>(
    mut commands: Commands,
    all_entities: &Entities,
    model: Res<DragModel<S>>,
    config: Option<Res<DraggableConfig<S>>>,
    mut entities: ResMut<NodeEntities<S>>,
    mut looks: Looks,
    mut nodes: Query<(&mut DragNode<S>, &mut Transform)>,
) {
    let config_changed =
        config.as_ref().is_some_and(DetectChanges::is_changed) || looks.global_config_changed();
    if !model.is_changed() && !config_changed {
        return;
    }
    let default_rendering =
        DraggableConfig::resolve_rendering(config.as_deref(), looks.global_rendering());
    #[cfg(feature = "gradmesh")]
    let render_config =
        DraggableConfig::resolve_render_config(config.as_deref(), looks.global_render_config());
    let view = model.view();
    let settled: HashMap<&str, &ViewNode<S>> = model
        .settled_view()
        .nodes()
        .iter()
        .map(|node| (node.id.as_ref(), node))
        .collect();
    let opacities = view.effective_opacities();
    let ids: HashSet<&str> = view.nodes().iter().map(|node| node.id.as_ref()).collect();
    let mut reparent: Vec<(Entity, Option<NodeId>)> = Vec::new();

    for node in view.nodes() {
        let opacity = opacities[node.id.as_ref()];
        let parent = node
            .parent
            .clone()
            .filter(|parent| ids.contains(parent.as_ref()));
        let mode = looks.mode_of(node.rendering, default_rendering);
        if let Some(entity) = entities.active.get(&node.id).copied() {
            if let Ok((mut marker, mut transform)) = nodes.get_mut(entity) {
                update_existing_node(
                    &mut commands,
                    &mut looks,
                    &settled,
                    entity,
                    &mut marker,
                    &mut transform,
                    node,
                    opacity,
                    parent,
                    mode,
                    #[cfg(feature = "gradmesh")]
                    render_config,
                    &mut reparent,
                );
            }
        } else {
            spawn_or_recycle_node(
                &mut commands,
                all_entities,
                &mut entities,
                &mut looks,
                &settled,
                node,
                opacity,
                parent,
                mode,
                #[cfg(feature = "gradmesh")]
                render_config,
                &mut reparent,
            );
        }
    }

    // Re-parenting happens before despawning/pooling so children of removed nodes are not despawned.
    for (entity, parent) in reparent {
        match parent.and_then(|parent| entities.active.get(&parent).copied()) {
            Some(parent) => commands.entity(entity).insert(ChildOf(parent)),
            None => commands.entity(entity).remove::<ChildOf>(),
        };
    }
    retire_missing_nodes(
        &mut commands,
        &mut entities,
        &mut nodes,
        &ids,
        model.dragged_node(),
    );
}

#[cfg(all(test, feature = "gradmesh"))]
mod tests {
    use bevy::asset::AssetPlugin;
    use bevy::scene::ScenePlugin;
    use bevy::sprite_render::{ColorMaterial, MeshMaterial2d};
    use bevy_gradmesh::{
        GradMeshMaterial, GradMeshMaterial2d, GradMeshMaterialPool, MixSpace, SdfMaterial2d,
    };

    use super::*;
    use crate::geometry::{MeshGeometry, RenderConfig};
    use crate::ui::sdf::PADDING;
    use crate::runtime::shapes::{MaterialCache, ShapeMeshes};
    use crate::core::View;

    fn app(rendering: Rendering) -> App {
        app_with(rendering, || {
            let mut view = View::new();
            view.push(ViewNode::rectangle("flat", Vec2::ONE));
            view.push(ViewNode::sphere("round", 0.5));
            view
        })
    }

    fn app_with(rendering: Rendering, build: fn() -> View<()>) -> App {
        let mut app = App::new();
        app.add_plugins(AssetPlugin::default())
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<GradMeshMaterial>()
            .init_asset::<ColorMaterial>()
            .init_asset::<GradMeshMaterial2d>()
            .init_asset::<SdfMaterial2d>()
            .init_resource::<GradMeshMaterialPool>()
            .init_resource::<ShapeMeshes>()
            .init_resource::<MaterialCache>()
            .init_resource::<RenderConfig>()
            .init_resource::<NodeEntities<()>>()
            .insert_resource(rendering)
            .insert_resource(DragModel::new((), move |()| build()))
            .add_systems(Update, sync_nodes::<()>);
        app.update();
        app
    }

    fn entity_of(app: &mut App, id: &str) -> Entity {
        let name = Name::new(id.to_string());
        app.world_mut()
            .query::<(Entity, &Name)>()
            .iter(app.world())
            .find_map(|(entity, candidate)| (*candidate == name).then_some(entity))
            .expect("the node is rendered")
    }

    fn sdf_material_of(app: &mut App, id: &str) -> SdfMaterial2d {
        let entity = entity_of(app, id);
        let handle = app
            .world()
            .entity(entity)
            .get::<MeshMaterial2d<SdfMaterial2d>>()
            .expect("the node uses SdfMaterial2d")
            .0
            .id();
        app.world()
            .resource::<Assets<SdfMaterial2d>>()
            .get(handle)
            .expect("the SDF material asset exists")
            .clone()
    }

    #[test]
    fn spatial_rendering_draws_3d_meshes() {
        let mut app = app(Rendering::Spatial);
        for id in ["flat", "round"] {
            let entity = entity_of(&mut app, id);
            let entity = app.world().entity(entity);
            assert!(entity.contains::<Mesh3d>());
            assert!(!entity.contains::<Mesh2d>());
        }
        let round = entity_of(&mut app, "round");
        assert!(
            app.world()
                .entity(round)
                .contains::<MeshMaterial3d<GradMeshMaterial>>()
        );
    }

    #[test]
    fn flat_rendering_draws_2d_meshes() {
        let mut app = app(Rendering::Flat);
        for id in ["flat", "round"] {
            let entity = entity_of(&mut app, id);
            let entity = app.world().entity(entity);
            assert!(entity.contains::<Mesh2d>());
            assert!(!entity.contains::<Mesh3d>());
        }
        let flat = entity_of(&mut app, "flat");
        let round = entity_of(&mut app, "round");
        assert!(
            app.world()
                .entity(flat)
                .contains::<MeshMaterial2d<GradMeshMaterial2d>>()
                || app
                    .world()
                    .entity(flat)
                    .contains::<MeshMaterial2d<ColorMaterial>>()
        );
        assert!(
            app.world()
                .entity(round)
                .contains::<MeshMaterial2d<GradMeshMaterial2d>>()
        );
    }

    #[derive(Component, Default, Clone)]
    struct Mark(u32);

    #[derive(Resource, Default)]
    struct Pings(u32);

    #[derive(EntityEvent)]
    struct Ping {
        entity: Entity,
    }

    fn counting_view(step: u32) -> View<u32> {
        View::new().with(
            ViewNode::sphere("box", 0.5)
                .at(Vec3::X * step as f32)
                .with_scene(|| {
                    bsn! {
                        Mark(0)
                        Transform::from_xyz(9.0, 9.0, 9.0)
                        on(|_: On<Ping>, mut pings: ResMut<Pings>| pings.0 += 1)
                    }
                }),
        )
    }

    fn scene_app() -> App {
        let mut app = App::new();
        app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default()))
            .add_plugins(ScenePlugin)
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<GradMeshMaterial>()
            .init_asset::<ColorMaterial>()
            .init_asset::<GradMeshMaterial2d>()
            .init_asset::<SdfMaterial2d>()
            .init_resource::<GradMeshMaterialPool>()
            .init_resource::<ShapeMeshes>()
            .init_resource::<MaterialCache>()
            .init_resource::<RenderConfig>()
            .init_resource::<NodeEntities<u32>>()
            .init_resource::<Pings>()
            .insert_resource(Rendering::Spatial)
            .insert_resource(DragModel::new(0_u32, |step| counting_view(*step)))
            .add_systems(Update, sync_nodes::<u32>);
        app.update();
        app
    }

    #[test]
    fn the_scene_of_a_node_goes_on_its_entity_below_what_the_engine_writes() {
        let mut app = scene_app();
        let entity = entity_of(&mut app, "box");
        let entity = app.world().entity(entity);
        assert!(entity.contains::<Mark>());
        assert_eq!(entity.get::<Transform>().unwrap().translation, Vec3::ZERO);
    }

    #[test]
    fn the_components_and_observers_of_a_scene_survive_every_change_of_state() {
        let mut app = scene_app();
        let entity = entity_of(&mut app, "box");
        app.world_mut().entity_mut(entity).insert(Mark(7));
        for step in 1..=10_u32 {
            app.world_mut()
                .resource_mut::<DragModel<u32>>()
                .set_state(step);
            app.update();
            assert_eq!(entity_of(&mut app, "box"), entity);
            let node = app.world().entity(entity);
            assert_eq!(node.get::<Mark>().unwrap().0, 7);
            assert_eq!(node.get::<Transform>().unwrap().translation.x, step as f32);
        }
        app.world_mut().trigger(Ping { entity });
        assert_eq!(app.world().resource::<Pings>().0, 1);
    }

    #[test]
    fn a_node_that_first_shows_in_a_preview_gets_its_scene_when_it_settles() {
        // The node has no scene until step 10, as if the state a drag would settle on did not
        // have it while the preview showed it.
        let late = |step: &u32| -> View<u32> {
            let node = ViewNode::sphere("late", 0.5);
            View::new().with(if *step >= 10 {
                node.with_scene(|| bsn! { Mark(1) })
            } else {
                node
            })
        };
        let mut app = scene_app();
        app.insert_resource(DragModel::new(0_u32, late));
        app.update();
        let entity = entity_of(&mut app, "late");
        assert!(!app.world().entity(entity).contains::<Mark>());
        app.world_mut()
            .resource_mut::<DragModel<u32>>()
            .set_state(10);
        app.update();
        assert_eq!(entity_of(&mut app, "late"), entity);
        assert!(app.world().entity(entity).contains::<Mark>());
    }

    #[test]
    fn a_scene_function_never_runs_for_a_view_that_is_only_evaluated() {
        let ghost = |step: &u32| -> View<u32> {
            View::new().with(
                ViewNode::sphere("ghost", 0.5)
                    .at(Vec3::X * *step as f32)
                    .with_scene(|| -> () { panic!("a preview built a scene") }),
            )
        };
        let (from, to) = (ghost(&0), ghost(&1));
        let blended = crate::lerp_views(&from, &to, 0.5);
        assert_eq!(blended.len(), 1);
        assert_eq!(from.rebind::<u8>().len(), 1);
    }

    #[test]
    fn a_node_in_a_cloned_state_preview_applies_its_scene_and_ghosts_do_not() {
        use crate::core::FloatingOptions;
        use crate::ops::{closest, state};

        let preview_view = |step: &u32| -> View<u32> {
            let mut view = View::new().with(
                ViewNode::sphere("handle", 0.5)
                    .at(Vec3::X * *step as f32)
                    .with_scene(|| bsn! { Mark(1) })
                    .draggable(|| {
                        closest([state(0_u32), state(1_u32)])
                            .with_floating_options(FloatingOptions::new().with_ghost(0.5))
                    }),
            );
            if *step == 1 {
                view.push(
                    ViewNode::group("preview-glyph")
                        .at(Vec3::X)
                        .with_scene(|| bsn! { Mark(42) }),
                );
            }
            view
        };

        let mut app = scene_app();
        app.insert_resource(DragModel::new(0_u32, preview_view));
        app.update();

        // Start a drag and move into the state(1) branch without dropping.
        {
            let mut model = app.world_mut().resource_mut::<DragModel<u32>>();
            model.set_transition_duration(0.0);
            assert!(model.begin_drag("handle", Vec3::ZERO));
            assert!(model.update_drag(Vec3::X));
        }
        app.update();

        let glyph = entity_of(&mut app, "preview-glyph");
        assert_eq!(
            app.world()
                .entity(glyph)
                .get::<Mark>()
                .map(|mark| mark.0),
            Some(42),
            "scene on a node introduced by a cloned state() preview must be applied during drag"
        );
        let ghost = entity_of(&mut app, "ghost-handle");
        assert!(
            !app.world().entity(ghost).contains::<Mark>(),
            "floating ghost copy must not duplicate app scene components"
        );
    }

    fn panel_view() -> View<()> {
        View::new().with(ViewNode::sdf(
            "panel",
            SdfMaterial2d::rect(Vec2::new(40.0, 20.0))
                .with_corner_radius(4.0)
                .with_padding(PADDING),
        ))
    }

    #[test]
    fn an_sdf_node_is_drawn_flat_on_a_quad_with_room_for_its_fringe() {
        let mut app = app_with(Rendering::Flat, panel_view);
        let entity = entity_of(&mut app, "panel");
        let entity = app.world().entity(entity);
        assert!(entity.contains::<MeshMaterial2d<SdfMaterial2d>>());
        assert!(!entity.contains::<MeshMaterial2d<ColorMaterial>>());
        let handle = entity.get::<Mesh2d>().unwrap().0.id();
        let mesh = app.world().resource::<Assets<Mesh>>().get(handle).unwrap();
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|positions| positions.as_float3())
            .unwrap();
        let width = positions.iter().map(|p| p[0]).fold(f32::MIN, f32::max)
            - positions.iter().map(|p| p[0]).fold(f32::MAX, f32::min);
        assert!((width - 44.0).abs() < 1e-4, "{width}");
    }

    #[test]
    fn an_sdf_node_preserves_its_material_colors_and_gradients() {
        fn styled_sdfs() -> View<()> {
            let teal = Color::srgb(0.1, 0.7, 0.65);
            let blue = Color::srgb(0.2, 0.35, 0.9);
            View::new()
                .with(ViewNode::sdf(
                    "linear",
                    SdfMaterial2d::rect(Vec2::new(190.0, 54.0))
                        .with_corner_radius(14.0)
                        .with_colors(teal, blue),
                ))
                .with(ViewNode::sdf(
                    "radial",
                    SdfMaterial2d::disc(30.0)
                        .with_colors(teal, blue)
                        .with_radial_gradient()
                        .with_mix_space(MixSpace::Oklch),
                ))
                .with(ViewNode::sdf(
                    "angular",
                    SdfMaterial2d::disc(30.0)
                        .with_colors(teal, blue)
                        .with_angular_gradient(0.5),
                ))
        }

        let mut app = app_with(Rendering::Flat, styled_sdfs);

        let linear = sdf_material_of(&mut app, "linear").uniform;
        assert!(linear.gradient.z >= 1.0, "{:?}", linear.gradient);
        assert!(
            linear.color.distance(Vec4::new(0.1, 0.7, 0.65, 1.0)) < 1e-5,
            "{:?}",
            linear.color
        );
        assert!(
            linear
                .secondary_color
                .distance(Vec4::new(0.2, 0.35, 0.9, 1.0))
                < 1e-5,
            "{:?}",
            linear.secondary_color
        );

        let radial = sdf_material_of(&mut app, "radial").uniform;
        assert!((radial.gradient.z - 2.0).abs() < 1e-5, "{:?}", radial.gradient);
        assert!(
            (radial.gradient.w - MixSpace::Oklch.gpu_code()).abs() < 1e-5,
            "{:?}",
            radial.gradient
        );

        let angular = sdf_material_of(&mut app, "angular").uniform;
        assert!(
            (angular.gradient.z - 3.0).abs() < 1e-5,
            "{:?}",
            angular.gradient
        );
        assert!((angular.gradient.x - 0.5).abs() < 1e-5, "{:?}", angular.gradient);
    }

    #[test]
    fn an_sdf_node_scales_both_material_alphas_by_effective_opacity() {
        fn faded_sdfs() -> View<()> {
            let from = Color::srgba(0.1, 0.7, 0.6, 0.8);
            let to = Color::srgba(0.2, 0.3, 0.9, 0.6);
            View::new()
                .with(
                    ViewNode::sdf(
                        "faded",
                        SdfMaterial2d::rect(Vec2::new(40.0, 20.0)).with_colors(from, to),
                    )
                    .with_opacity(0.5),
                )
                .with(ViewNode::group("group").with_opacity(0.5))
                .with(
                    ViewNode::sdf(
                        "child",
                        SdfMaterial2d::rect(Vec2::new(40.0, 20.0)).with_colors(
                            Color::srgba(0.1, 0.7, 0.6, 1.0),
                            Color::srgba(0.2, 0.3, 0.9, 1.0),
                        ),
                    )
                    .with_parent("group")
                    .with_opacity(0.5),
                )
        }

        let mut app = app_with(Rendering::Flat, faded_sdfs);

        let faded = sdf_material_of(&mut app, "faded").uniform;
        assert!(faded.gradient.z >= 1.0);
        assert!(
            faded.color.distance(Vec4::new(0.1, 0.7, 0.6, 0.4)) < 1e-5,
            "{:?}",
            faded.color
        );
        assert!(
            faded
                .secondary_color
                .distance(Vec4::new(0.2, 0.3, 0.9, 0.3))
                < 1e-5,
            "{:?}",
            faded.secondary_color
        );

        let child = sdf_material_of(&mut app, "child").uniform;
        assert!(child.gradient.z >= 1.0);
        assert!((child.color.w - 0.25).abs() < 1e-5, "{:?}", child.color);
        assert!(
            (child.secondary_color.w - 0.25).abs() < 1e-5,
            "{:?}",
            child.secondary_color
        );
    }

    #[test]
    fn with_color_on_an_sdf_node_overrides_the_material_and_updates_on_change() {
        use std::sync::atomic::{AtomicBool, Ordering};

        static OVERRIDE_WHITE: AtomicBool = AtomicBool::new(false);
        fn view() -> View<()> {
            let node = ViewNode::sdf(
                "badge",
                SdfMaterial2d::rect(Vec2::new(40.0, 20.0))
                    .with_colors(Color::srgb(0.9, 0.1, 0.2), Color::srgb(0.1, 0.2, 0.9)),
            );
            View::new().with(if OVERRIDE_WHITE.load(Ordering::Relaxed) {
                node.with_color(Color::WHITE).with_opacity(0.5)
            } else {
                node
            })
        }

        let mut app = app_with(Rendering::Flat, view);
        let initial = sdf_material_of(&mut app, "badge").uniform;
        assert!(initial.gradient.z >= 1.0, "{:?}", initial.gradient);
        assert!(initial.color.x > 0.8 && initial.color.z < 0.3);

        OVERRIDE_WHITE.store(true, Ordering::Relaxed);
        app.world_mut()
            .resource_mut::<DragModel<()>>()
            .set_state(());
        app.update();

        let updated = sdf_material_of(&mut app, "badge").uniform;
        assert!(updated.gradient.z.abs() < 1e-5, "{:?}", updated.gradient);
        assert!(
            updated.color.distance(Vec4::new(1.0, 1.0, 1.0, 0.5)) < 1e-5,
            "{:?}",
            updated.color
        );
        assert!(
            updated
                .secondary_color
                .distance(Vec4::new(1.0, 1.0, 1.0, 0.5))
                < 1e-5,
            "{:?}",
            updated.secondary_color
        );
    }

    #[test]
    fn blending_a_gradient_sdf_and_a_with_color_sdf_interpolates_smoothly() {
        fn blended_view() -> View<()> {
            let a = View::new().with(ViewNode::sdf(
                "badge",
                SdfMaterial2d::rect(Vec2::new(40.0, 20.0))
                    .with_colors(Color::srgb(1.0, 0.0, 0.0), Color::srgb(0.0, 1.0, 0.0)),
            ));
            let b = View::new().with(
                ViewNode::sdf("badge", SdfMaterial2d::rect(Vec2::new(40.0, 20.0)))
                    .with_color(Color::srgb(0.0, 0.0, 1.0)),
            );
            crate::lerp_views(&a, &b, 0.5)
        }

        let mut app = app_with(Rendering::Flat, blended_view);
        let mid = sdf_material_of(&mut app, "badge").uniform;
        assert!(
            mid.color.x > 0.1 && mid.color.z > 0.1 && mid.color.x < 0.95 && mid.color.z < 0.95,
            "{:?}",
            mid.color
        );
        assert!(
            mid.secondary_color.y > 0.1
                && mid.secondary_color.z > 0.1
                && mid.secondary_color.y < 0.95
                && mid.secondary_color.z < 0.95,
            "{:?}",
            mid.secondary_color
        );
    }

    #[test]
    fn a_long_animation_does_not_pile_up_gradient_materials() {
        use std::sync::atomic::{AtomicU32, Ordering};

        static STEP: AtomicU32 = AtomicU32::new(0);
        fn view() -> View<()> {
            let hue = STEP.load(Ordering::Relaxed) as f32;
            View::new().with(ViewNode::sphere("orb", 0.5).with_color(Color::hsl(
                hue * 3.0 % 360.0,
                0.8,
                0.5,
            )))
        }
        let mut app = app_with(Rendering::Spatial, view);
        for step in 1..=120 {
            STEP.store(step, Ordering::Relaxed);
            app.world_mut()
                .resource_mut::<DragModel<()>>()
                .set_state(());
            app.update();
        }
        app.update();
        let count = app.world().resource::<Assets<GradMeshMaterial>>().len();
        assert!(count <= 4, "{count} materials are alive");
        let orb = entity_of(&mut app, "orb");
        assert!(
            app.world()
                .entity(orb)
                .contains::<MeshMaterial3d<GradMeshMaterial>>()
        );
    }

    #[test]
    fn a_node_the_pointer_cannot_hit_ignores_it_and_can_change_its_mind() {
        use std::sync::atomic::{AtomicBool, Ordering};

        static HITTABLE: AtomicBool = AtomicBool::new(false);
        fn view() -> View<()> {
            View::new()
                .with(ViewNode::sphere("label", 0.5).pickable(HITTABLE.load(Ordering::Relaxed)))
        }
        let mut app = app_with(Rendering::Spatial, view);
        let label = entity_of(&mut app, "label");
        assert_eq!(app.world().get::<Pickable>(label), Some(&Pickable::IGNORE));
        HITTABLE.store(true, Ordering::Relaxed);
        app.world_mut()
            .resource_mut::<DragModel<()>>()
            .set_state(());
        app.update();
        assert_eq!(
            app.world().get::<Pickable>(label),
            Some(&Pickable::default())
        );
    }

    #[test]
    fn a_parent_and_its_child_can_leave_the_view_together() {
        use std::sync::atomic::{AtomicBool, Ordering};

        static GONE: AtomicBool = AtomicBool::new(false);
        fn view() -> View<()> {
            let mut view = View::new();
            if !GONE.load(Ordering::Relaxed) {
                for pair in 0..24 {
                    view.push(ViewNode::sphere(format!("parent{pair}"), 0.5));
                    view.push(
                        ViewNode::sphere(format!("child{pair}"), 0.25)
                            .with_parent(format!("parent{pair}")),
                    );
                }
            }
            view
        }
        let mut app = app_with(Rendering::Spatial, view);
        assert_eq!(
            app.world_mut()
                .query::<&DragNode<()>>()
                .iter(app.world())
                .count(),
            48
        );
        GONE.store(true, Ordering::Relaxed);
        app.world_mut()
            .resource_mut::<DragModel<()>>()
            .set_state(());
        app.update();
        app.update();
        assert_eq!(
            app.world_mut()
                .query::<&DragNode<()>>()
                .iter(app.world())
                .count(),
            0
        );
    }

    fn terrain_view() -> View<()> {
        let mut view = View::new();
        view.push(ViewNode::mesh(
            "terrain",
            MeshGeometry::new(Handle::default(), &Mesh::from(Rectangle::new(4.0, 4.0))),
        ));
        view
    }

    #[test]
    fn a_mesh_of_your_own_is_drawn_in_both_modes_with_the_gradient_material() {
        let mut spatial = app_with(Rendering::Spatial, terrain_view);
        let entity = entity_of(&mut spatial, "terrain");
        let entity = spatial.world().entity(entity);
        assert!(entity.contains::<Mesh3d>() && !entity.contains::<Mesh2d>());
        assert!(entity.contains::<MeshMaterial3d<GradMeshMaterial>>());

        let mut flat = app_with(Rendering::Flat, terrain_view);
        let entity = entity_of(&mut flat, "terrain");
        let entity = flat.world().entity(entity);
        assert!(entity.contains::<Mesh2d>() && !entity.contains::<Mesh3d>());
        assert!(entity.contains::<MeshMaterial2d<GradMeshMaterial2d>>());
    }

    #[test]
    fn a_mesh_of_your_own_is_drawn_with_its_own_asset_and_no_copy() {
        let mut shapes = ShapeMeshes::default();
        let mut meshes = Assets::<Mesh>::default();
        let geometry = MeshGeometry::add(&mut meshes, Mesh::from(Rectangle::new(1.0, 1.0)));
        let geometry = Geometry::Mesh(geometry);
        let Geometry::Mesh(own) = &geometry else {
            unreachable!("built as a mesh");
        };
        let spatial = shapes.get(&geometry, false, &mut meshes);
        let flat = shapes.get(&geometry, true, &mut meshes);
        assert_eq!(spatial.id(), own.handle().id(), "the asset of the app");
        assert_eq!(flat.id(), spatial.id(), "flat and spatial share it");
        assert_eq!(meshes.len(), 1, "nothing was built or copied");
    }

    fn hud_over_scene() -> View<()> {
        let mut view = View::new();
        view.push(ViewNode::sphere("scene", 0.5));
        view.push(ViewNode::disc("hud", 0.5).flat().on_layer(2));
        view.push(ViewNode::rectangle("hud-child", Vec2::ONE).with_parent("hud"));
        view
    }

    #[test]
    fn a_node_overrides_the_rendering_mode_of_the_plugin() {
        let mut app = app_with(Rendering::Spatial, hud_over_scene);
        let scene = entity_of(&mut app, "scene");
        let hud = entity_of(&mut app, "hud");
        let child = entity_of(&mut app, "hud-child");
        let world = app.world();
        assert!(world.entity(scene).contains::<Mesh3d>());
        assert!(!world.entity(scene).contains::<Mesh2d>());
        assert!(world.entity(hud).contains::<Mesh2d>());
        assert!(!world.entity(hud).contains::<Mesh3d>());
        assert!(
            world
                .entity(hud)
                .contains::<MeshMaterial2d<GradMeshMaterial2d>>()
        );
        assert!(
            !world
                .entity(hud)
                .contains::<MeshMaterial3d<GradMeshMaterial>>()
        );
        // A node without an override follows the plugin, whatever its parent does.
        assert!(world.entity(child).contains::<Mesh3d>());
    }

    #[test]
    fn a_flat_plugin_default_can_be_overridden_by_a_spatial_node() {
        fn view() -> View<()> {
            let mut view = View::new();
            view.push(ViewNode::sphere("flat", 0.5));
            view.push(ViewNode::sphere("solid", 0.5).spatial());
            view
        }
        let mut app = app_with(Rendering::Flat, view);
        let flat = entity_of(&mut app, "flat");
        let solid = entity_of(&mut app, "solid");
        assert!(app.world().entity(flat).contains::<Mesh2d>());
        assert!(app.world().entity(solid).contains::<Mesh3d>());
        assert!(!app.world().entity(solid).contains::<Mesh2d>());
    }

    #[test]
    fn nodes_get_the_render_layer_they_ask_for() {
        let mut app = app_with(Rendering::Spatial, hud_over_scene);
        for (id, layer) in [("scene", 0), ("hud", 2)] {
            let entity = entity_of(&mut app, id);
            assert_eq!(
                app.world().entity(entity).get::<RenderLayers>(),
                Some(&RenderLayers::layer(layer)),
                "{id}"
            );
        }
    }

    #[test]
    fn flat_and_spatial_nodes_of_one_shape_get_their_own_meshes() {
        fn view() -> View<()> {
            let mut view = View::new();
            view.push(ViewNode::sphere("a", 0.5));
            view.push(ViewNode::sphere("b", 0.5).flat());
            view
        }
        let mut app = app_with(Rendering::Spatial, view);
        let a = entity_of(&mut app, "a");
        let b = entity_of(&mut app, "b");
        let meshes = app.world().resource::<Assets<Mesh>>();
        let spatial = &app.world().entity(a).get::<Mesh3d>().unwrap().0;
        let flat = &app.world().entity(b).get::<Mesh2d>().unwrap().0;
        assert_ne!(spatial.id(), flat.id());
        assert!(meshes.contains(spatial.id()) && meshes.contains(flat.id()));
    }

    #[test]
    fn swapping_mesh_geometry_immediately_updates_aabb_and_mesh_ray_cast() {
        use bevy::camera::primitives::Aabb;
        use bevy::ecs::system::RunSystemOnce;
        use bevy::picking::mesh_picking::ray_cast::{
            MeshRayCast, MeshRayCastSettings, RayCastVisibility,
        };

        let mut app = App::new();
        app.add_plugins((AssetPlugin::default(), TransformPlugin))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<GradMeshMaterial>()
            .init_asset::<ColorMaterial>()
            .init_asset::<GradMeshMaterial2d>()
            .init_asset::<SdfMaterial2d>()
            .init_resource::<GradMeshMaterialPool>()
            .init_resource::<ShapeMeshes>()
            .init_resource::<MaterialCache>()
            .init_resource::<RenderConfig>()
            .init_resource::<NodeEntities<usize>>();

        let (small, large) = {
            let mut meshes = app.world_mut().resource_mut::<Assets<Mesh>>();
            (
                MeshGeometry::add(&mut meshes, Mesh::from(Rectangle::new(1.0, 1.0))),
                MeshGeometry::add(&mut meshes, Mesh::from(Rectangle::new(10.0, 10.0))),
            )
        };
        app.insert_resource(Rendering::Spatial)
            .insert_resource(DragModel::new(0_usize, move |step| {
                let geom = if *step == 1 {
                    large.clone()
                } else {
                    small.clone()
                };
                View::new().with(ViewNode::mesh("dynamic", geom))
            }))
            .add_systems(Update, sync_nodes::<usize>);

        let cast_at = |app: &mut App, x: f32| -> bool {
            let ray = Ray3d::new(Vec3::new(x, 0.0, 5.0), Dir3::NEG_Z);
            app.world_mut()
                .run_system_once(move |mut ray_cast: MeshRayCast| {
                    let settings =
                        MeshRayCastSettings::default().with_visibility(RayCastVisibility::Any);
                    !ray_cast.cast_ray(ray, &settings).is_empty()
                })
                .unwrap()
        };

        // Initial 1x1 mesh: AABB half_extents = (0.5, 0.5, 0.0), ray at x = 4.0 misses.
        app.update();
        let entity = entity_of(&mut app, "dynamic");
        let aabb = app.world().get::<Aabb>(entity).expect("Aabb inserted");
        assert!((aabb.half_extents.x - 0.5).abs() < 1e-4, "{aabb:?}");
        assert!(cast_at(&mut app, 0.2));
        assert!(!cast_at(&mut app, 4.0));

        // Swap to 10x10 mesh: AABB and MeshRayCast immediately cover x = 4.0.
        app.world_mut()
            .resource_mut::<DragModel<usize>>()
            .set_state(1);
        app.update();
        let aabb = app.world().get::<Aabb>(entity).expect("Aabb updated");
        assert!((aabb.half_extents.x - 5.0).abs() < 1e-4, "{aabb:?}");
        assert!(cast_at(&mut app, 4.0));

        // Swap back to 1x1 mesh: AABB shrinks back and x = 4.0 misses again.
        app.world_mut()
            .resource_mut::<DragModel<usize>>()
            .set_state(2);
        app.update();
        let aabb = app.world().get::<Aabb>(entity).expect("Aabb shrunk");
        assert!((aabb.half_extents.x - 0.5).abs() < 1e-4, "{aabb:?}");
        assert!(!cast_at(&mut app, 4.0));
    }

    #[derive(Asset, TypePath, bevy::render::render_resource::AsBindGroup, Debug, Clone)]
    struct TestCustomMaterial {
        #[uniform(0)]
        tint: Vec4,
    }

    impl Material for TestCustomMaterial {}

    #[test]
    fn proxy_and_invisible_nodes_omit_materials_and_preserve_child_opacity() {
        use bevy::camera::primitives::Aabb;
        use bevy::light::NotShadowCaster;

        fn view() -> View<()> {
            View::new()
                .with(
                    ViewNode::proxy("proxy", Geometry::Rectangle)
                        .scaled_xy(Vec2::splat(4.0)),
                )
                .with(
                    ViewNode::sphere("anchor", 1.0)
                        .invisible()
                        .pickable(false),
                )
                .with(
                    ViewNode::sdf(
                        "gizmo-handle",
                        SdfMaterial2d::disc(10.0).with_color(Color::srgba(1.0, 0.2, 0.2, 1.0)),
                    )
                    .with_parent("anchor"),
                )
        }

        let mut app = app_with(Rendering::Spatial, view);

        let proxy = entity_of(&mut app, "proxy");
        let proxy_ref = app.world().entity(proxy);
        assert!(proxy_ref.contains::<Mesh3d>());
        assert!(proxy_ref.contains::<Aabb>());
        assert!(proxy_ref.contains::<NotShadowCaster>());
        assert_eq!(proxy_ref.get::<Pickable>(), Some(&Pickable::default()));
        assert!(!proxy_ref.contains::<MeshMaterial3d<StandardMaterial>>());
        assert!(!proxy_ref.contains::<MeshMaterial3d<GradMeshMaterial>>());

        let anchor = entity_of(&mut app, "anchor");
        let anchor_ref = app.world().entity(anchor);
        assert!(anchor_ref.contains::<Mesh3d>());
        assert!(anchor_ref.contains::<NotShadowCaster>());
        assert_eq!(anchor_ref.get::<Pickable>(), Some(&Pickable::IGNORE));
        assert!(!anchor_ref.contains::<MeshMaterial3d<StandardMaterial>>());
        assert!(!anchor_ref.contains::<MeshMaterial3d<GradMeshMaterial>>());

        // Child handle under invisible anchor keeps full 1.0 effective opacity!
        let handle = sdf_material_of(&mut app, "gizmo-handle").uniform;
        assert!((handle.color.w - 1.0).abs() < 1e-5, "{:?}", handle.color);
    }

    #[test]
    fn custom_material_and_without_material_survive_sync_and_transitions() {
        let mut app = scene_app();
        app.init_asset::<TestCustomMaterial>();
        let (mat_a, mat_b, mat_scene) = {
            let mut custom = app.world_mut().resource_mut::<Assets<TestCustomMaterial>>();
            (
                custom.add(TestCustomMaterial { tint: Vec4::X }),
                custom.add(TestCustomMaterial { tint: Vec4::Y }),
                custom.add(TestCustomMaterial { tint: Vec4::Z }),
            )
        };
        let (mat_a_view, mat_b_view, mat_scene_view) =
            (mat_a.clone(), mat_b.clone(), mat_scene.clone());

        app.insert_resource(DragModel::new(0_u32, move |step| {
            let typed = match *step {
                0 => ViewNode::sphere("typed", 0.5).with_material(mat_a_view.clone()),
                1 => ViewNode::sphere("typed", 0.5).with_material(mat_b_view.clone()),
                2 => ViewNode::sphere("typed", 0.5),
                _ => ViewNode::sphere("typed", 0.5).invisible(),
            };
            let scene_handle = mat_scene_view.clone();
            let external = ViewNode::sphere("external", 0.5)
                .at(Vec3::X * *step as f32)
                .without_material()
                .with_scene(move || {
                    type CustomMeshMat = MeshMaterial3d<TestCustomMaterial>;
                    let h = scene_handle.clone();
                    bsn! { CustomMeshMat({ h }) }
                });
            View::new().with(typed).with(external)
        }));
        app.update();

        let typed = entity_of(&mut app, "typed");
        let external = entity_of(&mut app, "external");
        assert_eq!(
            app.world()
                .get::<MeshMaterial3d<TestCustomMaterial>>(typed)
                .map(|m| m.0.id()),
            Some(mat_a.id())
        );
        assert!(
            !app.world()
                .entity(typed)
                .contains::<MeshMaterial3d<GradMeshMaterial>>()
        );
        assert_eq!(
            app.world()
                .get::<MeshMaterial3d<TestCustomMaterial>>(external)
                .map(|m| m.0.id()),
            Some(mat_scene.id())
        );
        assert!(
            !app.world()
                .entity(external)
                .contains::<MeshMaterial3d<GradMeshMaterial>>()
        );

        // Step 1: typed custom material handle updates reactively; external scene material stays intact.
        app.world_mut()
            .resource_mut::<DragModel<u32>>()
            .set_state(1);
        app.update();
        assert_eq!(
            app.world()
                .get::<MeshMaterial3d<TestCustomMaterial>>(typed)
                .map(|m| m.0.id()),
            Some(mat_b.id())
        );
        assert_eq!(
            app.world()
                .get::<MeshMaterial3d<TestCustomMaterial>>(external)
                .map(|m| m.0.id()),
            Some(mat_scene.id())
        );

        // Step 2: switching typed node back to engine-managed removes TestCustomMaterial.
        app.world_mut()
            .resource_mut::<DragModel<u32>>()
            .set_state(2);
        app.update();
        assert!(
            !app.world()
                .entity(typed)
                .contains::<MeshMaterial3d<TestCustomMaterial>>()
        );
        assert!(
            app.world()
                .entity(typed)
                .contains::<MeshMaterial3d<GradMeshMaterial>>()
        );

        // Step 3: switching from Managed to invisible removes GradMeshMaterial cleanly.
        app.world_mut()
            .resource_mut::<DragModel<u32>>()
            .set_state(3);
        app.update();
        assert!(
            !app.world()
                .entity(typed)
                .contains::<MeshMaterial3d<GradMeshMaterial>>()
        );
    }

    #[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
    struct SceneTag(u32);

    #[test]
    fn public_lookup_and_declarative_visibility_preserve_scene_components() {
        let mut app = App::new();
        app.add_plugins((AssetPlugin::default(), ScenePlugin))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<GradMeshMaterial>()
            .init_asset::<ColorMaterial>()
            .init_asset::<GradMeshMaterial2d>()
            .init_asset::<SdfMaterial2d>()
            .init_resource::<GradMeshMaterialPool>()
            .init_resource::<ShapeMeshes>()
            .init_resource::<MaterialCache>()
            .init_resource::<RenderConfig>()
            .init_resource::<NodeEntities<bool>>()
            .insert_resource(Rendering::Spatial)
            .insert_resource(DragModel::new(true, |&shown| {
                View::new().with(
                    ViewNode::rectangle("panel", Vec2::ONE)
                        .visible(shown)
                        .with_scene(|| bsn! { SceneTag(7) }),
                )
            }))
            .add_systems(Update, sync_nodes::<bool>);

        app.update();
        let entity = app
            .world()
            .resource::<NodeEntities<bool>>()
            .get("panel")
            .expect("O(1) entity lookup");
        assert_eq!(app.world().resource::<NodeEntities<bool>>().len(), 1);
        assert!(!app.world().resource::<NodeEntities<bool>>().is_empty());
        assert_eq!(
            app.world()
                .resource::<NodeEntities<bool>>()
                .iter()
                .collect::<Vec<_>>(),
            vec![("panel", entity)]
        );
        assert_eq!(
            app.world().get::<DragNode<bool>>(entity).unwrap().id(),
            "panel"
        );
        assert_eq!(
            *app.world().get::<Visibility>(entity).unwrap(),
            Visibility::Inherited
        );
        assert_eq!(app.world().get::<SceneTag>(entity), Some(&SceneTag(7)));

        // Mutate the scene component externally, then hide via `visible(false)`: entity must NOT despawn.
        app.world_mut().get_mut::<SceneTag>(entity).unwrap().0 = 42;
        app.world_mut()
            .resource_mut::<DragModel<bool>>()
            .set_state(false);
        app.update();

        let hidden_entity = app
            .world()
            .resource::<NodeEntities<bool>>()
            .get("panel")
            .expect("hidden entity stays alive");
        assert_eq!(hidden_entity, entity);
        assert_eq!(
            *app.world().get::<Visibility>(entity).unwrap(),
            Visibility::Hidden
        );
        assert_eq!(*app.world().get::<Pickable>(entity).unwrap(), Pickable::IGNORE);
        assert_eq!(app.world().get::<SceneTag>(entity), Some(&SceneTag(42)));

        // Restoring `visible(true)` keeps the same entity, restores picking, and keeps scene state.
        app.world_mut()
            .resource_mut::<DragModel<bool>>()
            .set_state(true);
        app.update();
        assert_eq!(
            app.world().resource::<NodeEntities<bool>>().get("panel"),
            Some(entity)
        );
        assert_eq!(
            *app.world().get::<Visibility>(entity).unwrap(),
            Visibility::Inherited
        );
        assert_eq!(
            *app.world().get::<Pickable>(entity).unwrap(),
            Pickable::default()
        );
        assert_eq!(app.world().get::<SceneTag>(entity), Some(&SceneTag(42)));
    }

    #[test]
    fn dynamic_views_recycle_scene_free_entities_without_leaking_with_scene_components() {
        let mut app = App::new();
        app.add_plugins((AssetPlugin::default(), ScenePlugin))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<GradMeshMaterial>()
            .init_asset::<ColorMaterial>()
            .init_asset::<GradMeshMaterial2d>()
            .init_asset::<SdfMaterial2d>()
            .init_resource::<GradMeshMaterialPool>()
            .init_resource::<ShapeMeshes>()
            .init_resource::<MaterialCache>()
            .init_resource::<RenderConfig>()
            .init_resource::<NodeEntities<u32>>()
            .insert_resource(Rendering::Spatial)
            .insert_resource(DragModel::new(0_u32, |&epoch| {
                let mut view = View::new();
                for i in 0..8 {
                    let id = format!("cell-{epoch}-{i}");
                    let node = ViewNode::rectangle(id, Vec2::ONE).at_xy(Vec2::new(i as f32, 0.0));
                    // Epoch 1 attaches a `with_scene` component to node 0 only.
                    if epoch == 1 && i == 0 {
                        view.push(node.with_scene(|| bsn! { SceneTag(99) }));
                    } else {
                        view.push(node);
                    }
                }
                view
            }))
            .add_systems(Update, sync_nodes::<u32>);

        app.update();
        let epoch0_entities: HashSet<Entity> = app
            .world()
            .resource::<NodeEntities<u32>>()
            .iter()
            .map(|(_, e)| e)
            .collect();
        assert_eq!(epoch0_entities.len(), 8);
        assert_eq!(app.world().resource::<NodeEntities<u32>>().pooled_len(), 0);

        // Switching to a completely different set of 8 IDs reuses the pooled entities rather than
        // growing the world with fresh spawns.
        for epoch in 1..=2_u32 {
            app.world_mut()
                .resource_mut::<DragModel<u32>>()
                .set_state(epoch);
            app.update();
        }
        let epoch2_entities: HashSet<Entity> = app
            .world()
            .resource::<NodeEntities<u32>>()
            .iter()
            .map(|(_, e)| e)
            .collect();
        assert_eq!(
            epoch2_entities, epoch0_entities,
            "epoch 2 must reuse all 8 parked epoch-0 entities"
        );
        for epoch in 3..=5_u32 {
            app.world_mut()
                .resource_mut::<DragModel<u32>>()
                .set_state(epoch);
            app.update();
        }
        let active_entities: Vec<Entity> = app
            .world()
            .resource::<NodeEntities<u32>>()
            .iter()
            .map(|(_, e)| e)
            .collect();
        assert_eq!(active_entities.len(), 8);
        // None of the epoch-5 recycled entities may carry leaked `SceneTag(99)` from epoch 1.
        for entity in &active_entities {
            assert!(
                app.world().get::<SceneTag>(*entity).is_none(),
                "with_scene component must never leak into recycled entity"
            );
        }
        // Active `DragNode<u32>` count equals the active view count (parked entities drop `DragNode`),
        // and total active + pooled entities stays bounded at <= 16 across 48 logical IDs.
        let active_drag_nodes = app
            .world_mut()
            .query::<&DragNode<u32>>()
            .iter(app.world())
            .count();
        assert_eq!(active_drag_nodes, 8);
        let pooled = app.world().resource::<NodeEntities<u32>>().pooled_len();
        assert!(
            pooled > 0 && active_drag_nodes + pooled <= 16,
            "entity pool should reuse and bound total entities: active={active_drag_nodes}, pooled={pooled}"
        );
    }

    #[test]
    fn non_gradmesh_materials_are_pooled_and_freed_on_despawn() {
        use crate::SdfShape;
        use bevy_gradmesh::Style;

        let mut app = App::new();
        app.add_plugins(AssetPlugin::default())
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<GradMeshMaterial>()
            .init_asset::<ColorMaterial>()
            .init_asset::<GradMeshMaterial2d>()
            .init_asset::<SdfMaterial2d>()
            .init_resource::<GradMeshMaterialPool>()
            .init_resource::<ShapeMeshes>()
            .init_resource::<MaterialCache>()
            .init_resource::<RenderConfig>()
            .init_resource::<NodeEntities<usize>>()
            .insert_resource(Rendering::Spatial)
            .insert_resource(DragModel::new(100_usize, |&count| {
                let mut view = View::new();
                let color = Color::srgb(0.2, 0.6, 0.9);
                let style = Style::opaque(color);
                let sdf = SdfShape::rect(Vec2::ONE).with_color(color);
                for i in 0..count {
                    view.push(
                        ViewNode::rectangle(format!("flat3d-{i}"), Vec2::ONE)
                            .with_color(color),
                    );
                    view.push(
                        ViewNode::rectangle(format!("flat2d-{i}"), Vec2::ONE)
                            .flat()
                            .with_color(color),
                    );
                    view.push(
                        ViewNode::sphere(format!("grad2d-{i}"), 0.5)
                            .flat()
                            .with_style(style.clone()),
                    );
                    view.push(ViewNode::sdf(format!("sdf2d-{i}"), sdf.clone()));
                }
                view
            }))
            .add_systems(Update, sync_nodes::<usize>);

        // 100 identical nodes of each kind must allocate exactly 1 asset per material type.
        app.update();
        assert_eq!(
            app.world().resource::<Assets<StandardMaterial>>().len(),
            1,
            "100 identical 3D flat nodes share 1 StandardMaterial"
        );
        assert_eq!(
            app.world().resource::<Assets<ColorMaterial>>().len(),
            1,
            "100 identical 2D flat nodes share 1 ColorMaterial"
        );
        assert_eq!(
            app.world().resource::<Assets<GradMeshMaterial2d>>().len(),
            1,
            "100 identical 2D gradient nodes share 1 GradMeshMaterial2d"
        );
        assert_eq!(
            app.world().resource::<Assets<SdfMaterial2d>>().len(),
            1,
            "100 identical SDF nodes share 1 SdfMaterial2d"
        );

        // Despawning all nodes must free every cached material (weak AssetId caching, zero leaks).
        app.world_mut()
            .resource_mut::<DragModel<usize>>()
            .set_state(0);
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Assets<StandardMaterial>>().len(), 0);
        assert_eq!(app.world().resource::<Assets<ColorMaterial>>().len(), 0);
        assert_eq!(app.world().resource::<Assets<GradMeshMaterial2d>>().len(), 0);
        assert_eq!(app.world().resource::<Assets<SdfMaterial2d>>().len(), 0);

        // Spawning again after cleanup rebuilds cleanly (no dangling handle reuse).
        app.world_mut()
            .resource_mut::<DragModel<usize>>()
            .set_state(5);
        app.update();
        assert_eq!(app.world().resource::<Assets<StandardMaterial>>().len(), 1);
        assert_eq!(app.world().resource::<Assets<ColorMaterial>>().len(), 1);
        assert_eq!(app.world().resource::<Assets<GradMeshMaterial2d>>().len(), 1);
        assert_eq!(app.world().resource::<Assets<SdfMaterial2d>>().len(), 1);
    }
}
