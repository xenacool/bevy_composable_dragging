//! Core scene view, drag contract, and [`DragSpec`] combinators.
//!
//! [`View`], [`ViewNode`], [`DragSpec`], [`DragContext`], [`DragBehavior`], [`Frame`], and
//! [`Chaining`] form one mutually recursive data model: a view node may carry a drag factory
//! producing a [`DragSpec`], which compiles against a [`DragContext`] into a [`DragBehavior`]
//! yielding [`Frame`]s that hold the preview [`View`] and optional [`Chaining`]. Keeping them in
//! one cohesive module eliminates cross-module recursion while exposing a flat crate-root API.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

use bevy::color::LinearRgba;
use bevy::ecs::error::BevyError;
use bevy::math::{Quat, Vec2, Vec3};
use bevy::prelude::{Color, EntityWorldMut, Ray3d, Scene, Transform};
use bevy::scene::EntityWorldMutSceneExt;
#[cfg(feature = "gradmesh")]
use bevy_gradmesh::{SdfMaterial2d, Shape, ShapeDetail, Style};

#[cfg(feature = "pbr")]
use crate::geometry::MeshGeometry;
use crate::geometry::{Geometry, intersect, ray_point_distance_sq, to_local};
use crate::owned::owned_fn;
#[cfg(feature = "pbr")]
use crate::rendering::CustomMaterial;
use crate::rendering::{NodeMaterial, Rendering};
use crate::space::{DragSpace, Pointer};

#[cfg(test)]
mod tests;

/// What a node does when it exists in only one of the two views that are blended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Presence {
    /// Fades in or out by scaling its opacity, and is dropped once it is invisible. This is what
    /// Dragology does with elements that exist in one state only.
    #[default]
    Fade,
    /// Switches at the midpoint of the blend.
    Pop,
    /// Grows from (or shrinks into) the node with the given id: scale zero and opacity zero at
    /// that node's transform, as `dragologyEmergeFrom` does.
    Emerge {
        /// The node the node emerges from.
        from: NodeId,
    },
}

/// The render layer for gizmo handles. They sit on this layer so they are always picked first,
/// even when scene geometry covers them. A camera that shows the scene should also show this
/// layer, which the plugin does by default.
pub const GIZMO_LAYER: usize = 31;

/// The radius of the sphere that stands in for a group, which is never seen.
#[cfg(feature = "gradmesh")]
const GROUP_RADIUS: f32 = 1e-3;

/// The stable, globally unique identifier that matches a node across different views.
pub type NodeId = Cow<'static, str>;

/// What puts the scene of a node on its entity, built from the scene function of
/// [`ViewNode::with_scene`].
pub(crate) type SceneApplier = Box<dyn FnOnce(&mut EntityWorldMut) -> Result<(), BevyError> + Send>;

/// Lazily builds the scene of a node, so the scene function only runs for a node that appears
/// in the shown world and never for a speculative view.
pub(crate) type SceneFactory = Box<dyn Fn() -> SceneApplier + Send + Sync>;

/// A single element of a [`View`].
///
/// A clone has everything but the drag factory, which has one owner: a drag starts from the view
/// a state renders, never from a copy of it.
pub struct ViewNode<S> {
    /// Identifies this node across views.
    pub id: NodeId,
    /// The node this one is positioned relative to, if any.
    pub parent: Option<NodeId>,
    /// Position, rotation and scale relative to the parent (or the world without a parent).
    pub transform: Transform,
    /// The color the node is drawn with.
    pub color: LinearRgba,
    /// The gradient style of the node, used by the gradient shapes instead of a gradient derived
    /// from [`color`](Self::color).
    ///
    /// When two views are blended, nodes that both have a style blend them with `Style::lerp`
    /// from `bevy_gradmesh`. A node without a style takes part with the gradient derived from
    /// its color.
    #[cfg(feature = "gradmesh")]
    pub style: Option<Style>,
    /// The geometry the node is drawn with.
    pub geometry: Geometry,
    /// How opaque the node is, from `0.0` to `1.0`. Like in SVG, the opacity of a node is
    /// multiplied into the opacity of its children.
    pub opacity: f32,
    /// What happens to the node when it exists in only one of two blended views.
    pub presence: Presence,
    /// How far past its target the position, rotation and scale of the node run when an
    /// animation brings it there, as a fraction of the distance travelled, before they settle
    /// back onto it. `0.0` is the plain ease-out of the other nodes.
    pub overshoot: f32,
    /// Whether the node casts shadows.
    pub casts_shadow: bool,
    /// Whether the pointer can hit the node. A node that it cannot hit never takes a press and
    /// never covers the nodes behind it, so decorations such as labels let presses through.
    pub pickable: bool,
    /// Whether the node (and its descendants) is visible. Setting this to `false` hides the
    /// entity via `Visibility::Hidden` without despawning it or losing `with_scene` state, and
    /// excludes it from [`View::hit_test_in`] and [`View::world_bounds`].
    pub visible: bool,
    /// How the node is drawn, or `None` for the default of the plugin (see [`Rendering`]).
    pub rendering: Option<Rendering>,
    /// The render layer of the node. A camera only draws, and a press from it only picks, the
    /// nodes on its own layers. Layer `0` is the default layer of Bevy cameras.
    pub layer: usize,
    /// The drag behavior attached to this node, if it can be dragged.
    #[allow(clippy::type_complexity)]
    pub(crate) drag: Option<Box<dyn Fn(&S) -> DragSpec<S> + Send + Sync>>,
    /// The space a drag of this node happens in. `None` uses the default space of the scene
    /// (see `DragPlane`).
    pub drag_space: Option<DragSpace>,
    /// Whether clicking without holding locks a drag on this node until the next click. `None`
    /// inherits the default of the model or plugin.
    pub click_lock: Option<bool>,
    /// How the renderer manages material components on this node's entity.
    pub(crate) material: NodeMaterial,
    /// The scene of the app that goes on the entity of the node when the node first appears (see
    /// [`with_scene`](Self::with_scene)).
    pub(crate) scene: Option<SceneFactory>,
}

impl<S> Clone for ViewNode<S> {
    fn clone(&self) -> Self {
        self.rebind()
    }
}

impl<S> ViewNode<S> {
    /// Creates a white node with an identity transform.
    pub fn new(id: impl Into<NodeId>, geometry: impl Into<Geometry>) -> Self {
        Self {
            id: id.into(),
            parent: None,
            transform: Transform::IDENTITY,
            color: LinearRgba::WHITE,
            #[cfg(feature = "gradmesh")]
            style: None,
            geometry: geometry.into(),
            opacity: 1.0,
            presence: Presence::default(),
            overshoot: 0.0,
            casts_shadow: true,
            pickable: true,
            visible: true,
            rendering: None,
            layer: 0,
            drag: None,
            drag_space: None,
            click_lock: None,
            material: NodeMaterial::Managed,
            scene: None,
        }
    }

    /// Creates a picking-only proxy node that participates in transforms, hierarchy, and mesh
    /// picking without attaching any material component, casting shadows, or zeroing the opacity
    /// inherited by child nodes (such as [`Gizmo`](crate::gizmo::Gizmo) handles).
    #[must_use]
    pub fn proxy(id: impl Into<NodeId>, geometry: impl Into<Geometry>) -> Self {
        Self::new(id, geometry).invisible()
    }

    /// Creates a rectangle of the given size.
    pub fn rectangle(id: impl Into<NodeId>, size: Vec2) -> Self {
        let mut node = Self::new(id, Geometry::Rectangle);
        node.transform.scale = size.extend(1.0);
        node
    }

    /// Creates a circle of the given diameter.
    pub fn circle(id: impl Into<NodeId>, diameter: f32) -> Self {
        let mut node = Self::new(id, Geometry::Circle);
        node.transform.scale = Vec3::new(diameter, diameter, 1.0);
        node
    }

    /// Creates a node drawn with a mesh of your own, at the dimensions of the mesh.
    #[cfg(feature = "pbr")]
    pub fn mesh(id: impl Into<NodeId>, mesh: MeshGeometry) -> Self {
        Self::new(id, Geometry::Mesh(mesh))
    }

    /// Creates a node drawn with any `bevy_gradmesh` shape, at the dimensions of the shape.
    #[cfg(feature = "gradmesh")]
    pub fn grad(id: impl Into<NodeId>, shape: Shape) -> Self {
        Self::new(id, Geometry::Grad(shape))
    }

    /// Creates a flat node drawn from a signed distance field, at the dimensions of the shape.
    /// It is meant for a `Camera2d`, so it is flat by default.
    ///
    /// The material's own colors, gradient and mix space are preserved as given, with node and
    /// ancestor opacity applied to both color channels; calling [`with_color`](Self::with_color)
    /// overrides the material with a single flat color.
    #[cfg(feature = "gradmesh")]
    pub fn sdf(id: impl Into<NodeId>, material: SdfMaterial2d) -> Self {
        Self::new(id, Geometry::Sdf(material)).flat()
    }

    /// Creates a node that draws nothing and takes no presses, to hang other nodes from and
    /// move them together. Unlike a node with zero [`opacity`](Self::opacity), which hides its
    /// children as well, a group leaves them as they are.
    #[cfg(feature = "gradmesh")]
    pub fn group(id: impl Into<NodeId>) -> Self {
        Self::sphere(id, GROUP_RADIUS)
            .with_style(Style::transparent(Color::NONE))
            .casts_shadow(false)
            .pickable(false)
    }

    /// Creates a gradient sphere of the given radius.
    #[cfg(feature = "gradmesh")]
    pub fn sphere(id: impl Into<NodeId>, radius: f32) -> Self {
        Self::grad(id, Shape::sphere(radius, ShapeDetail::Medium))
    }

    /// Creates a gradient cuboid of the given size, with `roundness` rounding its edges.
    #[cfg(feature = "gradmesh")]
    pub fn cuboid(id: impl Into<NodeId>, size: Vec3, roundness: f32) -> Self {
        Self::grad(id, Shape::cuboid(size, roundness, ShapeDetail::Medium))
    }

    /// Creates a gradient cylinder standing along the Y axis.
    #[cfg(feature = "gradmesh")]
    pub fn cylinder(id: impl Into<NodeId>, radius: f32, height: f32) -> Self {
        Self::grad(id, Shape::cylinder(radius, height, ShapeDetail::Medium))
    }

    /// Creates a gradient cone pointing along the Y axis.
    #[cfg(feature = "gradmesh")]
    pub fn cone(id: impl Into<NodeId>, radius: f32, height: f32) -> Self {
        Self::grad(id, Shape::cone(radius, height, ShapeDetail::Medium))
    }

    /// Creates a full gradient torus with the given ring radius and tube thickness.
    #[cfg(feature = "gradmesh")]
    pub fn torus(id: impl Into<NodeId>, radius: f32, thickness: f32) -> Self {
        Self::grad(
            id,
            Shape::torus(
                radius,
                thickness,
                0.0,
                std::f32::consts::TAU,
                ShapeDetail::Medium,
            ),
        )
    }

    /// Creates a flat gradient disc in the XY plane.
    #[cfg(feature = "gradmesh")]
    pub fn disc(id: impl Into<NodeId>, radius: f32) -> Self {
        Self::grad(id, Shape::disc(radius, ShapeDetail::Medium))
    }

    /// Creates a flat gradient ring in the XY plane.
    #[cfg(feature = "gradmesh")]
    pub fn ring(id: impl Into<NodeId>, outer_radius: f32, inner_radius: f32) -> Self {
        Self::grad(
            id,
            Shape::ring(outer_radius, inner_radius, ShapeDetail::Medium),
        )
    }

    /// Creates a flat gradient star in the XY plane.
    #[cfg(feature = "gradmesh")]
    pub fn star(id: impl Into<NodeId>, points: u32, outer_radius: f32, inner_radius: f32) -> Self {
        Self::grad(
            id,
            Shape::star(points, outer_radius, inner_radius, ShapeDetail::Medium),
        )
    }

    /// Sets the transform of the node, relative to its parent.
    #[must_use]
    pub fn with_transform(mut self, transform: Transform) -> Self {
        self.transform = transform;
        self
    }

    /// Moves the node to `position`.
    #[must_use]
    pub fn at(mut self, position: Vec3) -> Self {
        self.transform.translation = position;
        self
    }

    /// Moves the node to `position` in the XY plane, keeping its depth.
    #[must_use]
    pub fn at_xy(mut self, position: Vec2) -> Self {
        self.transform.translation.x = position.x;
        self.transform.translation.y = position.y;
        self
    }

    /// Scales the node by `scale` along each axis.
    #[must_use]
    pub fn scaled(mut self, scale: Vec3) -> Self {
        self.transform.scale = scale;
        self
    }

    /// Scales the node to `size` in the XY plane, keeping its depth scale.
    #[must_use]
    pub fn scaled_xy(mut self, size: Vec2) -> Self {
        self.transform.scale.x = size.x;
        self.transform.scale.y = size.y;
        self
    }

    /// Sets the depth of the node; nodes with a larger `z` are drawn in front.
    #[must_use]
    pub fn with_z(mut self, z: f32) -> Self {
        self.transform.translation.z = z;
        self
    }

    /// Sets the rotation of the node.
    #[must_use]
    pub fn with_rotation(mut self, rotation: Quat) -> Self {
        self.transform.rotation = rotation;
        self
    }

    /// Rotates the node around the Z axis by `radians`.
    #[must_use]
    pub fn with_rotation_xy(mut self, radians: f32) -> Self {
        self.transform.rotation = Quat::from_rotation_z(radians);
        self
    }

    /// Sets whether the node casts shadows. Nodes cast shadows by default.
    #[must_use]
    pub fn casts_shadow(mut self, casts: bool) -> Self {
        self.casts_shadow = casts;
        self
    }

    /// Sets whether the pointer can hit the node. Nodes can be hit by default.
    #[must_use]
    pub fn pickable(mut self, pickable: bool) -> Self {
        self.pickable = pickable;
        self
    }

    /// Makes the node visually invisible by omitting any material component and disabling shadow
    /// casting while keeping `opacity` at `1.0` and `pickable` unchanged, so child nodes (such as
    /// [`Gizmo`](crate::gizmo::Gizmo) handles) stay visible and mesh picking still hits the node.
    ///
    /// Combine with `.pickable(false)` for a pure non-hit transform anchor.
    #[must_use]
    pub fn invisible(mut self) -> Self {
        self.material = NodeMaterial::None;
        self.casts_shadow = false;
        self
    }

    /// Opts out of engine-managed materials so a custom Bevy material attached via
    /// [`with_scene`](Self::with_scene) is never overwritten or removed by `sync_nodes`.
    #[must_use]
    pub fn without_material(mut self) -> Self {
        self.material = NodeMaterial::External;
        self
    }

    /// Draws the node's 3D mesh with a custom Bevy [`Material`](bevy::pbr::Material) handle
    /// instead of an engine-managed material, updating the entity whenever the handle changes.
    #[cfg(feature = "pbr")]
    #[must_use]
    pub fn with_material<M: bevy::pbr::Material>(
        mut self,
        material: bevy::asset::Handle<M>,
    ) -> Self {
        self.material = NodeMaterial::Custom(CustomMaterial::from_3d(material));
        self
    }

    /// Draws the node's flat 2D mesh with a custom Bevy
    /// [`Material2d`](bevy::sprite_render::Material2d) handle instead of an engine-managed
    /// material, updating the entity whenever the handle changes.
    #[cfg(feature = "gradmesh")]
    #[must_use]
    pub fn with_material_2d<M: bevy::sprite_render::Material2d>(
        mut self,
        material: bevy::asset::Handle<M>,
    ) -> Self {
        self.material = NodeMaterial::Custom(CustomMaterial::from_2d(material));
        self.flat()
    }

    /// Gives the entity of the node the components and observers of `scene`, which is built
    /// with `scene` when the node first appears.
    ///
    /// The view function stays a pure function of the state: `scene` is only called for a node
    /// that is shown, never while the engine evaluates a state that is not, so nothing in it runs
    /// for a preview. The node keeps its entity for as long as it is in the view, so the
    /// components and observers survive every change of state.
    ///
    /// The engine owns what it writes itself (the name, the transform, the mesh, the material,
    /// the render layers, the picking and the visibility of the entity), and writes it after the
    /// scene, so the scene cannot change it. The rest belongs to the app. The scene is applied
    /// once and the engine never touches what it adds again. It must not describe children,
    /// because the engine owns the hierarchy of the nodes.
    ///
    /// A node that first appears while one view blends into another takes its scene from the
    /// view that the blend settles on, and a node that is only in the view the blend leaves has
    /// none. A node that first appears in a preview that the settled view does not have gets its
    /// scene when the settled view has the node.
    #[must_use]
    pub fn with_scene<B: Scene + Send + Sync + 'static>(
        mut self,
        scene: impl Fn() -> B + Send + Sync + 'static,
    ) -> Self {
        self.scene = Some(Box::new(move || {
            let scene = scene();
            Box::new(move |entity| entity.apply_scene(scene).map_err(BevyError::from))
        }));
        self
    }

    /// Draws the node as a flat `Mesh2d` for a `Camera2d`, whatever the default of the plugin is.
    ///
    /// Together with [`on_layer`](Self::on_layer) this builds a HUD over a 3D scene.
    #[cfg(feature = "gradmesh")]
    #[must_use]
    pub fn flat(mut self) -> Self {
        self.rendering = Some(Rendering::Flat);
        self
    }

    /// Draws the node as a `Mesh3d` for a `Camera3d`, whatever the default of the plugin is.
    #[must_use]
    pub fn spatial(mut self) -> Self {
        self.rendering = Some(Rendering::Spatial);
        self
    }

    /// Puts the node on render layer `layer`, so only cameras that show that layer draw and pick
    /// it. Nodes are on layer `0` by default.
    #[must_use]
    pub fn on_layer(mut self, layer: usize) -> Self {
        self.layer = layer;
        self
    }

    /// Sets the color of the node. On an SDF node this also sets a flat color on its
    /// `SdfMaterial2d`.
    #[must_use]
    pub fn with_color(mut self, color: impl Into<Color>) -> Self {
        let color = color.into();
        self.color = color.into();
        #[cfg(feature = "gradmesh")]
        if let Geometry::Sdf(material) = &mut self.geometry {
            *material = material.clone().with_color(color);
        }
        self
    }

    /// Sets the gradient style of the node. It only affects the gradient shapes.
    #[cfg(feature = "gradmesh")]
    #[must_use]
    pub fn with_style(mut self, style: Style) -> Self {
        self.style = Some(style);
        self
    }

    /// Sets whether the node is visible. Hiding a node with `visible(false)` sets
    /// `Visibility::Hidden` without despawning its entity or discarding `with_scene` components.
    #[must_use]
    pub fn visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Sets the opacity of the node, clamped to `0.0..=1.0`.
    #[must_use]
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    /// Sets what the node does when it exists in only one of two blended views.
    #[must_use]
    pub fn presence(mut self, presence: Presence) -> Self {
        self.presence = presence;
        self
    }

    /// Makes the transform of the node run past its target by `overshoot` of the distance
    /// travelled, a tenth being `0.1`, and settle back onto it when an animation ends. Negative
    /// values count as none.
    #[must_use]
    pub fn with_overshoot(mut self, overshoot: f32) -> Self {
        self.overshoot = overshoot.max(0.0);
        self
    }

    /// Makes the node grow from (and shrink into) the node `from` when it enters or leaves.
    #[must_use]
    pub fn emerge_from(self, from: impl Into<NodeId>) -> Self {
        self.presence(Presence::Emerge { from: from.into() })
    }

    /// Positions the node relative to the node with id `parent`.
    #[must_use]
    pub fn with_parent(mut self, parent: impl Into<NodeId>) -> Self {
        self.parent = Some(parent.into());
        self
    }

    /// Makes the node draggable. `spec` is only called when a drag on this node starts.
    #[must_use]
    pub fn draggable(self, spec: impl Fn() -> DragSpec<S> + Send + Sync + 'static) -> Self {
        self.draggable_by(move |_| spec())
    }

    /// Makes the node draggable in `space`. `spec` is only called when a drag on this node starts.
    #[must_use]
    pub fn draggable_in(
        self,
        space: DragSpace,
        spec: impl Fn() -> DragSpec<S> + Send + Sync + 'static,
    ) -> Self {
        self.draggable(spec).in_space(space)
    }

    /// Makes the node draggable with a spec that depends on the state. `spec` is only called
    /// when a drag on this node starts, with the state that the view was rendered from, so the
    /// view function does not have to copy the state into the node.
    #[must_use]
    pub fn draggable_by(
        mut self,
        spec: impl Fn(&S) -> DragSpec<S> + Send + Sync + 'static,
    ) -> Self {
        self.drag = Some(Box::new(spec));
        self
    }

    /// Makes the node draggable in `space`, like [`draggable_by`](Self::draggable_by).
    #[must_use]
    pub fn draggable_by_in(
        self,
        space: DragSpace,
        spec: impl Fn(&S) -> DragSpec<S> + Send + Sync + 'static,
    ) -> Self {
        self.draggable_by(spec).in_space(space)
    }

    /// Whether a drag behavior is attached to this node.
    #[must_use]
    pub fn is_draggable(&self) -> bool {
        self.drag.is_some()
    }

    /// Removes any attached drag behavior from this node.
    #[must_use]
    pub fn without_drag(mut self) -> Self {
        self.drag = None;
        self
    }

    /// The drag spec of the node, built from `state`, which is the state this node's view was
    /// rendered from. `None` for a node that cannot be dragged.
    #[must_use]
    pub fn drag_spec(&self, state: &S) -> Option<DragSpec<S>> {
        self.drag.as_ref().map(|factory| factory(state))
    }

    /// Sets the space a drag of this node happens in.
    #[must_use]
    pub fn in_space(mut self, space: DragSpace) -> Self {
        self.drag_space = Some(space);
        self
    }

    /// Overrides whether clicking this node without holding locks the drag until the next click.
    #[must_use]
    pub fn with_click_lock(mut self, enabled: bool) -> Self {
        self.click_lock = Some(enabled);
        self
    }

    /// The same node for another state type. A drag spec of one state type cannot drive another,
    /// so the new node is not draggable.
    fn rebind<U>(&self) -> ViewNode<U> {
        ViewNode {
            id: self.id.clone(),
            parent: self.parent.clone(),
            transform: self.transform,
            color: self.color,
            #[cfg(feature = "gradmesh")]
            style: self.style.clone(),
            geometry: self.geometry.clone(),
            opacity: self.opacity,
            presence: self.presence.clone(),
            overshoot: self.overshoot,
            casts_shadow: self.casts_shadow,
            pickable: self.pickable,
            visible: self.visible,
            rendering: self.rendering,
            layer: self.layer,
            drag: None,
            drag_space: self.drag_space.clone(),
            click_lock: self.click_lock,
            material: self.material.clone(),
            scene: None,
        }
    }
}

/// A flat collection of [`ViewNode`]s describing one state of the interface.
#[derive(Clone)]
pub struct View<S> {
    nodes: Vec<ViewNode<S>>,
}

impl<S> Default for View<S> {
    fn default() -> Self {
        Self { nodes: Vec::new() }
    }
}

impl<S> View<S> {
    /// Creates an empty view.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `node` and returns the view, for chaining.
    #[must_use]
    pub fn with(mut self, node: ViewNode<S>) -> Self {
        self.nodes.push(node);
        self
    }

    /// Adds `node` to the view.
    pub fn push(&mut self, node: ViewNode<S>) {
        self.nodes.push(node);
    }

    /// The same scene for another state type, as when a spec for part of a state previews the
    /// whole (see [`substate`](crate::ops::substate)). Drag specs cannot be carried over, so the
    /// nodes of the new view are not draggable.
    #[must_use]
    pub fn rebind<U>(&self) -> View<U> {
        View {
            nodes: self.nodes.iter().map(ViewNode::rebind).collect(),
        }
    }

    /// The nodes of the view, in insertion order.
    #[must_use]
    pub fn nodes(&self) -> &[ViewNode<S>] {
        &self.nodes
    }

    /// Returns the node with the given id.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&ViewNode<S>> {
        self.nodes.iter().find(|node| node.id == id)
    }

    /// Returns the node with the given id for modification.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut ViewNode<S>> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    /// The number of nodes in the view.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether the view has no nodes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The world transform of the node with the given id, composed through its parents.
    ///
    /// A parent id that is not part of the view is treated as the world.
    #[must_use]
    pub fn world_transform(&self, id: &str) -> Option<Transform> {
        let mut node = self.get(id)?;
        let mut world = node.transform;
        for _ in 0..self.nodes.len() {
            let Some(parent) = node.parent.as_deref().and_then(|parent| self.get(parent)) else {
                break;
            };
            world = parent.transform.mul_transform(world);
            node = parent;
        }
        Some(world)
    }

    /// The transform of the node with the given id, relative to its parent.
    #[must_use]
    pub fn transform(&self, id: &str) -> Option<Transform> {
        self.get(id).map(|node| node.transform)
    }

    /// The world position of the node with the given id.
    #[must_use]
    pub fn world_position(&self, id: &str) -> Option<Vec3> {
        self.world_transform(id)
            .map(|transform| transform.translation)
    }

    /// Moves the node with the given id so that its world transform is `world`.
    ///
    /// Returns `false` when the view has no such node.
    pub fn set_world_transform(&mut self, id: &str, world: Transform) -> bool {
        let worlds = self.world_transforms();
        if !worlds.contains_key(id) {
            return false;
        }
        let parent_world = self
            .get(id)
            .and_then(|node| node.parent.as_deref())
            .and_then(|parent| worlds.get(parent).copied());
        let local = to_local(world, parent_world);
        if let Some(node) = self.nodes.iter_mut().find(|node| node.id == id) {
            node.transform = local;
        }
        true
    }

    /// Whether the ray hits the oriented bounds of the node with the given id. This is `false`
    /// when the view has no such node or the node is flattened to nothing.
    #[must_use]
    pub fn is_hit(&self, id: &str, ray: Ray3d) -> bool {
        let (Some(node), Some(world)) = (self.get(id), self.world_transform(id)) else {
            return false;
        };
        intersect(ray, &world, &node.geometry, 0.0).is_some()
    }

    /// The node the ray hits first, testing the oriented bounds of every node: an ellipsoid for
    /// round geometry and a box otherwise. Nodes flattened to nothing are never hit, and of two
    /// hits at the same distance the node later in the view wins, like the one drawn on top.
    #[must_use]
    pub fn hit_test(&self, ray: Ray3d) -> Option<Hit> {
        self.hit_test_in(ray, |_| true)
    }

    /// Like [`hit_test`](Self::hit_test), but only for the nodes whose render layer `visible`
    /// accepts. A camera passes the layers it shows, so a ray from a HUD camera never hits a
    /// node of the 3D scene, and the other way round.
    ///
    /// Gizmo handles (on [`GIZMO_LAYER`]) are always included, even when the camera
    /// does not show that layer, so they remain clickable when scene geometry covers them.
    #[must_use]
    pub fn hit_test_in(&self, ray: Ray3d, visible: impl Fn(usize) -> bool) -> Option<Hit> {
        self.hit_test_in_with_slop(ray, visible, |_| 0.0, |_| true)
    }

    /// Like [`hit_test_in`](Self::hit_test_in), inflating each pickable node's bounds by `slop`
    /// world units so small handles are easier to grab with coarse touch pointers.
    ///
    /// Exact hits always take priority over slop-only hits; when multiple nodes match only via
    /// slop on the same layer priority, the node whose world center is closest to `ray` wins.
    #[must_use]
    pub fn hit_test_in_slop(
        &self,
        ray: Ray3d,
        visible: impl Fn(usize) -> bool,
        slop: f32,
    ) -> Option<Hit> {
        let slop = if slop.is_finite() {
            slop.max(0.0)
        } else {
            0.0
        };
        self.hit_test_in_with_slop(ray, visible, |_| slop, |_| true)
    }

    /// Internal ray hit test supporting depth-dependent world slop (used for screen-pixel touch
    /// hit-slop) and an optional node eligibility filter.
    #[must_use]
    pub(crate) fn hit_test_in_with_slop(
        &self,
        ray: Ray3d,
        visible: impl Fn(usize) -> bool,
        slop_at: impl Fn(Vec3) -> f32,
        include: impl Fn(&ViewNode<S>) -> bool,
    ) -> Option<Hit> {
        let worlds = self.world_transforms();
        let visibilities = self.effective_visibilities();
        // (hit, exact, perp_dist_sq, is_gizmo)
        let mut best: Option<(Hit, bool, f32, bool)> = None;
        for node in self.nodes.iter().filter(|node| {
            node.pickable
                && visibilities.get(node.id.as_ref()).copied().unwrap_or(true)
                && (visible(node.layer) || node.layer == GIZMO_LAYER)
                && include(node)
        }) {
            let Some(world) = worlds.get(node.id.as_ref()) else {
                continue;
            };
            let slop = slop_at(world.translation);
            let slop = if slop.is_finite() {
                slop.max(0.0)
            } else {
                0.0
            };
            let (distance, exact) = if let Some(d) = intersect(ray, world, &node.geometry, 0.0) {
                (d, true)
            } else if slop > 0.0 {
                let Some(d) = intersect(ray, world, &node.geometry, slop) else {
                    continue;
                };
                (d, false)
            } else {
                continue;
            };
            let is_gizmo = node.layer == GIZMO_LAYER;
            let perp_dist_sq = ray_point_distance_sq(ray, world.translation);
            let wins = match best.as_ref() {
                None => true,
                Some((best_hit, best_exact, best_perp, best_gizmo)) => {
                    if exact != *best_exact {
                        exact
                    } else if exact {
                        // Exact-hit tie-breaking matches legacy `hit_test_in` verbatim.
                        #[allow(
                            clippy::float_cmp,
                            reason = "hits at exactly the same distance are the tie that is being broken"
                        )]
                        if is_gizmo {
                            best_hit.distance < distance
                                || (best_hit.distance == distance
                                    && best_hit.id != node.id.as_ref())
                        } else {
                            distance <= best_hit.distance
                        }
                    } else if is_gizmo != *best_gizmo {
                        is_gizmo
                    } else {
                        perp_dist_sq < *best_perp
                            || ((perp_dist_sq - *best_perp).abs() <= f32::EPSILON
                                && distance <= best_hit.distance)
                    }
                }
            };
            if wins {
                best = Some((
                    Hit {
                        id: node.id.clone(),
                        distance,
                        point: ray.get_point(distance),
                    },
                    exact,
                    perp_dist_sq,
                    is_gizmo,
                ));
            }
        }
        best.map(|(hit, _, _, _)| hit)
    }

    /// The node with the given id if it is draggable, and otherwise its nearest draggable
    /// ancestor. This is the node a press on `id` grabs.
    #[must_use]
    pub fn draggable_ancestor(&self, id: &str) -> Option<&ViewNode<S>> {
        let mut current = self.get(id)?;
        for _ in 0..=self.nodes.len() {
            if current.is_draggable() {
                return Some(current);
            }
            current = self.get(current.parent.as_deref()?)?;
        }
        None
    }

    /// Whether each node is visible after inheriting `visible == false` from any ancestor.
    #[must_use]
    pub(crate) fn effective_visibilities(&self) -> HashMap<&str, bool> {
        let index: HashMap<&str, &ViewNode<S>> = self
            .nodes
            .iter()
            .map(|node| (node.id.as_ref(), node))
            .collect();
        self.nodes
            .iter()
            .map(|node| {
                let mut visible = node.visible;
                let mut current = node;
                for _ in 0..self.nodes.len() {
                    if !visible {
                        break;
                    }
                    let Some(parent) = current
                        .parent
                        .as_deref()
                        .and_then(|parent| index.get(parent))
                    else {
                        break;
                    };
                    visible &= parent.visible;
                    current = parent;
                }
                (node.id.as_ref(), visible)
            })
            .collect()
    }

    /// World-space axis-aligned bounding box `(min, max)` covering all visible nodes with finite
    /// transforms and geometry bounds, accounting for parent hierarchies, rotations, and scales.
    ///
    /// Returns `None` when the view contains no visible finite nodes.
    #[must_use]
    pub fn world_bounds(&self) -> Option<(Vec3, Vec3)> {
        let worlds = self.world_transforms();
        let visibilities = self.effective_visibilities();
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        let mut any = false;
        for node in &self.nodes {
            if !visibilities.get(node.id.as_ref()).copied().unwrap_or(true) {
                continue;
            }
            let Some(world) = worlds.get(node.id.as_ref()) else {
                continue;
            };
            if !world.translation.is_finite()
                || !world.scale.is_finite()
                || !world.rotation.is_finite()
            {
                continue;
            }
            let bounds = node.geometry.bounds();
            if !bounds.center.is_finite() || !bounds.half_extents.is_finite() {
                continue;
            }
            let h = bounds.half_extents;
            for sx in [-1.0_f32, 1.0] {
                for sy in [-1.0_f32, 1.0] {
                    for sz in [-1.0_f32, 1.0] {
                        let corner = bounds.center + Vec3::new(sx * h.x, sy * h.y, sz * h.z);
                        let p = world.transform_point(corner);
                        if p.is_finite() {
                            min = min.min(p);
                            max = max.max(p);
                            any = true;
                        }
                    }
                }
            }
        }
        any.then_some((min, max))
    }

    /// The opacity of every node multiplied by the opacities of its ancestors, as in SVG.
    #[must_use]
    pub fn effective_opacities(&self) -> HashMap<&str, f32> {
        let index: HashMap<&str, &ViewNode<S>> = self
            .nodes
            .iter()
            .map(|node| (node.id.as_ref(), node))
            .collect();
        self.nodes
            .iter()
            .map(|node| {
                let mut opacity = node.opacity;
                let mut current = node;
                for _ in 0..self.nodes.len() {
                    let Some(parent) = current
                        .parent
                        .as_deref()
                        .and_then(|parent| index.get(parent))
                    else {
                        break;
                    };
                    opacity *= parent.opacity;
                    current = parent;
                }
                (node.id.as_ref(), opacity)
            })
            .collect()
    }

    /// World transforms of all nodes, resolved once per node.
    pub(crate) fn world_transforms(&self) -> HashMap<&str, Transform> {
        let index: HashMap<&str, &ViewNode<S>> = self
            .nodes
            .iter()
            .map(|node| (node.id.as_ref(), node))
            .collect();
        let mut worlds = HashMap::with_capacity(self.nodes.len());
        for node in &self.nodes {
            Self::resolve_world(node.id.as_ref(), &index, &mut worlds, self.nodes.len());
        }
        worlds
    }

    fn resolve_world<'a>(
        id: &'a str,
        index: &HashMap<&'a str, &'a ViewNode<S>>,
        worlds: &mut HashMap<&'a str, Transform>,
        depth_left: usize,
    ) -> Transform {
        if let Some(world) = worlds.get(id) {
            return *world;
        }
        let node = index[id];
        let parent = node
            .parent
            .as_deref()
            .filter(|parent| depth_left > 0 && index.contains_key(parent));
        let world = match parent {
            Some(parent) => Self::resolve_world(parent, index, worlds, depth_left - 1)
                .mul_transform(node.transform),
            None => node.transform,
        };
        worlds.insert(id, world);
        world
    }
}

/// The node that a ray hit first, see [`View::hit_test`].
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    /// The node that was hit.
    pub id: NodeId,
    /// The distance from the origin of the ray to the hit.
    pub distance: f32,
    /// The world position of the hit.
    pub point: Vec3,
}

owned_fn! {
    /// Builds the [`View`] of a state. This is the pure `state -> view` function of an interface.
    ///
    /// It is owned by one value and cloned with whatever it captures, so a view function that
    /// captures data clones that data; most capture nothing.
    pub ViewFn<S>, ViewCall, (state: &S) -> View<S>
}

/// What a drag shows for one pointer position.
///
/// Build frames with [`Frame::new`] so custom operators keep working when fields are added.
#[non_exhaustive]
pub struct Frame<S> {
    /// The preview shown while dragging.
    pub view: View<S>,
    /// The state the interface switches to if the drag ends now.
    pub drop_state: S,
    /// How far the dragged node is from the pointer in `view`. Operators such as `closest` use it
    /// to compare alternatives; it is infinite when the dragged node is missing from `view`.
    pub gap: f32,
    /// Identifies which branch of the spec tree produced the frame. When it changes between
    /// frames the preview blends from the old frame to the new one (see
    /// [`with_branch_transition`](crate::DragSpec::with_branch_transition)).
    pub branch: u64,
    /// How long, in seconds, to blend when `branch` changes. `None` uses the model's default.
    pub branch_transition: Option<f32>,
    /// How long, in seconds, the animation after a drop takes. `None` uses the model's default
    /// (see [`with_drop_transition`](crate::DragSpec::with_drop_transition)).
    pub drop_transition: Option<f32>,
    /// Asks the engine to continue the drag from `drop_state` right now (see
    /// [`with_chaining`](crate::DragSpec::with_chaining)).
    pub chain: Option<Chaining<S>>,
    /// State rendered for `view` when `view` was cloned from a cached preview and `on_drop_with`
    /// may later transform `drop_state` independently.
    preview_state: Option<S>,
}

/// How a drag continues from the state it has just switched to.
///
/// Build it with [`Chaining::new`] and refine it with the `with_*` methods.
#[non_exhaustive]
pub struct Chaining<S> {
    /// The node to keep dragging. `None` keeps the node that is being dragged.
    pub dragged: Option<NodeId>,
    /// The spec to continue with. `None` uses the spec attached to the dragged node in the new
    /// state.
    pub follow: Option<DragSpec<S>>,
    /// How long, in seconds, the preview blends into the continued drag. `None` uses the model's
    /// default; zero switches instantly.
    pub transition: Option<f32>,
}

impl<S> Clone for Chaining<S> {
    fn clone(&self) -> Self {
        Self {
            dragged: self.dragged.clone(),
            follow: self.follow.clone(),
            transition: self.transition,
        }
    }
}

impl<S> Default for Chaining<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> Chaining<S> {
    /// Continues with the same node and the spec attached to it in the new state.
    #[must_use]
    pub fn new() -> Self {
        Self {
            dragged: None,
            follow: None,
            transition: None,
        }
    }

    /// Continues the drag with the node `dragged` of the new state.
    #[must_use]
    pub fn dragging(mut self, dragged: impl Into<NodeId>) -> Self {
        self.dragged = Some(dragged.into());
        self
    }

    /// Continues the drag with `spec` instead of the spec attached to the node.
    #[must_use]
    pub fn following(mut self, spec: DragSpec<S>) -> Self {
        self.follow = Some(spec);
        self
    }

    /// Sets how long, in seconds, the preview blends into the continued drag.
    #[must_use]
    pub fn with_transition(mut self, seconds: f32) -> Self {
        self.transition = Some(seconds);
        self
    }
}

impl<S> Frame<S> {
    /// A frame on the default branch.
    pub fn new(view: View<S>, drop_state: S, gap: f32) -> Self {
        Self {
            view,
            drop_state,
            gap,
            branch: 0,
            branch_transition: None,
            drop_transition: None,
            chain: None,
            preview_state: None,
        }
    }

    /// Records the state that `view` was rendered from so `DragModel` can recover `with_scene`
    /// factories even when `view` was cloned or `on_drop_with` transforms `drop_state`.
    pub(crate) fn with_preview_state(mut self, state: S) -> Self {
        self.preview_state = Some(state);
        self
    }

    /// Takes the recorded preview state, if any.
    pub(crate) fn take_preview_state(&mut self) -> Option<S> {
        self.preview_state.take()
    }

    /// Records that this frame came from branch `index` of an operator, nested inside whatever
    /// branch it already came from.
    #[must_use]
    pub fn in_branch(mut self, index: usize) -> Self {
        self.branch = self
            .branch
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(index as u64 + 1);
        self
    }
}

/// A running drag: maps the [`Pointer`] to the [`Frame`] to show.
///
/// The point of the pointer is where the dragged node's origin should be, so the grab offset is
/// already removed. Behaviors may keep state between calls (for example to make `closest`
/// sticky).
pub type DragBehavior<S> = Box<dyn FnMut(Pointer) -> Frame<S> + Send + Sync>;

/// What a [`DragSpec`](crate::DragSpec) can see when it is compiled into a [`DragBehavior`].
pub struct DragContext<S> {
    view_fn: ViewFn<S>,
    dragged: NodeId,
    start_state: S,
    grab_offset: Vec3,
    space: DragSpace,
}

impl<S: Clone> Clone for DragContext<S> {
    fn clone(&self) -> Self {
        Self {
            view_fn: self.view_fn.clone(),
            dragged: self.dragged.clone(),
            start_state: self.start_state.clone(),
            grab_offset: self.grab_offset,
            space: self.space.clone(),
        }
    }
}

impl<S> DragContext<S> {
    /// Creates the context for dragging the node `dragged` out of `start_state`, where the
    /// interface is drawn by `view_fn`.
    pub fn new(
        view_fn: impl Fn(&S) -> View<S> + Clone + Send + Sync + 'static,
        dragged: NodeId,
        start_state: S,
    ) -> Self {
        Self::with_view_fn(ViewFn::new(view_fn), dragged, start_state)
    }

    /// Creates the context for dragging the node `dragged` out of `start_state`, where the
    /// interface is drawn by `view_fn`.
    pub fn with_view_fn(view_fn: ViewFn<S>, dragged: NodeId, start_state: S) -> Self {
        Self {
            view_fn,
            dragged,
            start_state,
            grab_offset: Vec3::ZERO,
            space: DragSpace::default(),
        }
    }

    /// Sets the offset from the pointer to the dragged node's origin at the start of the drag.
    #[must_use]
    pub fn with_grab_offset(mut self, grab_offset: Vec3) -> Self {
        self.grab_offset = grab_offset;
        self
    }

    /// Sets the space the drag happens in.
    #[must_use]
    pub fn with_space(mut self, space: DragSpace) -> Self {
        self.space = space;
        self
    }

    /// Sets the id of the node being dragged.
    #[must_use]
    pub fn with_dragged(mut self, dragged: impl Into<NodeId>) -> Self {
        self.dragged = dragged.into();
        self
    }

    /// Sets the state the drag started from.
    #[must_use]
    pub fn with_start_state(mut self, start_state: S) -> Self {
        self.start_state = start_state;
        self
    }

    /// The offset, at the start of the drag, from the dragged node's origin to the pointer.
    /// Behaviors receive the position the node's origin should have; adding this offset gives
    /// the pointer itself.
    pub fn grab_offset(&self) -> Vec3 {
        self.grab_offset
    }

    /// The space the drag happens in. Pointers are world points in it, and gaps are measured
    /// after projecting positions onto it.
    pub fn space(&self) -> &DragSpace {
        &self.space
    }

    /// Speculatively renders `state`. This only builds plain data.
    pub fn render(&self, state: &S) -> View<S> {
        self.view_fn.call(state)
    }

    /// A copy of the view function, for operators that evaluate many states while a drag runs.
    pub fn view_fn(&self) -> ViewFn<S> {
        self.view_fn.clone()
    }

    /// The id of the node being dragged.
    pub fn dragged(&self) -> &str {
        &self.dragged
    }

    /// The state the drag started from.
    pub fn start_state(&self) -> &S {
        &self.start_state
    }

    /// The world position of the dragged node in `view`, if the view contains it.
    pub fn anchor_in(&self, view: &View<S>) -> Option<Vec3> {
        view.world_position(&self.dragged)
    }

    /// The distance between the pointer and `anchor` projected onto the space of the drag.
    pub fn gap_to(&self, anchor: Vec3, pointer: &Pointer) -> f32 {
        self.space.project_point(anchor).distance(pointer.point)
    }

    /// How far the dragged node is from the pointer in `view`: [`gap_to`](Self::gap_to) its
    /// position, and infinite when the view does not contain the node.
    pub fn gap_in(&self, view: &View<S>, pointer: &Pointer) -> f32 {
        self.anchor_in(view)
            .map_or(f32::INFINITY, |anchor| self.gap_to(anchor, pointer))
    }

    /// Speculatively renders the state the drag started from.
    pub fn start_view(&self) -> View<S> {
        self.view_fn.call(&self.start_state)
    }

    /// World position of the dragged node in `view`, projected onto the space of the drag.
    pub fn projected_anchor(&self, view: &View<S>) -> Option<Vec3> {
        self.anchor_in(view)
            .map(|anchor| self.space.project_point(anchor))
    }

    /// Projected pointer position of the dragged node in `view` (anchor plus grab offset), if
    /// present and finite.
    pub fn pointer_anchor(&self, view: &View<S>) -> Option<Vec3> {
        self.projected_anchor(view)
            .map(|anchor| anchor + self.grab_offset)
            .filter(|point| point.is_finite())
    }
}

impl<S: Clone> DragContext<S> {
    /// Clones the starting state together with its speculatively rendered [`View`].
    pub fn start_snapshot(&self) -> (S, View<S>) {
        let start = self.start_state.clone();
        let view = self.view_fn.call(&start);
        (start, view)
    }
}

owned_fn! {
    /// Compiles a spec into the behavior of one drag.
    CompileFn<S>, CompileCall, (context: &DragContext<S>) -> DragBehavior<S>
}

/// A declarative description of a drag, compiled into a [`DragBehavior`] when a drag starts.
///
/// Specs are built with the operator functions in [`ops`](crate::ops) and combined with the
/// modifier methods on this type. Because a spec is just a compile function, new operators are
/// ordinary functions that return a `DragSpec`.
pub struct DragSpec<S>(CompileFn<S>);

impl<S> Clone for DragSpec<S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<S> fmt::Debug for DragSpec<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DragSpec(..)")
    }
}

impl<S> DragSpec<S> {
    /// Creates a spec from a function that compiles it into a behavior.
    pub fn new(
        compile: impl Fn(&DragContext<S>) -> DragBehavior<S> + Clone + Send + Sync + 'static,
    ) -> Self {
        Self(CompileFn::new(compile))
    }

    /// Compiles the spec into the behavior of one drag.
    pub fn compile(&self, context: &DragContext<S>) -> DragBehavior<S> {
        self.0.call(context)
    }
}

// --- branch ---
impl<S: Clone + Send + Sync + 'static> DragSpec<S> {
    /// Sets how long, in seconds, the preview takes to blend when the drag switches between
    /// branches, for example between the alternatives of a [`closest`](crate::ops::closest) or
    /// between the foreground and background of [`when_far`](Self::when_far). Zero switches
    /// instantly. Without this, switches use the model's transition duration.
    #[must_use]
    pub fn with_branch_transition(self, seconds: f32) -> Self {
        Self::new(move |context| {
            let mut inner = self.compile(context);
            Box::new(move |pointer| {
                let mut frame = inner(pointer);
                frame.branch_transition = Some(seconds);
                frame
            })
        })
    }
}

// --- chaining ---
impl<S: Clone + Send + Sync + 'static> DragSpec<S> {
    /// Sets how long, in seconds, the animation after a drop takes. Zero snaps instantly.
    /// Without this, drops use the model's transition duration (see
    /// [`DragModel::set_transition_duration`](crate::DragModel::set_transition_duration)).
    #[must_use]
    pub fn with_drop_transition(self, seconds: f32) -> Self {
        Self::new(move |context| {
            let mut inner = self.compile(context);
            Box::new(move |pointer| {
                let mut frame = inner(pointer);
                frame.drop_transition = Some(seconds);
                frame
            })
        })
    }
}

impl<S: Clone + PartialEq + Send + Sync + 'static> DragSpec<S> {
    /// When the drop state differs from the state the drag started from, continues the drag
    /// right away from the new state, with the node's own spec in the new state. The state is
    /// committed on the spot, and the preview blends into the continued drag.
    ///
    /// This is how `between([state, ...neighbors]).with_chaining()` lets a single drag walk
    /// across many states. See [`with_chaining_options`](Self::with_chaining_options) to follow
    /// another node or spec.
    #[must_use]
    pub fn with_chaining(self) -> Self {
        self.with_chaining_options(Chaining::new())
    }

    /// Like [`with_chaining`](Self::with_chaining), with the node, spec and blend time of the
    /// continued drag chosen by `chaining`.
    #[must_use]
    pub fn with_chaining_options(self, chaining: Chaining<S>) -> Self {
        Self::new(move |context| {
            let mut inner = self.compile(context);
            let start = context.start_state().clone();
            let chaining = chaining.clone();
            Box::new(move |pointer| {
                let mut frame = inner(pointer);
                if frame.chain.is_none() && frame.drop_state != start {
                    frame.chain = Some(chaining.clone());
                }
                frame
            })
        })
    }
}

// --- change ---
impl<S: Clone + Send + Sync + 'static> DragSpec<S> {
    /// Changes the gap this spec reports, for example to reweight one branch of a
    /// [`closest`](crate::ops::closest): a smaller gap makes the branch win from further away.
    #[must_use]
    pub fn change_gap(self, change: impl Fn(f32) -> f32 + Clone + Send + Sync + 'static) -> Self {
        self.change_result(move |mut frame| {
            frame.gap = change(frame.gap);
            frame
        })
    }

    /// Transforms the whole [`Frame`] this spec produces on every pointer position. This is the
    /// most general wrapper: it can change the preview, the drop state, the gap and the rest.
    #[must_use]
    pub fn change_result(
        self,
        change: impl Fn(Frame<S>) -> Frame<S> + Clone + Send + Sync + 'static,
    ) -> Self {
        Self::new(move |context| {
            let mut inner = self.compile(context);
            let change = change.clone();
            Box::new(move |pointer| change(inner(pointer)))
        })
    }

    /// Remaps the pointer position (a world point in the space of the drag) before it reaches
    /// this spec, for example to scale or offset the motion of the dragged node.
    #[must_use]
    pub fn change_frame(
        self,
        remap: impl Fn(Vec3) -> Vec3 + Clone + Send + Sync + 'static,
    ) -> Self {
        Self::new(move |context| {
            let mut inner = self.compile(context);
            let remap = remap.clone();
            Box::new(move |pointer| inner(pointer.moved_to(remap(pointer.point))))
        })
    }
}

// --- during ---
impl<S: Clone + Send + Sync + 'static> DragSpec<S> {
    /// Transforms the drop state on every frame and shows the transformed state as the preview.
    ///
    /// This is [`on_drop_with`](Self::on_drop_with) that also changes what the user sees. The gap
    /// is measured again from the dragged node of the transformed preview. A node that is missing
    /// from the transformed preview gives an infinite gap.
    #[must_use]
    pub fn during(self, transform: impl Fn(&S) -> S + Clone + Send + Sync + 'static) -> Self {
        Self::new(move |context| {
            let mut inner = self.compile(context);
            let context = context.clone();
            let transform = transform.clone();
            Box::new(move |pointer| {
                let mut frame = inner(pointer);
                let transformed = transform(&frame.drop_state);
                frame.view = context.render(&transformed);
                frame.gap = context.gap_in(&frame.view, &pointer);
                frame.drop_state = transformed;
                frame.preview_state = None;
                frame
            })
        })
    }
}

// --- floating ---
/// How far a floating node is lifted by default, along the normal of the drag space, so it is
/// drawn above the others.
const DEFAULT_FLOATING_LIFT: f32 = 0.5;

owned_fn! {
    /// Maps the distance between the pointer and the node's drop position to the distance the
    /// floating node keeps from that position.
    Tether<>, TetherCall, (distance: f32) -> f32
}

/// Options of [`with_floating_options`](DragSpec::with_floating_options). The defaults match
/// [`with_floating`](DragSpec::with_floating).
#[derive(Clone)]
#[non_exhaustive]
pub struct FloatingOptions {
    /// How far the floating node is lifted along the normal of the drag space, so it is drawn
    /// above its neighbors. Zero keeps it in the plane of the drag.
    pub lift: f32,
    /// When set, a copy of the dragged node stays where dropping would put it, drawn with its
    /// alpha multiplied by this opacity. The copy has the id `ghost-<id>` and is not draggable.
    /// Nodes drawn with a gradient style are not faded, only nodes drawn from their color.
    pub ghost: Option<f32>,
    tether: Option<Tether>,
}

impl Default for FloatingOptions {
    fn default() -> Self {
        Self {
            lift: DEFAULT_FLOATING_LIFT,
            ghost: None,
            tether: None,
        }
    }
}

impl FloatingOptions {
    /// The defaults: a lift of half a unit, no ghost and no tether.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets [`lift`](Self::lift).
    #[must_use]
    pub fn with_lift(mut self, lift: f32) -> Self {
        self.lift = lift;
        self
    }

    /// Leaves a ghost of the dragged node at its drop position, with the given opacity.
    #[must_use]
    pub fn with_ghost(mut self, opacity: f32) -> Self {
        self.ghost = Some(opacity);
        self
    }

    /// Limits how far the floating node strays from where dropping would put it: `tether` maps
    /// the distance between the pointer and that position to the distance the node keeps, for
    /// example `|distance| distance.min(40.0)` for a leash or `|distance| distance * 0.5` for a
    /// rubber band.
    #[must_use]
    pub fn with_tether(
        mut self,
        tether: impl Fn(f32) -> f32 + Clone + Send + Sync + 'static,
    ) -> Self {
        self.tether = Some(Tether::new(tether));
        self
    }
}

impl<S: Clone + Send + Sync + 'static> DragSpec<S> {
    /// Makes the dragged node float freely under the pointer while the rest of the preview
    /// shows what dropping would do. The dragged node is lifted by half a unit so it is drawn
    /// above its neighbors; the drop state is unchanged.
    #[must_use]
    pub fn with_floating(self) -> Self {
        self.with_floating_options(FloatingOptions::new())
    }

    /// Like [`with_floating`](Self::with_floating), with the ghost and tether of
    /// [`FloatingOptions`].
    #[must_use]
    pub fn with_floating_options(self, options: FloatingOptions) -> Self {
        Self::new(move |context| {
            let mut inner = self.compile(context);
            let dragged = context.dragged().to_owned();
            let space = context.space().clone();
            let options = options.clone();
            Box::new(move |pointer| {
                let mut frame = inner(pointer);
                let home = frame.view.world_position(&dragged);
                if let Some(opacity) = options.ghost
                    && let Some(node) = frame.view.get(&dragged)
                {
                    let mut ghost = node.clone().without_drag();
                    ghost.id = format!("ghost-{}", node.id).into();
                    ghost.color.alpha *= opacity;
                    frame.view.push(ghost);
                }
                // The node floats in the space of the drag, keeping its own distance from it, and
                // is lifted along its normal.
                let target = match (home, &options.tether) {
                    (Some(home), Some(tether)) => {
                        let home = space.project_point(home);
                        let offset = pointer.point - home;
                        let distance = offset.length();
                        if distance > 1e-6 {
                            home + offset * (tether.call(distance) / distance)
                        } else {
                            pointer.point
                        }
                    }
                    _ => pointer.point,
                };
                if let (Some(home), Some(mut world)) = (home, frame.view.world_transform(&dragged))
                {
                    let depth = home - space.project_point(home);
                    world.translation = target + depth + *space.normal() * options.lift;
                    frame.view.set_world_transform(&dragged, world);
                }
                frame
            })
        })
    }
}

// --- init_context ---
impl<S: Clone + Send + Sync + 'static> DragSpec<S> {
    /// Transforms the [`DragContext`] before this spec compiles, for example to drag another
    /// node with [`DragContext::with_dragged`] or to start from another state with
    /// [`DragContext::with_start_state`].
    #[must_use]
    pub fn with_init_context(
        self,
        change: impl Fn(&DragContext<S>) -> DragContext<S> + Clone + Send + Sync + 'static,
    ) -> Self {
        Self::new(move |context| self.compile(&change(context)))
    }
}

// --- modifier ---
impl<S: Clone + Send + Sync + 'static> DragSpec<S> {
    /// Wraps the behavior of this spec in a behavior of your own. This is the extension point
    /// for new modifiers, the counterpart of Dragology's `modifier`: every built-in modifier
    /// such as [`during`](Self::during) or [`when_far`](Self::when_far) is a wrapper of this
    /// shape.
    ///
    /// `wrapper` runs once per drag with the context and the compiled behavior of this spec, and
    /// returns the behavior that replaces it. It may keep state between frames, call the inner
    /// behavior any number of times, change the pointer it passes in and change the frame it
    /// gets back. A wrapper that needs neither the context nor state is simpler as
    /// [`change_frame`](Self::change_frame) or [`change_result`](Self::change_result).
    ///
    /// ```
    /// use bevy_composable_dragging::DragSpec;
    ///
    /// /// Lets the wrapped spec see a pointer that trails the real one: each frame it covers the
    /// /// fraction `follow` (0 to 1) of the way from where it was to where the pointer is.
    /// fn smooth_pointer<S: Clone + Send + Sync + 'static>(
    ///     spec: DragSpec<S>,
    ///     follow: f32,
    /// ) -> DragSpec<S> {
    ///     spec.wrap(move |_context, mut inner| {
    ///         let mut trailing = None;
    ///         Box::new(move |pointer| {
    ///             let from = trailing.unwrap_or(pointer.point);
    ///             let point = from.lerp(pointer.point, follow.clamp(0.0, 1.0));
    ///             trailing = Some(point);
    ///             inner(pointer.moved_to(point))
    ///         })
    ///     })
    /// }
    /// # let _ = smooth_pointer::<u32>;
    /// ```
    #[must_use]
    pub fn wrap(
        self,
        wrapper: impl Fn(&DragContext<S>, DragBehavior<S>) -> DragBehavior<S>
        + Clone
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self::new(move |context| wrapper(context, self.compile(context)))
    }
}

// --- on_drop ---
impl<S: Clone + Send + Sync + 'static> DragSpec<S> {
    /// Keeps the preview but makes dropping switch to `state` instead.
    #[must_use]
    pub fn on_drop(self, state: S) -> Self {
        self.on_drop_with(move |_| state.clone())
    }

    /// Keeps the preview but makes dropping switch to the state computed from the preview's
    /// drop state, for example to round a free position to a grid.
    #[must_use]
    pub fn on_drop_with(self, transform: impl Fn(&S) -> S + Clone + Send + Sync + 'static) -> Self {
        Self::new(move |context| {
            let mut inner = self.compile(context);
            let transform = transform.clone();
            Box::new(move |pointer| {
                let mut frame = inner(pointer);
                frame.drop_state = transform(&frame.drop_state);
                frame
            })
        })
    }
}

// --- overlay ---
/// How far overlay nodes are lifted by default so they are drawn above everything, including a
/// floating node (see [`with_floating`](DragSpec::with_floating)).
const DEFAULT_OVERLAY_LIFT: f32 = 1.0;

/// The prefix that keeps the ids of overlay nodes apart from the ids of the preview.
const OVERLAY_PREFIX: &str = "overlay-";

/// Options of [`with_overlay_options`](DragSpec::with_overlay_options). The defaults match
/// [`with_overlay`](DragSpec::with_overlay).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct OverlayOptions {
    /// How far overlay nodes are lifted along the Z axis of their parent, so they are drawn above
    /// the preview, including a floating node. Zero leaves them where the overlay put them.
    pub lift: f32,
}

impl Default for OverlayOptions {
    fn default() -> Self {
        Self { lift: DEFAULT_OVERLAY_LIFT }
    }
}

impl OverlayOptions {
    /// The defaults: a lift of one unit.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets [`lift`](Self::lift).
    #[must_use]
    pub fn with_lift(mut self, lift: f32) -> Self {
        self.lift = lift;
        self
    }
}

impl<S: Clone + Send + Sync + 'static> DragSpec<S> {
    /// Draws extra nodes on top of the preview while this spec is active, for example marks at
    /// the drop targets. `overlay` sees the frame the spec produced and returns the nodes to
    /// add.
    ///
    /// Overlay nodes are never draggable, are lifted above the rest of the view, and disappear
    /// on drop because the dropped state does not draw them. In a branch of a
    /// [`closest`](crate::ops::closest) they show only while that branch is the active one.
    ///
    /// Overlay ids live in their own namespace: the preview shows an overlay node `"mark"` as
    /// `"overlay-mark"`, so overlay ids can never collide with the ids of the view. A parent that
    /// names another node of the same overlay stays within the overlay; any other parent names a
    /// node of the preview, so an overlay can be attached to the dragged node.
    #[must_use]
    pub fn with_overlay(
        self,
        overlay: impl Fn(&Frame<S>) -> Vec<ViewNode<S>> + Clone + Send + Sync + 'static,
    ) -> Self {
        self.with_overlay_options(overlay, OverlayOptions::new())
    }

    /// Like [`with_overlay`](Self::with_overlay), with the lift of [`OverlayOptions`].
    #[must_use]
    pub fn with_overlay_options(
        self,
        overlay: impl Fn(&Frame<S>) -> Vec<ViewNode<S>> + Clone + Send + Sync + 'static,
        options: OverlayOptions,
    ) -> Self {
        Self::new(move |context| {
            let mut inner = self.compile(context);
            let overlay = overlay.clone();
            Box::new(move |pointer| {
                let mut frame = inner(pointer);
                let nodes = overlay(&frame);
                let ids: Vec<NodeId> = nodes.iter().map(|node| node.id.clone()).collect();
                for node in nodes {
                    let mut node = node.without_drag();
                    node.transform.translation.z += options.lift;
                    node.id = prefixed(&node.id);
                    node.parent = node.parent.map(|parent| {
                        if ids.contains(&parent) {
                            prefixed(&parent)
                        } else {
                            parent
                        }
                    });
                    frame.view.push(node);
                }
                frame
            })
        })
    }
}

fn prefixed(id: &str) -> NodeId {
    format!("{OVERLAY_PREFIX}{id}").into()
}

// --- snap ---
/// Options of [`with_snap_radius_options`](DragSpec::with_snap_radius_options). The defaults
/// match [`with_snap_radius`](DragSpec::with_snap_radius).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct SnapOptions {
    /// When set, snapping and unsnapping count as a switch of branch that blends the preview over
    /// this many seconds, instead of jumping.
    pub transition: Option<f32>,
    /// When set, a drag that is snapped to a state other than the one it started from continues
    /// as a new drag from that state (see [`with_chaining`](DragSpec::with_chaining)).
    pub chain: bool,
}

impl SnapOptions {
    /// The defaults: no blending and no chaining.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets [`transition`](Self::transition).
    #[must_use]
    pub fn with_transition(mut self, seconds: f32) -> Self {
        self.transition = Some(seconds);
        self
    }

    /// Turns on [`chain`](Self::chain).
    #[must_use]
    pub fn with_chain(mut self) -> Self {
        self.chain = true;
        self
    }
}

owned_fn! {
    /// Decides whether a drop state differs from the start state, for chaining.
    Differs<S>, DiffersCall, (drop_state: &S, start: &S) -> bool
}

impl<S: Clone + Send + Sync + 'static> DragSpec<S> {
    /// Snaps the preview to the drop state's own layout once the dragged node is within `radius`
    /// world units of where that layout places it. This only changes the preview, not the drop
    /// state, and is typically combined with [`with_floating`](Self::with_floating) so the
    /// floating node settles into place when it gets close.
    ///
    /// See [`with_snap_radius_options`](Self::with_snap_radius_options) to blend the change and
    /// to chain into a new drag.
    #[must_use]
    pub fn with_snap_radius(self, radius: f32) -> Self {
        self.snapping(radius, None, None)
    }

    fn snapping(self, radius: f32, transition: Option<f32>, chain: Option<Differs<S>>) -> Self {
        Self::new(move |context| {
            let mut inner = self.compile(context);
            let view_fn = context.view_fn();
            let dragged = context.dragged().to_owned();
            let space = context.space().clone();
            let start = context.start_state().clone();
            let chain = chain.clone();
            Box::new(move |pointer| {
                let mut frame = inner(pointer);
                let settled = view_fn.call(&frame.drop_state);
                let snapped = matches!(
                    (
                        frame.view.world_position(&dragged),
                        settled.world_position(&dragged)
                    ),
                    (Some(held), Some(home))
                        if space.project_point(held).distance(space.project_point(home)) <= radius
                );
                if snapped {
                    frame.view = settled;
                }
                if let Some(seconds) = transition {
                    frame = frame.in_branch(usize::from(snapped));
                    frame.branch_transition = Some(seconds);
                }
                if let Some(differs) = &chain
                    && snapped
                    && frame.chain.is_none()
                    && differs.call(&frame.drop_state, &start)
                {
                    let mut chaining = Chaining::new();
                    chaining.transition = transition;
                    frame.chain = Some(chaining);
                }
                frame
            })
        })
    }
}

impl<S: Clone + PartialEq + Send + Sync + 'static> DragSpec<S> {
    /// Like [`with_snap_radius`](Self::with_snap_radius), with the blending and chaining of
    /// [`SnapOptions`]. Chaining compares the drop state with the state the drag started from,
    /// so the state must be comparable.
    #[must_use]
    pub fn with_snap_radius_options(self, radius: f32, options: SnapOptions) -> Self {
        let chain: Option<Differs<S>> = options.chain.then(|| Differs::new(|a: &S, b: &S| a != b));
        self.snapping(radius, options.transition, chain)
    }
}

// --- when_far ---
impl<S: Clone + Send + Sync + 'static> DragSpec<S> {
    /// Switches to `background` while the dragged node is more than `gap` world units away from
    /// where this spec would put it, for example from the nearest drop slot of a
    /// [`closest`](crate::ops::closest). This gives "discrete islands in a continuous sea":
    /// snap when close, behave differently when far.
    ///
    /// The drag starts in the foreground.
    #[must_use]
    pub fn when_far(self, background: Self, gap: f32) -> Self {
        self.when_far_hysteresis(background, gap, gap)
    }

    /// Like [`when_far`](Self::when_far) with separate thresholds: the drag leaves the
    /// foreground beyond `gap_out` and returns to it within `gap_in`, which avoids flicker at the
    /// boundary.
    ///
    /// # Panics
    ///
    /// Panics when `gap_in > gap_out`, because the behavior would oscillate.
    #[must_use]
    pub fn when_far_hysteresis(self, background: Self, gap_in: f32, gap_out: f32) -> Self {
        assert!(
            gap_in <= gap_out,
            "when_far: gap_in ({gap_in}) must not exceed gap_out ({gap_out})"
        );
        Self::new(move |context| {
            let mut foreground = self.compile(context);
            let mut background = background.compile(context);
            let mut in_foreground = true;
            Box::new(move |pointer| {
                let frame = foreground(pointer);
                let threshold = if in_foreground { gap_out } else { gap_in };
                in_foreground = frame.gap <= threshold;
                if in_foreground {
                    frame.in_branch(0)
                } else {
                    background(pointer).in_branch(1)
                }
            })
        })
    }
}
