# Heightmaps

The `heightmap` module (behind the `basic-terrain` feature) provides an editable terrain grid that a brush raises, lowers, and cuts holes in. It needs no rendering feature: the heightmap is plain data, and a renderer builds meshes from the chunks it marks as dirty.

## Creating a Heightmap

```rust
use bevy::math::{UVec2, Vec2};
use bevy_composable_dragging::heightmap::{Brush, Grid, Heightmap};

// 4x4 chunks, 16 vertices per side, 0.5 unit spacing
let grid = Grid::new(UVec2::new(4, 4), 16, Vec2::ZERO, 0.5);

// Flat terrain at height 0, range -1 to 3
let terrain = Heightmap::new(grid, 0.0, -1.0, 3.0);
```

## Editing with a Brush

```rust
let edited = terrain.raised(&Brush {
    center: Vec2::new(4.0, 4.0),  // brush position on the ground
    radius: 2.0,                   // how far it reaches
    amount: 1.0,                   // positive raises, negative lowers
    falloff: 1.0,                  // 1.0 = smooth, 0.0 = hard edge
});
```

## Reading the Terrain

```rust
// Height at a point (including over holes)
let height = terrain.surface(Vec2::new(4.0, 4.0));

// Height only where the ground exists (None over holes)
let height = terrain.height_at(Vec2::new(4.0, 4.0));

// Surface normal for lighting or collision
let normal = terrain.normal_at(Vec2::new(4.0, 4.0));

// Ray intersection for picking
if let Some(hit) = terrain.hit(ray) {
    println!("Hit at {}", hit);
}
```

## Chunks and Dirty Tracking

The grid is divided into chunks backed by two flat buffers (heights and holes), so cloning is two fast memory copies. Each chunk carries a dirty tag (`chunk_key`) that updates whenever its heights or holes are edited, letting your renderer rebuild only touched chunk meshes:

```rust
// Check every chunk for changes
for chunk in 0..terrain.chunk_count() {
    let key = terrain.chunk_key(chunk);
    if key != previous_keys[chunk] {
        // Rebuild the mesh for this chunk
        let heights = terrain.chunk_heights(chunk);
        let holes = terrain.chunk_holes(chunk);
    }
}
```

## Holes

Cut holes in the terrain without losing the height data underneath. Holes are a mask over the cells, so filling a hole restores the original height:

```rust
// Cut a hole
let with_hole = terrain.with_holes(Vec2::new(2.0, 2.0), 1.0, true);

// Fill it back -- the original height returns
let filled = with_hole.with_holes(Vec2::new(2.0, 2.0), 1.0, false);
```

## Continuous Segment Sweeps

Single-disc stamps leave beaded gaps when the cursor moves quickly. Sweep a brush or hole cut smoothly along any segment `[from, to]` using analytic distance-to-segment (and exact cell-slab coverage for holes):

```rust
// Gap-free raised ridge along [from, to]
let sculpted = terrain.raised_segment(from, to, &Brush {
    center: to,
    radius: 1.5,
    amount: 0.4,
    falloff: 0.9,
});

// In-place variant returning touched chunk indices
let mut map = terrain.clone();
let dirty_chunks = map.apply_segment(from, to, &brush);

// Gap-free hole trench (even when radius < pitch / 2)
let trench = terrain.with_holes_segment(from, to, 0.6, true);
```

## Integration with Views

Pair `DragSpace::heightfield` with `ops::paint_stroke` so rays hit the contoured 3D terrain directly, strokes accumulate continuously across fast drags, commit once on drop (one undo step in `DragHistory`), and revert completely on `Escape`:

```rust
use bevy::math::Vec3Swizzles;
use bevy_composable_dragging::ops::paint_stroke;
use bevy_composable_dragging::{DragSpace, ViewNode};

let space = DragSpace::heightfield(state.terrain.clone());
ViewNode::group("terrain-root")
    .draggable_in(space, || {
        paint_stroke(|state: &World, from, to| {
            let mut next = state.clone();
            next.terrain = next.terrain.raised_segment(from.xz(), to.xz(), &next.brush);
            next
        })
    })
```

*Interactive 3x3-chunk `Heightmap` sculpted with `DragSpace::heightfield`, `ops::paint_stroke`, `raised_segment`, `with_holes_segment` (`HoleEdge::Smooth`), and `DragHistoryPlugin` undo/redo. Run `cargo run --example heightmap_brush --features shapes-3d,basic-terrain`.*

For a full editor combining heightmaps, curve handles, and radial menus, see `kart_racer_editor` (`cargo run --example kart_racer_editor --features shapes-3d,basic-terrain`).

## Next Steps

- Build UI with [HUDs](./huds.md)
- Add menus with [Radial Menus](./radial.md)
