//! Meshes and materials for the shape keys.

use std::collections::HashMap;
use std::hash::Hash;
#[cfg(feature = "gradmesh")]
use std::hash::Hasher;

use bevy::camera::primitives::{Aabb, MeshAabb};
use bevy::color::LinearRgba;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;

use crate::core::ViewNode;
use crate::geometry::Geometry;
#[cfg(feature = "gradmesh")]
use crate::geometry::{BatchInstances, InstancedBatch, RenderConfig};
use crate::rendering::{NodeMaterial, Rendering};

#[cfg(feature = "gradmesh")]
use bevy::sprite_render::{AlphaMode2d, ColorMaterial, MeshMaterial2d};
#[cfg(feature = "gradmesh")]
use bevy_gradmesh::{
    GradMeshMaterial, GradMeshMaterial2d, GradMeshMaterialPool, InstanceProperties,
    InstanceTransform, InstancedBatchData, SdfMaterial2d, Style,
};

/// Retains a strong `Handle<Mesh>` on an instanced `ViewNode` entity without attaching `Mesh3d`
/// at the origin (which would cause uninstanced draws or origin-only mesh picking hits).
#[cfg(feature = "gradmesh")]
#[derive(Component)]
pub(crate) struct InstancedMeshKeepAlive(#[expect(dead_code)] Handle<Mesh>);

impl Geometry {
    /// Builds the mesh of the geometry, flat for `Mesh2d` or in 3D otherwise, or gives the handle
    /// of the mesh when the application added it as an asset already.
    #[cfg_attr(not(feature = "gradmesh"), allow(unused_variables))]
    fn build_mesh(&self, flat: bool) -> Result<Mesh, &Handle<Mesh>> {
        Ok(match self {
            Self::Rectangle => Rectangle::new(1.0, 1.0).into(),
            Self::Circle => Circle::new(0.5).mesh().resolution(64).into(),
            #[cfg(feature = "gradmesh")]
            Self::Grad(shape) if flat => shape.build_2d(),
            #[cfg(feature = "gradmesh")]
            Self::Grad(shape) => shape.build(),
            #[cfg(feature = "gradmesh")]
            Self::Sdf(material) => Rectangle::from_size(material.quad_scale().truncate()).into(),
            #[cfg(feature = "pbr")]
            Self::Mesh(mesh) => return Err(mesh.handle()),
            #[cfg(feature = "gradmesh")]
            Self::Instanced(batch) => batch.mesh_parts().0?.build(),
        })
    }
}

/// The meshes of the geometries in use, built on first use and shared by all nodes.
///
/// The cache only remembers asset ids, keyed by geometry and by whether the mesh is flat. The
/// entities hold the strong handles, so a mesh that no node uses any more is freed, and rebuilt
/// if a node needs it again.
#[derive(Resource, Default)]
pub(crate) struct ShapeMeshes(HashMap<(Geometry, bool), AssetId<Mesh>>);

impl ShapeMeshes {
    /// The shared mesh of `geometry`.
    pub(crate) fn get(
        &mut self,
        geometry: &Geometry,
        flat: bool,
        meshes: &mut Assets<Mesh>,
    ) -> Handle<Mesh> {
        let key = (geometry.clone(), flat);
        if let Some(handle) = self
            .0
            .get(&key)
            .and_then(|id| meshes.get_strong_handle(*id))
        {
            return handle;
        }
        let mesh = match geometry.build_mesh(flat) {
            Ok(mesh) => mesh,
            Err(handle) => return handle.clone(),
        };
        self.0.retain(|_, id| meshes.contains(*id));
        let handle = meshes.add(mesh);
        self.0.insert(key, handle.id());
        handle
    }
}

fn canonical_f32_bits(value: f32) -> u32 {
    if value == 0.0 {
        0.0_f32.to_bits()
    } else if value.is_nan() {
        f32::NAN.to_bits()
    } else {
        value.to_bits()
    }
}

fn color_key(color: LinearRgba) -> [u32; 4] {
    color.to_f32_array().map(canonical_f32_bits)
}

#[cfg(feature = "gradmesh")]
fn sdf_key(material: &SdfMaterial2d) -> [[u32; 4]; 21] {
    let u = &material.uniform;
    [
        u.color,
        u.secondary_color,
        u.shape,
        u.size,
        u.gradient,
        u.dash,
        u.params,
        u.vertices[0],
        u.vertices[1],
        u.vertices[2],
        u.vertices[3],
        u.vertices[4],
        u.vertices[5],
        u.vertices[6],
        u.vertices[7],
        u.border_color,
        u.ramp_colors[0],
        u.ramp_colors[1],
        u.ramp_colors[2],
        u.ramp_colors[3],
        u.ramp_stops,
    ]
    .map(|v| v.to_array().map(canonical_f32_bits))
}

#[cfg(feature = "gradmesh")]
fn style_2d_bucket_hash(style: &Style) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    style.blend_mode.hash(&mut h);
    std::mem::discriminant(&style.color_mode).hash(&mut h);
    let mut hash_color = |c: Color| {
        let s = c.to_srgba();
        for v in [s.red, s.green, s.blue, s.alpha] {
            canonical_f32_bits(v).hash(&mut h);
        }
    };
    hash_color(style.color);
    hash_color(style.secondary_color.unwrap_or(Color::NONE));
    for v in style.direction.to_array() {
        canonical_f32_bits(v).hash(&mut h);
    }
    style.space.hash(&mut h);
    std::mem::discriminant(&style.shape_type).hash(&mut h);
    if let Some(d) = &style.dash {
        std::mem::discriminant(&d.style).hash(&mut h);
        d.count.hash(&mut h);
        for v in [d.spacing, d.offset] {
            canonical_f32_bits(v).hash(&mut h);
        }
    }
    h.finish()
}

/// Weak-`AssetId` cache for engine-managed materials that are not already pooled by
/// `GradMeshMaterialPool` (`StandardMaterial`, `ColorMaterial`, `GradMeshMaterial2d`, and
/// `SdfMaterial2d`).
///
/// Entities hold the only strong handles, so unused materials are still automatically freed by
/// Bevy and dead ids are pruned as caches grow.
#[derive(Resource, Default)]
pub(crate) struct MaterialCache {
    flat_3d: HashMap<[u32; 4], AssetId<StandardMaterial>>,
    flat_3d_prune_at: usize,
    #[cfg(feature = "gradmesh")]
    flat_2d: HashMap<[u32; 4], AssetId<ColorMaterial>>,
    #[cfg(feature = "gradmesh")]
    flat_2d_prune_at: usize,
    #[cfg(feature = "gradmesh")]
    gradient_2d: HashMap<u64, Vec<(Style, AssetId<GradMeshMaterial2d>)>>,
    #[cfg(feature = "gradmesh")]
    gradient_2d_prune_at: usize,
    #[cfg(feature = "gradmesh")]
    sdf_2d: HashMap<[[u32; 4]; 21], AssetId<SdfMaterial2d>>,
    #[cfg(feature = "gradmesh")]
    sdf_2d_prune_at: usize,
}

impl MaterialCache {
    fn get_or_insert<K: Eq + Hash, A: Asset>(
        cache: &mut HashMap<K, AssetId<A>>,
        prune_at: &mut usize,
        key: K,
        assets: &mut Assets<A>,
        build: impl FnOnce() -> A,
    ) -> Handle<A> {
        if let Some(handle) = cache
            .get(&key)
            .and_then(|id| assets.get_strong_handle(*id))
        {
            return handle;
        }
        let handle = assets.add(build());
        cache.insert(key, handle.id());
        if cache.len() >= (*prune_at).max(64) {
            cache.retain(|_, id| assets.contains(*id));
            *prune_at = cache.len() * 2;
        }
        handle
    }

    pub(crate) fn flat_3d(
        &mut self,
        color: LinearRgba,
        assets: &mut Assets<StandardMaterial>,
    ) -> Handle<StandardMaterial> {
        Self::get_or_insert(
            &mut self.flat_3d,
            &mut self.flat_3d_prune_at,
            color_key(color),
            assets,
            || flat_material(color),
        )
    }

    #[cfg(feature = "gradmesh")]
    pub(crate) fn flat_2d(
        &mut self,
        color: LinearRgba,
        assets: &mut Assets<ColorMaterial>,
    ) -> Handle<ColorMaterial> {
        Self::get_or_insert(
            &mut self.flat_2d,
            &mut self.flat_2d_prune_at,
            color_key(color),
            assets,
            || ColorMaterial {
                color: color.into(),
                alpha_mode: if color.alpha < 1.0 {
                    AlphaMode2d::Blend
                } else {
                    AlphaMode2d::Opaque
                },
                ..default()
            },
        )
    }

    #[cfg(feature = "gradmesh")]
    pub(crate) fn sdf_2d(
        &mut self,
        material: SdfMaterial2d,
        assets: &mut Assets<SdfMaterial2d>,
    ) -> Handle<SdfMaterial2d> {
        let key = sdf_key(&material);
        Self::get_or_insert(
            &mut self.sdf_2d,
            &mut self.sdf_2d_prune_at,
            key,
            assets,
            || material,
        )
    }

    #[cfg(feature = "gradmesh")]
    pub(crate) fn gradient_2d(
        &mut self,
        style: &Style,
        assets: &mut Assets<GradMeshMaterial2d>,
    ) -> Handle<GradMeshMaterial2d> {
        let hash = style_2d_bucket_hash(style);
        let bucket = self.gradient_2d.entry(hash).or_default();
        bucket.retain(|(_, id)| assets.contains(*id));
        if let Some(handle) = bucket
            .iter()
            .find(|(existing, _)| existing == style)
            .and_then(|(_, id)| assets.get_strong_handle(*id))
        {
            return handle;
        }
        let handle = assets.add(style.build_2d());
        bucket.push((style.clone(), handle.id()));
        let total: usize = self.gradient_2d.values().map(Vec::len).sum();
        if total >= self.gradient_2d_prune_at.max(64) {
            for b in self.gradient_2d.values_mut() {
                b.retain(|(_, id)| assets.contains(*id));
            }
            self.gradient_2d.retain(|_, b| !b.is_empty());
            self.gradient_2d_prune_at = self.gradient_2d.values().map(Vec::len).sum::<usize>() * 2;
        }
        handle
    }
}

fn flat_material(color: LinearRgba) -> StandardMaterial {
    StandardMaterial {
        base_color: color.into(),
        unlit: true,
        alpha_mode: if color.alpha < 1.0 {
            AlphaMode::Blend
        } else {
            AlphaMode::Opaque
        },
        ..default()
    }
}

/// The gradient of nodes without a style of their own: their color on top and a darker shade
/// below. Blending their colors therefore blends their gradients too.
#[cfg(feature = "gradmesh")]
fn gradient_style(color: LinearRgba, shade: f32) -> Style {
    Style::shaded(Color::from(color), shade)
}

/// Whether the rendering mode draws `Mesh2d` entities.
#[cfg(feature = "gradmesh")]
fn is_flat(mode: Rendering) -> bool {
    mode == Rendering::Flat
}

/// Whether the rendering mode draws `Mesh2d` entities, which needs the `gradmesh` feature.
#[cfg(not(feature = "gradmesh"))]
fn is_flat(_mode: Rendering) -> bool {
    false
}

/// Makes the entity cast shadows or not.
fn set_shadow_casting(entity: &mut EntityCommands, casts: bool) {
    if casts {
        entity.remove::<NotShadowCaster>();
    } else {
        entity.insert(NotShadowCaster);
    }
}

/// The resources needed to give nodes their mesh and material.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Looks<'w> {
    shapes: ResMut<'w, ShapeMeshes>,
    materials: ResMut<'w, MaterialCache>,
    meshes: ResMut<'w, Assets<Mesh>>,
    flat: ResMut<'w, Assets<StandardMaterial>>,
    #[cfg(feature = "gradmesh")]
    gradient: ResMut<'w, Assets<GradMeshMaterial>>,
    #[cfg(feature = "gradmesh")]
    pool: ResMut<'w, GradMeshMaterialPool>,
    #[cfg(feature = "gradmesh")]
    rendering: Option<Res<'w, Rendering>>,
    #[cfg(feature = "gradmesh")]
    flat_2d: Option<ResMut<'w, Assets<ColorMaterial>>>,
    #[cfg(feature = "gradmesh")]
    gradient_2d: Option<ResMut<'w, Assets<GradMeshMaterial2d>>>,
    #[cfg(feature = "gradmesh")]
    sdf_2d: Option<ResMut<'w, Assets<SdfMaterial2d>>>,
    #[cfg(feature = "gradmesh")]
    render_config: Option<Res<'w, RenderConfig>>,
}

impl Looks<'_> {
    /// Global [`Rendering`] fallback used when no per-state [`DraggableConfig`] is present.
    #[cfg(feature = "gradmesh")]
    pub(crate) fn global_rendering(&self) -> Option<&Rendering> {
        self.rendering.as_deref()
    }

    /// Global [`Rendering`] fallback (always `None` without `gradmesh`).
    #[cfg(not(feature = "gradmesh"))]
    #[allow(clippy::unused_self)]
    pub(crate) fn global_rendering(&self) -> Option<&Rendering> {
        None
    }

    /// Global [`RenderConfig`] fallback used when a per-state override is unset.
    #[cfg(feature = "gradmesh")]
    pub(crate) fn global_render_config(&self) -> Option<&RenderConfig> {
        self.render_config.as_deref()
    }

    /// Whether a legacy global rendering or render-config resource changed this frame.
    pub(crate) fn global_config_changed(&self) -> bool {
        #[cfg(feature = "gradmesh")]
        {
            self.rendering.as_ref().is_some_and(DetectChanges::is_changed)
                || self
                    .render_config
                    .as_ref()
                    .is_some_and(DetectChanges::is_changed)
        }
        #[cfg(not(feature = "gradmesh"))]
        {
            false
        }
    }

    /// The rendering mode of a node: its own, or `default_mode`.
    #[cfg(feature = "gradmesh")]
    pub(crate) fn mode_of(own: Option<Rendering>, default_mode: Rendering) -> Rendering {
        own.unwrap_or(default_mode)
    }

    /// The rendering mode of a node, which is always spatial without the `gradmesh` feature.
    #[cfg(not(feature = "gradmesh"))]
    pub(crate) fn mode_of(own: Option<Rendering>, _default_mode: Rendering) -> Rendering {
        own.unwrap_or_default()
    }

    /// Gives the entity the mesh of `geometry`, as `Mesh2d` or `Mesh3d` depending on the
    /// rendering `mode`, replacing the other kind and immediately updating its [`Aabb`] so
    /// frustum culling and mesh picking never retain stale bounds.
    pub(crate) fn apply_mesh(
        &mut self,
        entity: &mut EntityCommands,
        geometry: &Geometry,
        mode: Rendering,
    ) {
        let flat = is_flat(mode);
        let handle = self.shapes.get(geometry, flat, &mut self.meshes);
        match self.meshes.get(&handle).and_then(MeshAabb::get_aabb) {
            Some(aabb) => {
                entity.insert(aabb);
            }
            None => {
                entity.remove::<Aabb>();
            }
        }
        #[cfg(feature = "gradmesh")]
        if flat {
            entity.insert(Mesh2d(handle)).remove::<Mesh3d>();
            return;
        }
        entity.insert(Mesh3d(handle));
        #[cfg(feature = "gradmesh")]
        entity.remove::<Mesh2d>();
    }

    /// Removes all engine-managed mesh components from `entity` when parking it in the recycle pool.
    pub(crate) fn remove_mesh(entity: &mut EntityCommands) {
        entity.remove::<Mesh3d>().remove::<Aabb>();
        #[cfg(feature = "gradmesh")]
        entity.remove::<Mesh2d>();
    }

    /// Removes GPU instancing components from `entity` when switching to non-instanced geometry
    /// or parking the entity in the recycle pool.
    pub(crate) fn remove_instanced(entity: &mut EntityCommands) {
        #[cfg(feature = "gradmesh")]
        entity.remove::<(InstancedBatchData, InstancedMeshKeepAlive)>();
        #[cfg(not(feature = "gradmesh"))]
        let _ = entity;
    }

    /// Applies an [`InstancedBatch`] to a single ECS entity via `bevy_gradmesh::InstancedBatchData`.
    ///
    /// Instance transforms are composed with `world_transform` because `bevy_gradmesh`'s instanced
    /// pipeline reads world-space transforms directly from the instance vertex buffer. Hidden or
    /// empty batches set `instance_count = 0` so `queue_instanced_batches` skips drawing them.
    #[cfg(feature = "gradmesh")]
    pub(crate) fn apply_instanced(
        &mut self,
        entity: &mut EntityCommands,
        prev_material: Option<&NodeMaterial>,
        batch: &InstancedBatch,
        batch_instances: Option<&Assets<BatchInstances>>,
        world_transform: Transform,
        opacity: f32,
        visible: bool,
    ) {
        Self::remove_mesh(entity);
        Self::remove_managed_materials(entity);
        if let Some(NodeMaterial::Custom(prev_custom)) = prev_material {
            prev_custom.remove(entity);
        }
        let (mesh_source, mesh_half_extents) = batch.mesh_parts();
        let mesh_handle = match mesh_source {
            Ok(shape) => {
                self.shapes
                    .get(&Geometry::Grad(shape.clone()), false, &mut self.meshes)
            }
            Err(handle) => handle.clone(),
        };
        let mesh_id = mesh_handle.id();
        let instances = batch.resolve_instances(batch_instances);
        let (transforms, properties) = if !visible || instances.is_empty() {
            (Vec::new(), Vec::new())
        } else {
            let mut transforms = Vec::with_capacity(instances.len());
            let mut properties = Vec::with_capacity(instances.len());
            for instance in instances {
                let world = world_transform.mul_transform(instance.transform);
                transforms.push(InstanceTransform::from_trs(
                    world.translation,
                    world.rotation,
                    world.scale,
                ));
                let mut props: InstanceProperties = instance.properties;
                if props.flags.x > 0.5 && props.direction.w <= 0.0 {
                    let half = (mesh_half_extents * world.scale.abs()).max_element();
                    props.direction.w = half.max(1e-4);
                }
                if opacity < 1.0 {
                    props.color.w *= opacity;
                    props.secondary_color.w *= opacity;
                }
                properties.push(props);
            }
            (transforms, properties)
        };
        let mesh_aabb = self
            .meshes
            .get(&mesh_handle)
            .and_then(bevy_gradmesh::culling::AABB::from_mesh);
        let instance_count = u32::try_from(transforms.len()).unwrap_or(u32::MAX);
        entity.insert((
            InstancedBatchData {
                mesh_id,
                instance_count,
                transforms,
                properties,
                dirty: true,
                render_state: batch.render_state(),
                mesh_aabb,
                lod_level: 0,
                lod_transition_weight: 0.0,
                custom_shader: batch.custom_shader().cloned(),
            },
            InstancedMeshKeepAlive(mesh_handle),
        ));
    }

    /// Removes all engine-managed material components from `entity`.
    pub(crate) fn remove_managed_materials(entity: &mut EntityCommands) {
        entity
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .remove::<NotShadowCaster>();
        #[cfg(feature = "gradmesh")]
        entity
            .remove::<MeshMaterial3d<GradMeshMaterial>>()
            .remove::<MeshMaterial2d<ColorMaterial>>()
            .remove::<MeshMaterial2d<GradMeshMaterial2d>>()
            .remove::<MeshMaterial2d<SdfMaterial2d>>();
    }

    /// Synchronizes the entity's material and shadow-casting state according to `node.material`.
    ///
    /// Proxy and invisible nodes attach no material component at all; `without_material` and
    /// `with_material` nodes leave custom Bevy materials intact while cleaning up any previous
    /// engine-managed material when `prev` transitions away from [`NodeMaterial::Managed`].
    pub(crate) fn sync_material<S>(
        &mut self,
        entity: &mut EntityCommands,
        prev: Option<&NodeMaterial>,
        node: &ViewNode<S>,
        opacity: f32,
        mode: Rendering,
        #[cfg(feature = "gradmesh")] render_config: RenderConfig,
    ) {
        if let Some(prev) = prev {
            if matches!(prev, NodeMaterial::Managed)
                && !matches!(node.material, NodeMaterial::Managed)
            {
                Self::remove_managed_materials(entity);
            }
            if let NodeMaterial::Custom(prev_custom) = prev {
                let same_type = match &node.material {
                    NodeMaterial::Custom(next) => {
                        prev_custom.component_type_id() == next.component_type_id()
                    }
                    _ => false,
                };
                if !same_type {
                    prev_custom.remove(entity);
                }
            }
        }
        match &node.material {
            NodeMaterial::Managed => {
                self.apply_material(
                    entity,
                    node,
                    opacity,
                    mode,
                    #[cfg(feature = "gradmesh")]
                    render_config,
                );
            }
            NodeMaterial::None | NodeMaterial::External => {
                set_shadow_casting(entity, node.casts_shadow);
            }
            NodeMaterial::Custom(custom) => {
                set_shadow_casting(entity, node.casts_shadow);
                if prev != Some(&node.material) {
                    custom.apply(entity);
                }
            }
        }
    }

    /// Gives the entity the material of `node`, drawn with `opacity` (the opacity of the node
    /// multiplied by those of its ancestors), replacing the other kind of material.
    ///
    /// Gradient shapes are drawn with the style of the node, or with the gradient of its color
    /// when it has none. Translucent ones fade through the alpha of the style, in steps so a fade
    /// does not need a new material every frame, and stop casting shadows.
    pub(crate) fn apply_material<S>(
        &mut self,
        entity: &mut EntityCommands,
        node: &ViewNode<S>,
        opacity: f32,
        mode: Rendering,
        #[cfg(feature = "gradmesh")] render_config: RenderConfig,
    ) {
        #[cfg(feature = "gradmesh")]
        if is_flat(mode) {
            entity
                .remove::<MeshMaterial3d<StandardMaterial>>()
                .remove::<MeshMaterial3d<GradMeshMaterial>>();
            self.apply_flat_material(entity, node, opacity, render_config);
            return;
        }
        #[cfg(feature = "gradmesh")]
        entity
            .remove::<MeshMaterial2d<ColorMaterial>>()
            .remove::<MeshMaterial2d<GradMeshMaterial2d>>()
            .remove::<MeshMaterial2d<SdfMaterial2d>>();
        #[cfg(not(feature = "gradmesh"))]
        let _ = mode;
        #[cfg(feature = "gradmesh")]
        if node.geometry.is_gradient() {
            let mut style = node
                .style
                .clone()
                .unwrap_or_else(|| gradient_style(node.color, render_config.gradient_shade));
            if opacity < 1.0 {
                style = style.with_alpha(
                    (opacity * render_config.alpha_steps).round() / render_config.alpha_steps,
                );
            }
            set_shadow_casting(entity, node.casts_shadow && style.casts_shadows());
            let material = self.pool.get_or_add(&style, &mut self.gradient);
            entity
                .insert(MeshMaterial3d(material))
                .remove::<MeshMaterial3d<StandardMaterial>>();
            return;
        }
        set_shadow_casting(entity, node.casts_shadow);
        let mut color = node.color;
        color.alpha *= opacity;
        let handle = self.materials.flat_3d(color, &mut self.flat);
        entity.insert(MeshMaterial3d(handle));
        #[cfg(feature = "gradmesh")]
        entity.remove::<MeshMaterial3d<GradMeshMaterial>>();
    }

    /// The `Mesh2d` counterpart of [`apply_material`](Self::apply_material): unlit colors and
    /// 2D gradients, which fade through their alpha.
    #[cfg(feature = "gradmesh")]
    fn apply_flat_material<S>(
        &mut self,
        entity: &mut EntityCommands,
        node: &ViewNode<S>,
        opacity: f32,
        render_config: RenderConfig,
    ) {
        if let Geometry::Sdf(base) = &node.geometry {
            let Some(sdf) = self.sdf_2d.as_mut() else {
                return;
            };
            let mut material = base.clone();
            material.uniform.color.w *= opacity;
            material.uniform.secondary_color.w *= opacity;
            material.uniform.border_color.w *= opacity;
            for stop in &mut material.uniform.ramp_colors {
                stop.w *= opacity;
            }
            let handle = self.materials.sdf_2d(material, sdf);
            entity
                .insert(MeshMaterial2d(handle))
                .remove::<MeshMaterial2d<ColorMaterial>>()
                .remove::<MeshMaterial2d<GradMeshMaterial2d>>();
            return;
        }
        let (Some(flat), Some(gradient)) = (self.flat_2d.as_mut(), self.gradient_2d.as_mut())
        else {
            return;
        };
        if node.geometry.is_gradient() {
            let mut style = node
                .style
                .clone()
                .unwrap_or_else(|| gradient_style(node.color, render_config.gradient_shade));
            if opacity < 1.0 {
                style = style.with_alpha(
                    (opacity * render_config.alpha_steps).round() / render_config.alpha_steps,
                );
            }
            let handle = self.materials.gradient_2d(&style, gradient);
            entity
                .insert(MeshMaterial2d(handle))
                .remove::<MeshMaterial2d<ColorMaterial>>()
                .remove::<MeshMaterial2d<SdfMaterial2d>>();
        } else {
            let mut color = node.color;
            color.alpha *= opacity;
            let handle = self.materials.flat_2d(color, flat);
            entity
                .insert(MeshMaterial2d(handle))
                .remove::<MeshMaterial2d<GradMeshMaterial2d>>()
                .remove::<MeshMaterial2d<SdfMaterial2d>>();
        }
    }
}
