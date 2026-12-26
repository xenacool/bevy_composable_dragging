# 2D & 3D Snapping (`snapping2d` and `snapping`)

## 2D Magnetic & Clearance Snapping (`snapping2d`)

The `snapping2d` module requires no optional Cargo features and computes magnetic edge/center alignment, container clamping, obstacle clearance resolution, and alignment guide lines for 2D axis-aligned rectangles. Compose `snap_rect_2d` directly inside `ops::across_plane` or `ops::custom`:

```rust
use bevy::math::{Rect, Vec2};
use bevy_composable_dragging::snapping2d::{Snap2dConfig, snap_rect_2d};

let cfg = Snap2dConfig::new()
    .with_clearance(8.0)
    .with_snap_threshold(12.0)
    .with_container(Rect::from_center_size(Vec2::ZERO, Vec2::new(600.0, 400.0)))
    .with_container_margin(Vec2::splat(16.0));

let snapped = snap_rect_2d(desired_center, card_size, &neighbor_rects, &cfg);
// Use `snapped.center` (or `snapped.rect`) for state, and draw `snapped.guides` as alignment lines.
```

When a feasible placement exists inside the inset container with at least `clearance` separation from every obstacle (`rect_clearance(result.rect, obstacle) >= clearance`), `snap_rect_2d` sets `feasible = true` and returns the nearest valid position by searching the exact orthogonal clearance boundary grid.

## 3D Face Snapping (`snapping`)

The `snapping` module (available with the `gradmesh` / `shapes-3d` feature) computes flush face-to-face snap placements between convex 3D polyhedra in pure geometry, without a physics solver.

## Building a `Polyhedron`

Call `build_polyhedron(&shape)` once per distinct `bevy_gradmesh::Shape` to extract its mesh vertices and merge coplanar adjacent triangles into planar [`Face`] polygons (with outward unit normal, center, and area):

```rust
use bevy_composable_dragging::snapping::build_polyhedron;
use bevy_gradmesh::{Shape, ShapeDetail};

let shape = Shape::pyramid(4, 0.5, 0.6, ShapeDetail::Low);
let poly = build_polyhedron(&shape).expect("convex polyhedron");
assert!(poly.face_count() >= 5);
```

## Computing Non-Overlapping Face Snaps

Describe placed board pieces as `Tile3D { id, pos, rotation, poly }` and call `compute_snaps_3d` to enumerate all flush, non-overlapping snap poses (`Snap3D { pos, rotation, face_normal }`):

```rust
use bevy::math::{Quat, Vec3};
use bevy_composable_dragging::snapping::{Tile3D, compute_snaps_3d, overlaps_any_3d};

let snaps = compute_snaps_3d(&dragged_poly, &board_tiles, Some(dragged_id));
```

For every pair of faces with matching vertex counts:

1. `compute_snaps_3d` rotates the dragged face's normal to oppose the board face's outward normal and aligns their face centers with a small clearance gap.
2. Candidates are filtered with `overlaps_any_3d`, which runs a 3D Separating Axis Theorem (SAT) intersection check against all other `Tile3D` polyhedra.
3. Optional scoring: use `contact_area_ratio(board_face, drag_face)` (`0.0..=1.0`) when preferring snaps whose touching faces have similar areas.

Feed the resulting `Vec<Snap3D>` directly into `ops::closest_states(...)` with `.when_far(...)` inside a `substate` zipper so a dragged 3D tile smoothly snaps face-to-face near existing tiles and floats freely elsewhere.

## Example

Run `cargo run --example tactile_tessellations_3d --features shapes-3d` to drag cubes, pyramids, and prisms off a shelf and snap them face-to-face in 3D.
