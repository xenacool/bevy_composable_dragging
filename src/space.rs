//! The space a drag happens in, and the pointer that operators see.
//!
//! A drag resolves the pointer ray to a world point inside a [`DragSpace`]: a plane with any
//! origin and normal, an axis line, or a plane that faces the camera. Operators then work on
//! world positions and node transforms, so a drag on the ground, along an axis and on a
//! transform gizmo share one code path.

use std::fmt;

use bevy::math::{Dir3, Mat3, Quat, Vec2, Vec3};
use bevy::prelude::Ray3d;

use crate::owned::owned_fn;

/// A ray that is closer to parallel with an axis than this (the sine of the angle) cannot place
/// the pointer on it reliably.
const PARALLEL_LIMIT: f32 = 1e-4;

owned_fn! {
    /// Intersects a pointer ray with a custom surface, returning a world hit point.
    SurfaceRay<>, SurfaceRayCall, (ray: Ray3d) -> Option<Vec3>
}

owned_fn! {
    /// Projects a world point onto the nearest point on a custom surface.
    SurfaceProject<>, SurfaceProjectCall, (world: Vec3) -> Vec3
}

owned_fn! {
    /// Evaluates the outward surface normal at a world point.
    SurfaceNormal<>, SurfaceNormalCall, (world: Vec3) -> Dir3
}

/// Custom raycast and point-projection surface backing [`DragSpace::Surface`].
///
/// Built with single-owner cloneable closures (no shared ownership / `Arc`) so arbitrary surfaces
/// such as heightfields, multi-deck floors, or analytic curved shells compose directly with grab
/// offsets, [`Snap`](crate::ops::Snap), [`Constraint`](crate::Constraint), and drop transitions.
#[derive(Clone)]
pub struct SurfaceSpace {
    origin: Vec3,
    default_normal: Dir3,
    ray: SurfaceRay,
    project: Option<SurfaceProject>,
    normal: Option<SurfaceNormal>,
}

impl fmt::Debug for SurfaceSpace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SurfaceSpace")
            .field("origin", &self.origin)
            .field("default_normal", &self.default_normal)
            .finish_non_exhaustive()
    }
}

impl SurfaceSpace {
    /// Creates a surface from a raycast function, using `Vec3::ZERO` as origin and `Dir3::Y` as
    /// default normal.
    #[must_use]
    pub fn new(ray: impl Fn(Ray3d) -> Option<Vec3> + Clone + Send + Sync + 'static) -> Self {
        Self {
            origin: Vec3::ZERO,
            default_normal: Dir3::Y,
            ray: SurfaceRay::new(ray),
            project: None,
            normal: None,
        }
    }

    /// Sets the reference origin for local tangent coordinates.
    #[must_use]
    pub fn with_origin(mut self, origin: Vec3) -> Self {
        self.origin = origin;
        self
    }

    /// Sets the fallback normal used for tangent basis and floating lift.
    #[must_use]
    pub fn with_normal(mut self, normal: Dir3) -> Self {
        self.default_normal = normal;
        self
    }

    /// Sets a custom world-point projection onto the surface.
    #[must_use]
    pub fn with_project(
        mut self,
        project: impl Fn(Vec3) -> Vec3 + Clone + Send + Sync + 'static,
    ) -> Self {
        self.project = Some(SurfaceProject::new(project));
        self
    }

    /// Sets a per-point surface normal evaluator.
    #[must_use]
    pub fn with_normal_fn(
        mut self,
        normal: impl Fn(Vec3) -> Dir3 + Clone + Send + Sync + 'static,
    ) -> Self {
        self.normal = Some(SurfaceNormal::new(normal));
        self
    }

    /// Resolves `ray` against the surface, rejecting non-finite hits.
    #[must_use]
    pub fn resolve(&self, ray: Ray3d) -> Option<Vec3> {
        self.ray.call(ray).filter(|point| point.is_finite())
    }

    /// Projects `world` onto the surface if a projection function was provided.
    #[must_use]
    pub fn project_point(&self, world: Vec3) -> Vec3 {
        self.project.as_ref().map_or(world, |project| {
            let projected = project.call(world);
            if projected.is_finite() {
                projected
            } else {
                world
            }
        })
    }

    /// Evaluates the surface normal at `world`, falling back to `default_normal`.
    #[must_use]
    pub fn normal_at(&self, world: Vec3) -> Dir3 {
        self.normal
            .as_ref()
            .map_or(self.default_normal, |normal| normal.call(world))
    }
}

/// Where a drag moves the pointer to: a plane, an axis, a camera-facing plane, or a custom surface.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum DragSpace {
    /// The pointer is where the ray hits the plane through `origin` with the given `normal`.
    Plane {
        /// A point on the plane.
        origin: Vec3,
        /// The direction the plane faces.
        normal: Dir3,
    },
    /// The pointer is the point of the line through `origin` along `direction` that is nearest
    /// to the ray.
    Axis {
        /// A point on the line.
        origin: Vec3,
        /// The direction of the line.
        direction: Dir3,
    },
    /// A plane through the dragged node that faces the camera, fixed when the drag is pressed.
    /// It is turned into a [`Plane`](Self::Plane) at press time and never resolves rays itself.
    Screen,
    /// A custom raycast / projection surface (heightfield, curved shell, multi-deck floor, etc.).
    Surface(SurfaceSpace),
}

impl PartialEq for DragSpace {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Plane { origin, normal },
                Self::Plane {
                    origin: other_origin,
                    normal: other_normal,
                },
            ) => origin == other_origin && normal == other_normal,
            (
                Self::Axis { origin, direction },
                Self::Axis {
                    origin: other_origin,
                    direction: other_direction,
                },
            ) => origin == other_origin && direction == other_direction,
            (Self::Screen, Self::Screen) => true,
            _ => false,
        }
    }
}

impl Default for DragSpace {
    fn default() -> Self {
        Self::world_plane(0.0)
    }
}

impl DragSpace {
    /// The XY plane at depth `z`, the space of drags that do not ask for another one.
    #[must_use]
    pub fn world_plane(z: f32) -> Self {
        Self::Plane {
            origin: Vec3::new(0.0, 0.0, z),
            normal: Dir3::Z,
        }
    }

    /// The plane through `origin` that faces `normal`.
    #[must_use]
    pub fn plane(origin: Vec3, normal: Dir3) -> Self {
        Self::Plane { origin, normal }
    }

    /// The line through `origin` along `direction`.
    #[must_use]
    pub fn axis(origin: Vec3, direction: Dir3) -> Self {
        Self::Axis { origin, direction }
    }

    /// A plane through the dragged node that faces the camera.
    #[must_use]
    pub fn screen() -> Self {
        Self::Screen
    }

    /// A custom raycast surface space.
    #[must_use]
    pub fn surface(ray: impl Fn(Ray3d) -> Option<Vec3> + Clone + Send + Sync + 'static) -> Self {
        Self::Surface(SurfaceSpace::new(ray))
    }

    /// A custom surface space configured with a [`SurfaceSpace`] builder (origin, normal, and
    /// point projection).
    #[must_use]
    pub fn surface_space(surface: SurfaceSpace) -> Self {
        Self::Surface(surface)
    }

    /// A drag space projected onto a [`Heightmap`](crate::heightmap::Heightmap) surface using
    /// [`Heightmap::hit`](crate::heightmap::Heightmap::hit),
    /// [`Heightmap::surface`](crate::heightmap::Heightmap::surface), and
    /// [`Heightmap::normal_at`](crate::heightmap::Heightmap::normal_at).
    #[cfg(feature = "basic-terrain")]
    #[must_use]
    pub fn heightfield(map: crate::heightmap::Heightmap) -> Self {
        let origin = Vec3::new(map.grid().origin.x, map.base(), map.grid().origin.y);
        let ray_map = map.clone();
        let proj_map = map.clone();
        let norm_map = map;
        Self::Surface(
            SurfaceSpace::new(move |ray| ray_map.hit(ray))
                .with_origin(origin)
                .with_normal(Dir3::Y)
                .with_project(move |world| {
                    let y = proj_map.surface(Vec2::new(world.x, world.z));
                    Vec3::new(world.x, y, world.z)
                })
                .with_normal_fn(move |world| {
                    Dir3::new(norm_map.normal_at(Vec2::new(world.x, world.z))).unwrap_or(Dir3::Y)
                }),
        )
    }

    /// The space as it is during the drag. A [`Screen`](Self::Screen) space becomes the plane
    /// through `through` that faces against `camera_forward`; other spaces stay as they are.
    #[must_use]
    pub fn fixed(self, camera_forward: Dir3, through: Vec3) -> Self {
        match self {
            Self::Screen => Self::Plane {
                origin: through,
                normal: -camera_forward,
            },
            other => other,
        }
    }

    /// The point of the space the pointer ray lands on, or `None` when the ray does not reach it
    /// (a ray parallel to a plane, or pointing away from it, or an axis along the ray).
    #[must_use]
    pub fn resolve(&self, ray: Ray3d) -> Option<Vec3> {
        match self {
            Self::Plane { origin, normal } => {
                let denominator = normal.dot(*ray.direction);
                if denominator.abs() < f32::EPSILON {
                    return None;
                }
                let distance = normal.dot(*origin - ray.origin) / denominator;
                (distance >= 0.0).then(|| ray.get_point(distance))
            }
            Self::Axis { origin, direction } => {
                // The nearest points of two skew lines: reject rays whose closest approach falls
                // behind the ray origin (`ray_distance < 0`), matching `Plane::resolve`.
                let along = **direction;
                let toward = *ray.direction;
                let offset = *origin - ray.origin;
                let cosine = along.dot(toward);
                let denominator = 1.0 - cosine * cosine;
                if denominator < PARALLEL_LIMIT * PARALLEL_LIMIT {
                    return None;
                }
                let ray_dot = toward.dot(offset);
                let axis_dot = along.dot(offset);
                let ray_distance = (ray_dot - cosine * axis_dot) / denominator;
                if !ray_distance.is_finite() || ray_distance < 0.0 {
                    return None;
                }
                let distance = (cosine * ray_dot - axis_dot) / denominator;
                Some(*origin + along * distance)
            }
            Self::Screen => None,
            Self::Surface(surface) => surface.resolve(ray),
        }
    }

    /// The point of the space nearest to `world`.
    #[must_use]
    pub fn project_point(&self, world: Vec3) -> Vec3 {
        match self {
            Self::Plane { origin, normal } => world - **normal * normal.dot(world - *origin),
            Self::Axis { origin, direction } => {
                *origin + **direction * direction.dot(world - *origin)
            }
            Self::Screen => world,
            Self::Surface(surface) => surface.project_point(world),
        }
    }

    /// The direction the space faces: the normal of a plane, the direction of an axis, or the
    /// default normal of a custom surface. A node that floats while dragged is lifted along it.
    #[must_use]
    pub fn normal(&self) -> Dir3 {
        match self {
            Self::Plane { normal, .. } => *normal,
            Self::Axis { direction, .. } => *direction,
            Self::Screen => Dir3::Z,
            Self::Surface(surface) => surface.default_normal,
        }
    }

    /// The surface normal at `world` for [`Surface`](Self::Surface), or [`normal`](Self::normal)
    /// for analytic spaces.
    #[must_use]
    pub fn normal_at(&self, world: Vec3) -> Dir3 {
        match self {
            Self::Surface(surface) => surface.normal_at(world),
            _ => self.normal(),
        }
    }

    /// The origin of the space.
    #[must_use]
    pub fn origin(&self) -> Vec3 {
        match self {
            Self::Plane { origin, .. } | Self::Axis { origin, .. } => *origin,
            Self::Screen => Vec3::ZERO,
            Self::Surface(surface) => surface.origin,
        }
    }

    /// The two unit axes of the 2D basis of the space, for hull, Delaunay and natural-neighbor
    /// weights. The basis of the XY plane is `(X, Y)`, and an axis has the direction as its first
    /// axis.
    pub(crate) fn basis(&self) -> (Vec3, Vec3) {
        match self {
            Self::Plane { normal, .. } => {
                let reference = if normal.x.abs() < 0.9 {
                    Vec3::X
                } else {
                    Vec3::Y
                };
                let u = (reference - **normal * normal.dot(reference)).normalize();
                (u, normal.cross(u))
            }
            Self::Axis { direction, .. } => {
                let reference = if direction.x.abs() < 0.9 {
                    Vec3::X
                } else {
                    Vec3::Y
                };
                let v = (reference - **direction * direction.dot(reference)).normalize();
                (**direction, v)
            }
            Self::Screen => (Vec3::X, Vec3::Y),
            Self::Surface(surface) => {
                let normal = surface.default_normal;
                let reference = if normal.x.abs() < 0.9 {
                    Vec3::X
                } else {
                    Vec3::Y
                };
                let u = (reference - *normal * normal.dot(reference)).normalize();
                (u, normal.cross(u))
            }
        }
    }

    /// The coordinates of the point of the space nearest to `world`, in the 2D basis of the
    /// space: two perpendicular unit axes of the plane, or the direction of an axis and one
    /// perpendicular to it. Positions in the XY plane at depth `z` keep their `x` and `y`.
    #[must_use]
    pub fn local(&self, world: Vec3) -> Vec2 {
        let (u, v) = self.basis();
        let offset = world - self.origin();
        Vec2::new(offset.dot(u), offset.dot(v))
    }

    /// The world position of the local coordinates `local` (the inverse of [`local`](Self::local)
    /// for points of the space).
    #[must_use]
    pub fn from_local(&self, local: Vec2) -> Vec3 {
        let (u, v) = self.basis();
        self.origin() + u * local.x + v * local.y
    }

    /// World orientation aligning a local XY plane onto this drag space's 2D basis.
    pub(crate) fn plane_rotation(&self) -> Quat {
        let (axis_u, axis_v) = self.basis();
        let axis_w = axis_u.cross(axis_v).normalize_or_zero();
        if axis_w.length_squared() > 0.5 {
            Quat::from_mat3(&Mat3::from_cols(axis_u, axis_v, axis_w))
        } else {
            Quat::IDENTITY
        }
    }
}

/// The pointer as operators see it: the ray through the cursor and the world point it resolves
/// to in the space of the drag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    /// The ray from the camera through the cursor.
    pub ray: Ray3d,
    /// Where the ray lands in the [`DragSpace`] of the drag.
    pub point: Vec3,
}

impl Pointer {
    /// A pointer at `point`, with a ray that looks at it straight down the Z axis. This is how
    /// the pointer of a drag in the XY plane looks, and what tests use.
    #[must_use]
    pub fn at(point: impl Into<Vec3>) -> Self {
        let point = point.into();
        Self {
            ray: Ray3d::new(point + Vec3::Z * 10.0, Dir3::NEG_Z),
            point,
        }
    }

    /// The same pointer moved to `point`, keeping the ray.
    #[must_use]
    pub fn moved_to(self, point: Vec3) -> Self {
        Self { point, ..self }
    }
}

impl From<Vec2> for Pointer {
    fn from(point: Vec2) -> Self {
        Self::at(point.extend(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::space::Pointer;

    fn ray(origin: Vec3, toward: Vec3) -> Ray3d {
        Ray3d::new(origin, Dir3::new(toward - origin).unwrap())
    }

    #[test]
    fn the_world_plane_resolves_a_ray_to_its_hit() {
        let space = DragSpace::world_plane(2.0);
        let hit = space.resolve(ray(Vec3::new(1.0, 2.0, 10.0), Vec3::new(1.0, 2.0, 0.0)));
        assert!(hit.unwrap().distance(Vec3::new(1.0, 2.0, 2.0)) < 1e-5);
        assert_eq!(DragSpace::default(), DragSpace::world_plane(0.0));
    }

    #[test]
    fn rays_that_cannot_reach_a_plane_resolve_to_nothing() {
        let space = DragSpace::world_plane(0.0);
        let parallel = Ray3d::new(Vec3::new(0.0, 0.0, 5.0), Dir3::X);
        assert!(space.resolve(parallel).is_none());
        let away = Ray3d::new(Vec3::new(0.0, 0.0, -5.0), Dir3::NEG_Z);
        assert!(space.resolve(away).is_none());
    }

    #[test]
    fn a_tilted_plane_resolves_to_points_on_it() {
        let normal = Dir3::new(Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let space = DragSpace::plane(Vec3::new(0.0, 1.0, 0.0), normal);
        let hit = space
            .resolve(ray(Vec3::new(3.0, 4.0, 5.0), Vec3::new(0.0, 0.5, 0.5)))
            .unwrap();
        assert!(normal.dot(hit - Vec3::new(0.0, 1.0, 0.0)).abs() < 1e-4);
    }

    #[test]
    fn an_axis_resolves_to_the_point_nearest_the_ray() {
        let space = DragSpace::axis(Vec3::ZERO, Dir3::X);
        let hit = space
            .resolve(ray(Vec3::new(4.0, 3.0, 10.0), Vec3::new(4.0, 3.0, 0.0)))
            .unwrap();
        assert!(hit.distance(Vec3::new(4.0, 0.0, 0.0)) < 1e-4, "{hit}");
        // A slanted ray crossing above the axis resolves to the nearest point of the line.
        let slanted = space
            .resolve(ray(Vec3::new(0.0, 5.0, 5.0), Vec3::new(6.0, 0.0, 1.0)))
            .unwrap();
        assert!(slanted.y.abs() < 1e-5 && slanted.z.abs() < 1e-5);
    }

    #[test]
    fn an_axis_along_the_ray_does_not_resolve() {
        let space = DragSpace::axis(Vec3::ZERO, Dir3::Z);
        let along = Ray3d::new(Vec3::new(0.0, 0.0, 10.0), Dir3::NEG_Z);
        assert!(space.resolve(along).is_none());
        let nearly = Ray3d::new(
            Vec3::new(0.0, 0.0, 10.0),
            Dir3::new(Vec3::new(1e-6, 0.0, -1.0)).unwrap(),
        );
        assert!(space.resolve(nearly).is_none());
        let crossing = Ray3d::new(
            Vec3::new(1.0, 0.0, 10.0),
            Dir3::new(Vec3::new(-0.1, 0.0, -1.0)).unwrap(),
        );
        assert!(space.resolve(crossing).is_some());
    }

    #[test]
    fn a_screen_space_becomes_a_plane_facing_the_camera() {
        let fixed = DragSpace::screen().fixed(Dir3::NEG_Z, Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(fixed, DragSpace::plane(Vec3::new(1.0, 2.0, 3.0), Dir3::Z));
        assert!(
            fixed
                .resolve(ray(Vec3::new(1.0, 2.0, 10.0), Vec3::new(1.0, 2.0, 3.0)))
                .is_some()
        );
        assert!(
            DragSpace::screen()
                .resolve(Ray3d::new(Vec3::ZERO, Dir3::X))
                .is_none()
        );
        let other = DragSpace::world_plane(1.0);
        assert_eq!(other.clone().fixed(Dir3::NEG_Z, Vec3::ZERO), other);
    }

    #[test]
    fn projection_finds_the_nearest_point_of_the_space() {
        let plane = DragSpace::world_plane(1.0);
        assert_eq!(
            plane.project_point(Vec3::new(2.0, 3.0, 9.0)),
            Vec3::new(2.0, 3.0, 1.0)
        );
        let axis = DragSpace::axis(Vec3::new(0.0, 1.0, 0.0), Dir3::X);
        assert_eq!(
            axis.project_point(Vec3::new(5.0, 7.0, 2.0)),
            Vec3::new(5.0, 1.0, 0.0)
        );
    }

    #[test]
    fn the_local_basis_of_the_xy_plane_is_x_and_y() {
        let space = DragSpace::world_plane(3.0);
        assert!(
            space
                .local(Vec3::new(2.0, -4.0, 3.0))
                .distance(Vec2::new(2.0, -4.0))
                < 1e-5
        );
        assert!(
            space
                .from_local(Vec2::new(2.0, -4.0))
                .distance(Vec3::new(2.0, -4.0, 3.0))
                < 1e-5
        );
    }

    #[test]
    fn local_coordinates_round_trip_on_tilted_planes_and_axes() {
        let tilted = DragSpace::plane(
            Vec3::new(1.0, 2.0, 3.0),
            Dir3::new(Vec3::new(0.3, -1.0, 0.6)).unwrap(),
        );
        for local in [Vec2::new(1.0, 2.0), Vec2::new(-3.0, 0.5)] {
            let world = tilted.from_local(local);
            assert!(tilted.project_point(world).distance(world) < 1e-4);
            assert!(tilted.local(world).distance(local) < 1e-4);
        }
        let ground = DragSpace::plane(Vec3::ZERO, Dir3::Y);
        let world = ground.from_local(Vec2::new(2.0, 3.0));
        assert!(world.y.abs() < 1e-5);
        assert!((world.x - 2.0).abs() < 1e-5 && (world.z + 3.0).abs() < 1e-5);
        let axis = DragSpace::axis(Vec3::new(1.0, 0.0, 0.0), Dir3::Y);
        assert!((axis.local(Vec3::new(1.0, 4.0, 0.0)).x - 4.0).abs() < 1e-5);
    }

    #[test]
    fn distances_in_the_local_basis_match_world_distances() {
        let space = DragSpace::plane(Vec3::ONE, Dir3::new(Vec3::new(1.0, 2.0, 3.0)).unwrap());
        let a = space.from_local(Vec2::new(0.5, 1.0));
        let b = space.from_local(Vec2::new(-2.0, 3.0));
        assert!((space.local(a).distance(space.local(b)) - a.distance(b)).abs() < 1e-4);
    }

    #[test]
    fn an_axis_rejects_rays_whose_closest_point_lies_behind_the_origin() {
        let space = DragSpace::axis(Vec3::ZERO, Dir3::X);
        // Ray pointing straight away from the axis.
        let away = Ray3d::new(Vec3::new(4.0, 3.0, 10.0), Dir3::Z);
        assert!(space.resolve(away).is_none());

        // Diverging horizon ray from a camera above and in front of the axis: skew-line closest
        // approach is behind the camera (`t_ray < 0`).
        let diverging = Ray3d::new(
            Vec3::new(0.0, 1.0, 5.0),
            Dir3::new(Vec3::new(1.0, 0.2, 0.0)).unwrap(),
        );
        assert!(space.resolve(diverging).is_none());

        // Ray starting right on the axis pointing perpendicularly (`t_ray == 0`) still resolves.
        let on_axis = Ray3d::new(Vec3::new(2.5, 0.0, 0.0), Dir3::Y);
        let hit = space.resolve(on_axis).expect("t_ray == 0 should resolve");
        assert!(hit.distance(Vec3::new(2.5, 0.0, 0.0)) < 1e-5);
    }

    mod props {
        use proptest::prelude::*;

        use super::*;

        fn unit_dir() -> impl Strategy<Value = Dir3> {
            (-10.0_f32..10.0, -10.0_f32..10.0, -10.0_f32..10.0)
                .prop_filter_map("non-zero direction", |(x, y, z)| {
                    Dir3::new(Vec3::new(x, y, z)).ok()
                })
        }

        fn vec3_range() -> impl Strategy<Value = Vec3> {
            (-20.0_f32..20.0, -20.0_f32..20.0, -20.0_f32..20.0)
                .prop_map(|(x, y, z)| Vec3::new(x, y, z))
        }

        proptest! {
            #[test]
            fn axis_resolve_only_accepts_forward_rays_and_lands_on_the_axis(
                axis_origin in vec3_range(),
                axis_dir in unit_dir(),
                ray_origin in vec3_range(),
                ray_dir in unit_dir(),
            ) {
                let space = DragSpace::axis(axis_origin, axis_dir);
                let ray = Ray3d::new(ray_origin, ray_dir);
                let offset = axis_origin - ray_origin;
                let cosine = axis_dir.dot(*ray_dir);
                let denom = 1.0 - cosine * cosine;
                let resolved = space.resolve(ray);
                if denom < PARALLEL_LIMIT * PARALLEL_LIMIT {
                    prop_assert!(resolved.is_none());
                } else {
                    let ray_dot = ray_dir.dot(offset);
                    let axis_dot = axis_dir.dot(offset);
                    let t_ray = (ray_dot - cosine * axis_dot) / denom;
                    if t_ray < 0.0 {
                        prop_assert!(resolved.is_none());
                    } else {
                        let p = resolved.expect("forward non-parallel ray must resolve");
                        prop_assert!(p.is_finite());
                        // Point must lie on the axis line.
                        let perp = (p - axis_origin).cross(*axis_dir).length();
                        prop_assert!(perp < 1e-3 * (1.0 + p.length()), "off-axis: {perp}");
                        // Closest point on the ray to `p` has non-negative parameter.
                        let t_check = (p - ray_origin).dot(*ray_dir);
                        prop_assert!(t_check >= -1e-2 * (1.0 + p.length()), "behind ray: {t_check}");
                    }
                }
            }
        }
    }

    #[test]
    fn custom_surface_space_resolves_projects_and_rejects_non_finite_hits() {
        // Parabolic dish y = 0.25 * (x^2 + z^2): intersect vertical rays and reject NaN.
        let surface = DragSpace::surface_space(
            SurfaceSpace::new(|ray: Ray3d| {
                if ray.origin.x > 100.0 {
                    return Some(Vec3::NAN);
                }
                if ray.direction.y >= -1e-4 {
                    return None;
                }
                let x = ray.origin.x;
                let z = ray.origin.z;
                let y = 0.25 * (x * x + z * z);
                (ray.origin.y >= y).then_some(Vec3::new(x, y, z))
            })
            .with_project(|p| Vec3::new(p.x, 0.25 * (p.x * p.x + p.z * p.z), p.z))
            .with_normal_fn(|p| {
                Dir3::new(Vec3::new(-0.5 * p.x, 1.0, -0.5 * p.z)).unwrap_or(Dir3::Y)
            }),
        );
        let hit = surface
            .resolve(Ray3d::new(Vec3::new(2.0, 10.0, 0.0), Dir3::NEG_Y))
            .expect("hits dish");
        assert!(hit.distance(Vec3::new(2.0, 1.0, 0.0)) < 1e-5);
        assert!(
            surface
                .resolve(Ray3d::new(Vec3::new(200.0, 10.0, 0.0), Dir3::NEG_Y))
                .is_none(),
            "non-finite hits must be rejected"
        );
        let projected = surface.project_point(Vec3::new(2.0, 99.0, 2.0));
        assert!(projected.distance(Vec3::new(2.0, 2.0, 2.0)) < 1e-5);
        assert!(surface.normal_at(Vec3::new(2.0, 1.0, 0.0)).x < 0.0);
    }

    #[cfg(feature = "basic-terrain")]
    #[test]
    fn heightfield_drag_space_matches_heightmap_hit_and_composes_with_across_plane() {
        use crate::heightmap::{Brush, Grid, Heightmap};
        use crate::ops::{Snap, across_plane};
        use crate::{DragModel, View, ViewNode};

        #[derive(Clone, Debug, PartialEq)]
        struct Marker {
            pos: Vec3,
            map: Heightmap,
        }

        let grid = Grid::new(bevy::math::UVec2::splat(2), 8, Vec2::splat(-4.0), 0.5);
        let map = Heightmap::new(grid, 0.0, -2.0, 4.0).raised(&Brush {
            center: Vec2::new(1.0, 1.0),
            radius: 2.5,
            amount: 2.0,
            falloff: 1.0,
        });
        let space = DragSpace::heightfield(map.clone());
        let ray = Ray3d::new(Vec3::new(1.0, 8.0, 1.0), Dir3::NEG_Y);
        let direct = map.hit(ray).expect("heightmap hit");
        let resolved = space.resolve(ray).expect("drag space hit");
        assert!(resolved.distance(direct) < 1e-5);

        // Composes with `across_plane` + `Snap` + `DragModel` while keeping marker on terrain.

        let start_y = map.surface(Vec2::ZERO);
        let initial = Marker {
            pos: Vec3::new(0.0, start_y, 0.0),
            map: map.clone(),
        };
        let mut model = DragModel::new(initial, |m: &Marker| {
            let map_for_space = m.map.clone();
            let map_for_apply = m.map.clone();
            View::new().with(
                ViewNode::rectangle("marker", Vec2::ONE)
                    .at(m.pos)
                    .draggable_in(DragSpace::heightfield(map_for_space), move || {
                        let map_snap = map_for_apply.clone();
                        across_plane(move |m: &Marker, delta| {
                            let next_xz = Vec2::new(m.pos.x + delta.x, m.pos.z + delta.z);
                            let y = map_snap.surface(next_xz);
                            Marker {
                                pos: Vec3::new(next_xz.x, y, next_xz.y),
                                map: m.map.clone(),
                            }
                        })
                        .snap(Snap::step(0.5))
                        .into()
                    }),
            )
        });
        model.set_transition_duration(0.0);
        assert!(model.begin_drag("marker", Vec3::new(0.0, start_y, 0.0)));
        assert!(model.update_drag(Vec3::new(1.05, 5.0, 0.95)));
        let (_, after) = model.commit_drag().expect("commit on heightfield");
        assert!((after.pos.x - 1.0).abs() < 1e-4, "{:?}", after.pos);
        assert!((after.pos.z - 1.0).abs() < 1e-4, "{:?}", after.pos);
        assert!(
            (after.pos.y - map.surface(Vec2::new(1.0, 1.0))).abs() < 1e-4,
            "marker must ride terrain surface"
        );
    }

    #[test]
    fn a_pointer_at_a_point_looks_down_the_z_axis() {
        let pointer = Pointer::at(Vec2::new(1.0, 2.0).extend(0.5));
        assert_eq!(pointer.point, Vec3::new(1.0, 2.0, 0.5));
        assert_eq!(*pointer.ray.direction, Vec3::NEG_Z);
        assert_eq!(
            Pointer::from(Vec2::new(3.0, 4.0)).point,
            Vec3::new(3.0, 4.0, 0.0)
        );
        assert_eq!(pointer.moved_to(Vec3::X).point, Vec3::X);
    }
}
