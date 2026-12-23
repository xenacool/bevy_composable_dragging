//! The geometry a [`ViewNode`](crate::ViewNode) is drawn with.

#[cfg(feature = "pbr")]
use std::hash::{Hash, Hasher};

use bevy::math::{Mat4, Vec3};
#[cfg(feature = "pbr")]
use bevy::mesh::VertexAttributeValues;
#[cfg(feature = "pbr")]
use bevy::prelude::{Assets, Handle, Mesh};
use bevy::prelude::{Ray3d, Transform};
#[cfg(feature = "gradmesh")]
use bevy_gradmesh::Shape;

#[cfg(feature = "gradmesh")]
use bevy_gradmesh::SdfMaterial2d;

/// The thinnest half extent of [`Geometry::bounds`], so flat shapes can still be hit by a ray.
const MIN_HALF_THICKNESS: f32 = 0.02;

/// The half thickness under which a gradient shape is flat, so a press hits what is drawn of it.
#[cfg(feature = "gradmesh")]
const FLAT: f32 = 1e-3;

/// How far a press may be outside the edge of a triangle of a drawn shape and still be on it, so
/// that the seam between two triangles is not a gap.
#[cfg(feature = "gradmesh")]
const EDGE: f32 = 1e-6;

/// The default number of steps a morph between two shapes is quantized to, which bounds the number of
/// distinct meshes a blend builds.
#[cfg(feature = "gradmesh")]
const DEFAULT_MORPH_STEPS: f32 = 32.0;

/// Render configuration for gradient shapes.
///
/// Inserted by [`DraggablePlugin`](crate::DraggablePlugin) with sensible defaults. Change the
/// values before adding the plugin, or replace the resource afterwards.
#[cfg(feature = "gradmesh")]
#[derive(bevy::ecs::resource::Resource, Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RenderConfig {
    /// The number of steps a morph between two shapes is quantized to. Higher values produce
    /// smoother transitions but create more distinct meshes. Default is 32.
    pub morph_steps: f32,
    /// The number of steps the alpha of a fading gradient is quantized to. Higher values produce
    /// smoother fades but create more distinct materials. Default is 16.
    pub alpha_steps: f32,
    /// How dark the bottom of the derived gradient is, as a fraction of the top color.
    /// Nodes without an explicit style get a gradient from their color to this shade.
    /// Default is 0.35.
    pub gradient_shade: f32,
}

#[cfg(feature = "gradmesh")]
impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            morph_steps: DEFAULT_MORPH_STEPS,
            alpha_steps: 16.0,
            gradient_shade: 0.35,
        }
    }
}

#[cfg(feature = "gradmesh")]
impl RenderConfig {
    /// Sets the morph steps.
    #[must_use]
    pub fn with_morph_steps(mut self, steps: f32) -> Self {
        self.morph_steps = steps.max(1.0);
        self
    }

    /// Sets the alpha steps.
    #[must_use]
    pub fn with_alpha_steps(mut self, steps: f32) -> Self {
        self.alpha_steps = steps.max(1.0);
        self
    }

    /// Sets the gradient shade.
    #[must_use]
    pub fn with_gradient_shade(mut self, shade: f32) -> Self {
        self.gradient_shade = shade.clamp(0.0, 1.0);
        self
    }
}

/// A local-space box around a [`Geometry`], used to pick nodes with a ray.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// The center of the box in the node's local space.
    pub center: Vec3,
    /// Half the size of the box along each local axis, never thinner than a small minimum.
    pub half_extents: Vec3,
    /// Whether the outline is round, so pointer hits are tested against an ellipsoid instead of
    /// the box.
    pub round: bool,
}

impl Bounds {
    fn new(center: Vec3, half_extents: Vec3, round: bool) -> Self {
        Self {
            center,
            half_extents: half_extents.max(Vec3::splat(MIN_HALF_THICKNESS)),
            round,
        }
    }
}

/// A mesh made by the application, such as generated terrain, that nodes can be drawn with.
///
/// The mesh is an asset: the application adds it to `Assets<Mesh>` and the view function holds
/// the [`Handle`], which is all a clone copies. Two values are the same geometry when their
/// handles are the same asset, so give a changed mesh a new asset, for example by adding the
/// rebuilt mesh when what it is made from is edited, and the old mesh is freed once no node
/// draws it. This is a stopgap for the missing `Shape::from_mesh` of `bevy_gradmesh`.
///
/// A mesh that is drawn with a gradient material (see [`Geometry::Mesh`]) needs the attributes
/// `bevy_gradmesh` gives its own meshes: positions, normals and `UV_0`, and optionally vertex
/// colors.
///
/// This needs the `pbr` feature, which brings Bevy's meshes.
#[cfg(feature = "pbr")]
#[derive(Clone, Debug)]
pub struct MeshGeometry {
    handle: Handle<Mesh>,
    center: Vec3,
    half_extents: Vec3,
}

#[cfg(feature = "pbr")]
impl MeshGeometry {
    /// The mesh behind `handle`, whose data is `mesh`. Its bounds are measured from its
    /// positions once, here.
    #[must_use]
    pub fn new(handle: Handle<Mesh>, mesh: &Mesh) -> Self {
        let (center, half_extents) = measure_mesh(mesh);
        Self {
            handle,
            center,
            half_extents,
        }
    }

    /// Adds `mesh` to `meshes` and returns the geometry that draws it.
    #[must_use]
    pub fn add(meshes: &mut Assets<Mesh>, mesh: Mesh) -> Self {
        let (center, half_extents) = measure_mesh(&mesh);
        Self {
            handle: meshes.add(mesh),
            center,
            half_extents,
        }
    }

    /// The handle of the mesh.
    #[must_use]
    pub fn handle(&self) -> &Handle<Mesh> {
        &self.handle
    }
}

#[cfg(feature = "pbr")]
impl PartialEq for MeshGeometry {
    fn eq(&self, other: &Self) -> bool {
        self.handle.id() == other.handle.id()
    }
}

#[cfg(feature = "pbr")]
impl Eq for MeshGeometry {}

#[cfg(feature = "pbr")]
impl Hash for MeshGeometry {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.handle.id().hash(state);
    }
}

/// The center and half extents of the box around the positions of `mesh`, which are zero for a
/// mesh without positions.
#[cfg(feature = "pbr")]
fn measure_mesh(mesh: &Mesh) -> (Vec3, Vec3) {
    let Some(VertexAttributeValues::Float32x3(points)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return (Vec3::ZERO, Vec3::ZERO);
    };
    if points.is_empty() {
        return (Vec3::ZERO, Vec3::ZERO);
    }
    let (low, high) = points
        .iter()
        .map(|point| Vec3::from(*point))
        .fold((Vec3::MAX, Vec3::MIN), |(low, high), point| {
            (low.min(point), high.max(point))
        });
    ((low + high) / 2.0, (high - low) / 2.0)
}

/// What a node looks like: a unit shape scaled by its transform, any `bevy_gradmesh` shape, or a
/// mesh of your own.
///
/// [`Rectangle`](Self::Rectangle) and [`Circle`](Self::Circle) are unit sized and flat, and are
/// sized by the node's scale. `Grad` shapes are drawn at their own dimensions in
/// world units; prefer animating the node's scale to animating the shape, since every distinct
/// morphed shape is a distinct mesh.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Geometry {
    /// A unit square in the XY plane.
    Rectangle,
    /// A circle with unit diameter in the XY plane.
    Circle,
    /// Any `bevy_gradmesh` shape, 2D or 3D, drawn with its gradient material.
    #[cfg(feature = "gradmesh")]
    Grad(Shape),
    /// A flat rectangle or ellipse with rounded corners and a border, drawn per pixel from a
    /// signed distance field. It is drawn at its own dimensions in world units, and two of the
    /// same kind blend with [`SdfMaterial2d::lerp`](bevy_gradmesh::SdfMaterial2d::lerp), which
    /// handles circle-to-rectangle morphs through corner radius.
    #[cfg(feature = "gradmesh")]
    Sdf(SdfMaterial2d),
    /// A mesh of your own, drawn at its own dimensions. With the `gradmesh` feature it is drawn
    /// with the gradient material, so its style applies; it never morphs, and a blend between
    /// two meshes takes the nearer one. It needs the `pbr` feature.
    #[cfg(feature = "pbr")]
    Mesh(MeshGeometry),
}

#[cfg(feature = "gradmesh")]
impl From<Shape> for Geometry {
    fn from(shape: Shape) -> Self {
        Self::Grad(shape)
    }
}

#[cfg(feature = "gradmesh")]
impl From<SdfMaterial2d> for Geometry {
    fn from(material: SdfMaterial2d) -> Self {
        Self::Sdf(material)
    }
}

#[cfg(feature = "pbr")]
impl From<MeshGeometry> for Geometry {
    fn from(mesh: MeshGeometry) -> Self {
        Self::Mesh(mesh)
    }
}

impl Geometry {
    /// Blends this geometry towards `other` by `t`.
    ///
    /// Two `Grad` shapes morph with `Shape::lerp`, with `t` quantized to 1/32 steps, and polygons
    /// with different point counts are resampled by gradmesh. Two SDF shapes blend with
    /// [`SdfMaterial2d::lerp`](bevy_gradmesh::SdfMaterial2d::lerp), which handles circle-to-rectangle
    /// morphs through corner radius. Everything else, including shapes of different kinds, comes
    /// from the nearer state.
    #[must_use]
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        self.lerp_with(other, t, None)
    }

    /// Like [`lerp`](Self::lerp), but with an explicit morph step count.
    #[must_use]
    pub fn lerp_with(&self, other: &Self, t: f32, morph_steps: Option<f32>) -> Self {
        #[cfg(not(feature = "gradmesh"))]
        let _ = morph_steps;
        match (self, other) {
            #[cfg(feature = "gradmesh")]
            (Self::Grad(a), Self::Grad(b)) => {
                let morph_steps = morph_steps.unwrap_or(DEFAULT_MORPH_STEPS);
                let steps = (t.clamp(0.0, 1.0) * morph_steps).round() / morph_steps;
                Self::Grad(a.lerp(b, steps))
            }
            #[cfg(feature = "gradmesh")]
            (Self::Sdf(a), Self::Sdf(b)) => {
                let morph_steps = morph_steps.unwrap_or(DEFAULT_MORPH_STEPS);
                let steps = (t.clamp(0.0, 1.0) * morph_steps).round() / morph_steps;
                Self::Sdf(a.lerp(b, steps))
            }
            _ if t < 0.5 => self.clone(),
            _ => other.clone(),
        }
    }

    /// The local-space bounds of the geometry.
    ///
    /// A `Grad` shape remembers its bounds, so asking again is free.
    #[must_use]
    pub fn bounds(&self) -> Bounds {
        match self {
            Self::Rectangle => Bounds::new(Vec3::ZERO, Vec3::new(0.5, 0.5, 0.0), false),
            Self::Circle => Bounds::new(Vec3::ZERO, Vec3::new(0.5, 0.5, 0.0), true),
            #[cfg(feature = "gradmesh")]
            Self::Grad(shape) => Bounds::new(
                shape.bounds().center(),
                shape.bounds().half_extents(),
                shape.is_round(),
            ),
            #[cfg(feature = "gradmesh")]
            Self::Sdf(material) => {
                let is_ellipse = material.uniform.shape.x >= 0.5;
                Bounds::new(Vec3::ZERO, (material.size() / 2.0).extend(0.0), is_ellipse)
            }
            #[cfg(feature = "pbr")]
            Self::Mesh(mesh) => Bounds::new(mesh.center, mesh.half_extents, false),
        }
    }

    /// Whether a press is tested against the drawn outline instead of the box of the geometry:
    /// a flat gradient shape, whose notches and holes are not part of it.
    #[cfg(feature = "gradmesh")]
    pub(crate) fn is_outline_picked(&self) -> bool {
        matches!(self, Self::Grad(shape) if shape.bounds().half_extents().z < FLAT)
    }

    /// Whether `point` of the plane of a flat gradient shape is on the drawn shape. Only
    /// meaningful when [`is_outline_picked`](Self::is_outline_picked) is true.
    #[cfg(feature = "gradmesh")]
    pub(crate) fn outline_contains(&self, point: bevy::math::Vec2) -> bool {
        let Self::Grad(shape) = self else {
            return true;
        };
        let mesh = shape.build();
        let Some(VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            return true;
        };
        let corner = |index: usize| bevy::math::Vec2::new(positions[index][0], positions[index][1]);
        let side =
            |from: bevy::math::Vec2, to: bevy::math::Vec2| (to - from).perp_dot(point - from);
        let triangles: Vec<usize> = mesh.indices().map_or_else(
            || (0..positions.len()).collect(),
            |indices| indices.iter().collect(),
        );
        triangles.as_chunks::<3>().0.iter().any(|triangle| {
            let (a, b, c) = (
                corner(triangle[0]),
                corner(triangle[1]),
                corner(triangle[2]),
            );
            let sides = [side(a, b), side(b, c), side(c, a)];
            sides.iter().all(|side| *side >= -EDGE) || sides.iter().all(|side| *side <= EDGE)
        })
    }

    /// Whether the geometry is drawn with the gradient material of `bevy_gradmesh`.
    #[cfg(feature = "gradmesh")]
    pub(crate) fn is_gradient(&self) -> bool {
        matches!(self, Self::Grad(_) | Self::Mesh(_))
    }
}

impl PartialEq for Geometry {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Rectangle, Self::Rectangle) => true,
            (Self::Circle, Self::Circle) => true,
            #[cfg(feature = "gradmesh")]
            (Self::Grad(a), Self::Grad(b)) => a == b,
            #[cfg(feature = "gradmesh")]
            (Self::Sdf(a), Self::Sdf(b)) => a.uniform == b.uniform,
            #[cfg(feature = "pbr")]
            (Self::Mesh(a), Self::Mesh(b)) => a.handle.id() == b.handle.id(),
            _ => false,
        }
    }
}

impl Eq for Geometry {}

impl std::hash::Hash for Geometry {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Self::Rectangle | Self::Circle => {}
            #[cfg(feature = "gradmesh")]
            Self::Grad(shape) => shape.hash(state),
            #[cfg(feature = "gradmesh")]
            Self::Sdf(material) => {
                let u = &material.uniform;
                let fixed = [
                    u.color,
                    u.secondary_color,
                    u.shape,
                    u.size,
                    u.gradient,
                    u.dash,
                    u.params,
                    u.border_color,
                    u.ramp_stops,
                ];
                for v in fixed
                    .iter()
                    .chain(u.vertices.iter())
                    .chain(u.ramp_colors.iter())
                {
                    v.x.to_bits().hash(state);
                    v.y.to_bits().hash(state);
                    v.z.to_bits().hash(state);
                    v.w.to_bits().hash(state);
                }
            }
            #[cfg(feature = "pbr")]
            Self::Mesh(mesh) => mesh.handle.id().hash(state),
        }
    }
}

/// Squared perpendicular distance from `point` to the forward half-line of `ray`.
pub(crate) fn ray_point_distance_sq(ray: Ray3d, point: Vec3) -> f32 {
    let offset = point - ray.origin;
    let along = offset.dot(*ray.direction).max(0.0);
    let closest = ray.origin + *ray.direction * along;
    point.distance_squared(closest)
}

/// The distance along `ray` at which it first enters the oriented `bounds` of a node with the
/// given world transform (zero when it starts inside), inflated by `world_slop` world units.
pub(crate) fn intersect(
    ray: Ray3d,
    world: &Transform,
    geometry: &Geometry,
    world_slop: f32,
) -> Option<f32> {
    let bounds = geometry.bounds();
    let affine = world.compute_affine();
    if affine.matrix3.determinant().abs() < f32::EPSILON {
        return None;
    }
    // The ray in the local space of the node. The direction is not renormalized, so distances
    // along the local ray are distances along the world ray.
    let inverse = affine.inverse();
    let origin = inverse.transform_point3(ray.origin) - bounds.center;
    let direction = inverse.transform_vector3(*ray.direction);
    let local_slop = if world_slop > 0.0 {
        let sx = affine.matrix3.x_axis.length().max(f32::EPSILON);
        let sy = affine.matrix3.y_axis.length().max(f32::EPSILON);
        let sz = affine.matrix3.z_axis.length().max(f32::EPSILON);
        Vec3::new(world_slop / sx, world_slop / sy, world_slop / sz)
    } else {
        Vec3::ZERO
    };
    let half = bounds.half_extents + local_slop;
    if bounds.round {
        let (o, d) = (origin / half, direction / half);
        let a = d.length_squared();
        let b = o.dot(d);
        let discriminant = b * b - a * (o.length_squared() - 1.0);
        if discriminant < 0.0 || a <= f32::EPSILON {
            return None;
        }
        let root = discriminant.sqrt();
        let (near, far) = ((-b - root) / a, (-b + root) / a);
        return if near >= 0.0 {
            Some(near)
        } else if far >= 0.0 {
            Some(0.0)
        } else {
            None
        };
    }
    let mut enter = f32::NEG_INFINITY;
    let mut leave = f32::INFINITY;
    for axis in 0..3 {
        let (o, d, h) = (origin[axis], direction[axis], half[axis]);
        if d.abs() < f32::EPSILON {
            if o.abs() > h {
                return None;
            }
            continue;
        }
        let (t1, t2) = ((-h - o) / d, (h - o) / d);
        enter = enter.max(t1.min(t2));
        leave = leave.min(t1.max(t2));
    }
    let distance = (enter <= leave && leave >= 0.0).then_some(enter.max(0.0))?;
    #[cfg(feature = "gradmesh")]
    if world_slop <= 0.0 && geometry.is_outline_picked() {
        // A drawn shape is only hit where it is drawn, as a press on a shape of an SVG is: the
        // ray is met with the plane of the shape, and the point must be on the shape.
        let local = origin + bounds.center;
        if direction.z.abs() < f32::EPSILON {
            return None;
        }
        let at = -local.z / direction.z;
        let point = local + direction * at;
        return (at >= 0.0 && geometry.outline_contains(point.truncate())).then_some(at);
    }
    Some(distance)
}

/// Expresses `world` relative to `parent_world`.
pub(crate) fn to_local(world: Transform, parent_world: Option<Transform>) -> Transform {
    let Some(parent_world) = parent_world else {
        return world;
    };
    let parent = parent_world.compute_affine();
    if parent.matrix3.determinant().abs() < f32::EPSILON {
        return world;
    }
    Transform::from_matrix(Mat4::from(parent.inverse()) * world.to_matrix())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_shapes_have_unit_bounds() {
        let rectangle = Geometry::Rectangle.bounds();
        assert!(!rectangle.round);
        assert_eq!(
            rectangle.half_extents.truncate(),
            bevy::math::Vec2::splat(0.5)
        );
        assert!(
            rectangle.half_extents.z > 0.0,
            "flat shapes keep a thickness"
        );
        assert!(Geometry::Circle.bounds().round);
    }

    #[test]
    fn unmorphable_geometries_come_from_the_nearer_one() {
        assert_eq!(
            Geometry::Rectangle.lerp(&Geometry::Circle, 0.25),
            Geometry::Rectangle
        );
        assert_eq!(
            Geometry::Rectangle.lerp(&Geometry::Circle, 0.75),
            Geometry::Circle
        );
    }

    #[cfg(feature = "pbr")]
    fn mesh_of(meshes: &mut Assets<Mesh>, width: f32, height: f32) -> Geometry {
        Geometry::Mesh(MeshGeometry::add(
            meshes,
            Mesh::from(bevy::prelude::Rectangle::new(width, height)),
        ))
    }

    #[cfg(feature = "pbr")]
    #[test]
    #[allow(
        clippy::mutable_key_type,
        reason = "the hash of a mesh never reads the bounds it remembers"
    )]
    fn a_mesh_is_identified_by_its_asset_alone() {
        use std::collections::HashSet;
        let mut meshes = Assets::<Mesh>::default();
        let a = mesh_of(&mut meshes, 2.0, 4.0);
        assert_eq!(a, a.clone(), "a clone is the same asset");
        let b = mesh_of(&mut meshes, 2.0, 4.0);
        assert_ne!(a, b, "the same data in another asset is another geometry");
        let set: HashSet<Geometry> = [a.clone(), a, b].into();
        assert_eq!(set.len(), 2);
    }

    #[cfg(feature = "pbr")]
    #[test]
    fn the_bounds_of_a_mesh_are_measured_from_its_positions() {
        let mut meshes = Assets::<Mesh>::default();
        let bounds = mesh_of(&mut meshes, 2.0, 4.0).bounds();
        assert!(bounds.center.length() < 1e-6);
        assert!((bounds.half_extents.x - 1.0).abs() < 1e-6);
        assert!((bounds.half_extents.y - 2.0).abs() < 1e-6);
        assert!(bounds.half_extents.z > 0.0, "a flat mesh keeps a thickness");
        assert!(!bounds.round);
        let empty = Geometry::Mesh(MeshGeometry::add(
            &mut meshes,
            Mesh::new(
                bevy::mesh::PrimitiveTopology::TriangleList,
                bevy::asset::RenderAssetUsages::default(),
            ),
        ));
        assert_eq!(empty.bounds().center, Vec3::ZERO);
    }

    #[cfg(feature = "pbr")]
    #[test]
    fn a_mesh_never_morphs_and_a_blend_takes_the_nearer_one() {
        let mut meshes = Assets::<Mesh>::default();
        let (a, b) = (
            mesh_of(&mut meshes, 1.0, 1.0),
            mesh_of(&mut meshes, 3.0, 3.0),
        );
        assert_eq!(a.lerp(&b, 0.25), a);
        assert_eq!(a.lerp(&b, 0.75), b);
        assert_eq!(a.lerp(&Geometry::Circle, 0.9), Geometry::Circle);
    }

    #[cfg(feature = "pbr")]
    #[test]
    fn a_mesh_geometry_exposes_its_handle() {
        let mut meshes = Assets::<Mesh>::default();
        let mesh = MeshGeometry::add(
            &mut meshes,
            Mesh::from(bevy::prelude::Rectangle::new(1.0, 1.0)),
        );
        assert!(meshes.contains(mesh.handle()));
        assert_eq!(Geometry::from(mesh.clone()), Geometry::Mesh(mesh));
    }

    #[cfg(feature = "gradmesh")]
    mod grad {
        use bevy::math::{Vec2, Vec3};
        use bevy_gradmesh::{Shape, ShapeDetail};

        use super::*;

        const DETAIL: ShapeDetail = ShapeDetail::Low;

        fn grad(shape: Shape) -> Geometry {
            Geometry::Grad(shape)
        }

        #[test]
        #[allow(
            clippy::mutable_key_type,
            reason = "the hash of a shape never reads the bounds it remembers"
        )]
        fn equal_shapes_are_equal_and_hash_alike() {
            use std::collections::HashSet;
            let a = grad(Shape::sphere(1.0, DETAIL));
            let b = grad(Shape::sphere(1.0, DETAIL));
            assert_eq!(a, b);
            let set: HashSet<Geometry> = [a, b, grad(Shape::sphere(2.0, DETAIL))].into();
            assert_eq!(set.len(), 2);
        }

        #[test]
        fn matching_shapes_morph() {
            let a = grad(Shape::sphere(1.0, DETAIL));
            let b = grad(Shape::sphere(3.0, DETAIL));
            assert_eq!(a.lerp(&b, 0.0), a);
            assert_eq!(a.lerp(&b, 1.0), b);
            assert_eq!(a.lerp(&b, 0.5), grad(Shape::sphere(2.0, DETAIL)));
        }

        #[test]
        fn morphs_are_quantized() {
            let a = grad(Shape::sphere(1.0, DETAIL));
            let b = grad(Shape::sphere(3.0, DETAIL));
            assert_eq!(a.lerp(&b, 0.5), a.lerp(&b, 0.5 + 0.004));
        }

        #[test]
        fn shapes_of_different_kinds_come_from_the_nearer_one() {
            let sphere = grad(Shape::sphere(1.0, DETAIL));
            let cuboid = grad(Shape::cuboid(Vec3::ONE, 0.0, DETAIL));
            assert_eq!(sphere.lerp(&cuboid, 0.4), sphere);
            assert_eq!(sphere.lerp(&cuboid, 0.6), cuboid);
            assert_eq!(sphere.lerp(&Geometry::Circle, 0.9), Geometry::Circle);
        }

        #[test]
        fn polygons_with_different_point_counts_morph() {
            let polygon = |sides: usize| {
                let points = (0..sides)
                    .map(|i| {
                        let angle = std::f32::consts::TAU * i as f32 / sides as f32;
                        Vec2::from_angle(angle)
                    })
                    .collect();
                grad(Shape::arbitrary_polygon(points, DETAIL))
            };
            let triangle = polygon(3);
            let square = polygon(4);
            assert_eq!(triangle.lerp(&square, 0.0), triangle);
            assert_eq!(triangle.lerp(&square, 1.0), square);
            let middle = triangle.lerp(&square, 0.5);
            assert_ne!(middle, triangle);
            assert_ne!(middle, square);
        }

        #[test]
        fn bounds_come_from_gradmesh() {
            let sphere = grad(Shape::sphere(1.5, DETAIL)).bounds();
            assert!(sphere.round);
            assert!((sphere.half_extents - Vec3::splat(1.5)).abs().max_element() < 0.05);

            let cuboid = grad(Shape::cuboid(Vec3::new(2.0, 4.0, 6.0), 0.0, DETAIL)).bounds();
            assert!(!cuboid.round);
            assert!(
                (cuboid.half_extents - Vec3::new(1.0, 2.0, 3.0))
                    .abs()
                    .max_element()
                    < 1e-3
            );

            let cylinder = grad(Shape::cylinder(1.0, 3.0, DETAIL)).bounds();
            assert!((cylinder.half_extents.y - 1.5).abs() < 1e-3);
            assert!((cylinder.half_extents.x - 1.0).abs() < 0.05);
        }

        #[test]
        fn a_flat_polygon_keeps_a_thickness() {
            let square = vec![
                Vec2::new(-1.0, -1.0),
                Vec2::new(1.0, -1.0),
                Vec2::new(1.0, 1.0),
                Vec2::new(-1.0, 1.0),
            ];
            let bounds = grad(Shape::arbitrary_polygon(square, DETAIL)).bounds();
            assert!((bounds.half_extents.x - 1.0).abs() < 1e-3);
            assert!(bounds.half_extents.z >= MIN_HALF_THICKNESS);
        }

        #[test]
        fn holed_polygon_from_path_ops_passes_clicks_through_its_hole() {
            use bevy_gradmesh::path_ops::{BoolOp, FillRule, Path2d, boolean_paths};

            let outer = Path2d::from_points(
                &[
                    Vec2::new(-2.0, -2.0),
                    Vec2::new(2.0, -2.0),
                    Vec2::new(2.0, 2.0),
                    Vec2::new(-2.0, 2.0),
                ],
                true,
            );
            let inner = Path2d::from_points(
                &[
                    Vec2::new(-0.8, -0.8),
                    Vec2::new(0.8, -0.8),
                    Vec2::new(0.8, 0.8),
                    Vec2::new(-0.8, 0.8),
                ],
                true,
            );
            let result = boolean_paths(&outer, &inner, BoolOp::Subtract, FillRule::NonZero, 0.05)
                .expect("subtract square hole");
            assert_eq!(result.len(), 1);
            assert_eq!(result[0].holes.len(), 1);

            let flat = grad(result[0].to_shape(DETAIL));
            assert!(flat.is_outline_picked());
            let ray_at = |x: f32, y: f32| {
                Ray3d::new(Vec3::new(x, y, 5.0), bevy::math::Dir3::NEG_Z)
            };
            assert!(
                intersect(ray_at(1.4, 0.0), &Transform::IDENTITY, &flat, 0.0).is_some(),
                "solid border wall should be picked"
            );
            assert!(
                intersect(ray_at(0.0, 0.0), &Transform::IDENTITY, &flat, 0.0).is_none(),
                "interior carved hole must let clicks pass through"
            );
            assert!(
                intersect(ray_at(2.5, 0.0), &Transform::IDENTITY, &flat, 0.0).is_none(),
                "outside bounding box should miss"
            );

            let solid = grad(result[0].to_extruded_shape(0.6, 0.08, DETAIL));
            assert!(!solid.is_outline_picked());
            let bounds = solid.bounds();
            assert!((bounds.half_extents.x - 2.0).abs() < 0.05);
            assert!((bounds.half_extents.y - 2.0).abs() < 0.05);
            assert!((bounds.half_extents.z - 0.3).abs() < 0.05);
        }
    }
}
