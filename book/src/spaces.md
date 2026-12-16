# Drag Spaces

A drag space resolves the pointer ray to a world point. Operators then work on world positions and node transforms, so drags on the ground, along an axis, and on a transform gizmo share one code path.

## Types of Drag Spaces

### Plane

The default space: a plane with any origin and normal.

```rust
use bevy_composable_dragging::DragSpace;
use bevy::math::{Dir3, Vec3};

// XY plane at z = 0 (default)
DragSpace::world_plane(0.0)

// Ground plane at y = 0
DragSpace::plane(Vec3::ZERO, Dir3::Y)
```

### Axis

Drag along a line. The pointer position is the nearest point on the line to the pointer ray. Rays whose closest point lies behind the ray origin (`t_ray < 0`, such as diverging past the horizon) resolve to `None` so the drag holds its previous valid frame cleanly instead of jumping. Used for gizmo translate and scale handles, and for any control that should move in one dimension.

```rust
// Drag along the Y axis
DragSpace::axis(Vec3::ZERO, Dir3::Y)

// Drag along a custom line through a point
DragSpace::axis(Vec3::new(1.0, 0.0, 0.0), Dir3::X)
```

### Screen

A plane through the dragged node that faces the camera, fixed when the drag starts. The node always moves toward the pointer from the camera's perspective, regardless of the scene's orientation. Useful for UI-like interactions in 3D scenes.

```rust
DragSpace::screen()
```

The screen space is recalculated only when the drag starts. If the camera moves during a drag, the plane stays fixed at its original orientation.

### Surface and Heightfield

Drag across an arbitrary curved surface, multi-story floor deck, collider, or terrain heightfield while keeping `along_axis`, `across_plane`, `paint_stroke`, `Snap`, and grab-offset preservation intact:

```rust
use bevy_composable_dragging::{DragSpace, SurfaceSpace};

// Minimal custom raycast surface:
let simple = DragSpace::surface(|ray| intersect_my_surface(ray));

// Full surface with point projection and per-point outward normals:
let globe = DragSpace::surface_space(
    SurfaceSpace::new(|ray| intersect_sphere(ray, 2.0))
        .with_project(|p| p.normalize_or(Vec3::Y) * 2.0)
        .with_normal_fn(|p| Dir3::new(p).unwrap_or(Dir3::Y)),
);

// Or wrap a `Heightmap` directly (requires `basic-terrain`):
let terrain_space = DragSpace::heightfield(heightmap.clone());
```

Query the surface normal at any world point with `DragSpace::normal_at(world)` (or `SurfaceSpace::normal_at(world)`). Run `cargo run --example surface_globe --features shapes-3d` to see pins gliding across a sphere with normal-aligned orientations and mid-drag axis switching.

## Switching Spaces Mid-Drag

Change the active constraint space during a live drag (for example, holding `Shift` or pressing `X`/`Y`/`Z` to lock a planar drag onto an axis, then releasing back to the plane) via `DragModel::set_active_space` and `DragModel::active_space`:

```rust
if model.is_dragging() {
    model.set_active_space(DragSpace::axis(anchor, Dir3::X));
}
```

`set_active_space` re-projects the grab offset smoothly so the dragged node never jumps or drops the session.

## Setting a Drag Space

```rust
use bevy_composable_dragging::{DragSpace, ViewNode};
use bevy::math::{Dir3, Vec3};

// Default: drags in the XY plane
ViewNode::sphere("default", 1.0)
    .draggable(|| /* spec */)

// Custom: drag on the ground
ViewNode::sphere("ground", 1.0)
    .draggable_in(
        DragSpace::plane(Vec3::ZERO, Dir3::Y),
        || /* spec */,
    )
```

## How Spaces Work

When you press a node, the engine resolves the pointer ray against the node's drag space:

1. **Plane**: intersect the ray with the plane
2. **Axis**: find the nearest point on the axis line to the ray (rejecting behind-camera intersections)
3. **Screen**: create a plane through the node facing the camera, then intersect
4. **Surface**: invoke the custom surface raycast (or `Heightmap::hit`) and preserve grab offsets via surface projection

Operators like `closest`, `between`, and `with_floating` work unchanged in any space. Gaps are measured after projecting positions onto the space, and 2D weights use the local basis of the space.

## Picking

A press picks the node whose oriented bounds the pointer ray hits first (`View::hit_test`), then grabs its nearest draggable ancestor. Nodes on higher render layers are picked first -- gizmo handles use layer 31 so they are always picked above scene geometry.

*Translate, rotate, and scale handles operating across `DragSpace::axis`, `DragSpace::plane`, and `DragSpace::screen()`. Run `cargo run --example gizmo_3d --features shapes-3d`.*

## Next Steps

- Smooth transitions with [Blending](./blending.md)
- Transform gizmos with [Gizmos](./gizmos.md)
