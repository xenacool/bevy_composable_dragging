//! How the entities of the nodes are drawn.

use bevy::prelude::Resource;

/// How the entities of the nodes are drawn.
///
/// The plugin default is set with `DraggablePlugin::with_rendering` (behind `pbr`), and a node
/// overrides it with [`ViewNode::spatial`](crate::ViewNode::spatial) or
/// `ViewNode::flat` (behind `gradmesh`). Every [`Geometry`](crate::Geometry) works in both
/// modes, and drags and picking behave the same. Mixing the modes is how a `Camera2d` HUD
/// overlays a `Camera3d` scene: the HUD nodes are flat on a render layer of their own (see
/// [`ViewNode::on_layer`](crate::ViewNode::on_layer)).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rendering {
    /// `Mesh3d` entities with PBR or gradient materials, seen by a `Camera3d`. Gradient shapes
    /// are lit, cast shadows and can be solid.
    #[default]
    Spatial,
    /// `Mesh2d` entities with unlit materials, seen by a `Camera2d`. Gradient shapes are built
    /// with `Shape::build_2d` and drawn with `GradMeshMaterial2d`, and a node's `z` orders it.
    /// Solid 3D shapes are drawn as flat silhouettes. Needs the sprite rendering of Bevy, which
    /// `DefaultPlugins` includes.
    #[cfg(feature = "gradmesh")]
    Flat,
}

#[cfg(feature = "pbr")]
trait CustomMaterialBinding: Send + Sync {
    fn id(&self) -> bevy::asset::UntypedAssetId;
    fn component_type_id(&self) -> std::any::TypeId;
    fn apply(&self, entity: &mut bevy::ecs::system::EntityCommands);
    fn remove(&self, entity: &mut bevy::ecs::system::EntityCommands);
    fn clone_box(&self) -> Box<dyn CustomMaterialBinding>;
}

#[cfg(feature = "pbr")]
struct Material3dBinding<M: bevy::pbr::Material>(bevy::asset::Handle<M>);

#[cfg(feature = "pbr")]
impl<M: bevy::pbr::Material> CustomMaterialBinding for Material3dBinding<M> {
    fn id(&self) -> bevy::asset::UntypedAssetId {
        self.0.id().untyped()
    }

    fn component_type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<bevy::pbr::MeshMaterial3d<M>>()
    }

    fn apply(&self, entity: &mut bevy::ecs::system::EntityCommands) {
        entity.insert(bevy::pbr::MeshMaterial3d(self.0.clone()));
    }

    fn remove(&self, entity: &mut bevy::ecs::system::EntityCommands) {
        entity.remove::<bevy::pbr::MeshMaterial3d<M>>();
    }

    fn clone_box(&self) -> Box<dyn CustomMaterialBinding> {
        Box::new(Self(self.0.clone()))
    }
}

#[cfg(feature = "gradmesh")]
struct Material2dBinding<M: bevy::sprite_render::Material2d>(bevy::asset::Handle<M>);

#[cfg(feature = "gradmesh")]
impl<M: bevy::sprite_render::Material2d> CustomMaterialBinding for Material2dBinding<M> {
    fn id(&self) -> bevy::asset::UntypedAssetId {
        self.0.id().untyped()
    }

    fn component_type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<bevy::sprite_render::MeshMaterial2d<M>>()
    }

    fn apply(&self, entity: &mut bevy::ecs::system::EntityCommands) {
        entity.insert(bevy::sprite_render::MeshMaterial2d(self.0.clone()));
    }

    fn remove(&self, entity: &mut bevy::ecs::system::EntityCommands) {
        entity.remove::<bevy::sprite_render::MeshMaterial2d<M>>();
    }

    fn clone_box(&self) -> Box<dyn CustomMaterialBinding> {
        Box::new(Self(self.0.clone()))
    }
}

/// Type-erased custom Bevy material handle attached to a [`ViewNode`](crate::ViewNode).
#[cfg(feature = "pbr")]
pub(crate) struct CustomMaterial(Box<dyn CustomMaterialBinding>);

#[cfg(feature = "pbr")]
impl Clone for CustomMaterial {
    fn clone(&self) -> Self {
        Self(self.0.clone_box())
    }
}

#[cfg(feature = "pbr")]
impl PartialEq for CustomMaterial {
    fn eq(&self, other: &Self) -> bool {
        self.0.component_type_id() == other.0.component_type_id() && self.0.id() == other.0.id()
    }
}

#[cfg(feature = "pbr")]
impl CustomMaterial {
    pub(crate) fn from_3d<M: bevy::pbr::Material>(handle: bevy::asset::Handle<M>) -> Self {
        Self(Box::new(Material3dBinding(handle)))
    }

    #[cfg(feature = "gradmesh")]
    pub(crate) fn from_2d<M: bevy::sprite_render::Material2d>(
        handle: bevy::asset::Handle<M>,
    ) -> Self {
        Self(Box::new(Material2dBinding(handle)))
    }

    pub(crate) fn component_type_id(&self) -> std::any::TypeId {
        self.0.component_type_id()
    }

    pub(crate) fn apply(&self, entity: &mut bevy::ecs::system::EntityCommands) {
        self.0.apply(entity);
    }

    pub(crate) fn remove(&self, entity: &mut bevy::ecs::system::EntityCommands) {
        self.0.remove(entity);
    }
}

/// How the renderer attaches material components to a [`ViewNode`](crate::ViewNode)'s entity.
#[derive(Clone, PartialEq)]
pub(crate) enum NodeMaterial {
    /// Engine-managed material derived from `color`, `style`, `opacity`, and `geometry`.
    Managed,
    /// No material component at all (picking-only proxy or invisible anchor).
    None,
    /// Opt out of engine-managed materials while preserving custom materials from `with_scene`.
    External,
    /// Application-supplied Bevy `Material` or `Material2d` handle.
    #[cfg(feature = "pbr")]
    Custom(CustomMaterial),
}
