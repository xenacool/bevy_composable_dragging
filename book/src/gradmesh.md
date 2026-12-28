# Gradient Shapes with bevy_gradmesh

With the `gradmesh` feature (or `shapes-2d` and `shapes-3d`, which enable it) a node can be drawn with any shape of [`bevy_gradmesh`](https://github.com/xenacool/bevy_gradmesh), and a gradient style of its own.

```toml
bevy_composable_dragging = { version = "0.4", features = ["shapes-3d"] }
```

## Shapes as Geometry

`Geometry::Grad(Shape)` draws a node with a gradmesh `Shape`. `ViewNode::grad` takes the shape directly, and the other constructors build common ones:

```rust
use bevy::math::Vec3;
use bevy_composable_dragging::ViewNode;

ViewNode::<()>::sphere("ball", 0.5);
ViewNode::<()>::cuboid("block", Vec3::new(1.0, 0.4, 1.0), 0.05);
ViewNode::<()>::cylinder("disk", 0.5, 0.2);
```

These constructors use medium shape detail. For another detail, or for any shape the constructors do not cover, build the `Shape` yourself and pass it to `ViewNode::grad`.

`ViewNode::group` is an invisible node: it has no look of its own and only gives its children a shared parent, so moving it moves them all.

`ViewNode::sdf` takes an `SdfMaterial2d` and draws a flat signed-distance shape for a `Camera2d`.

## Styles

A node without a style is drawn with a gradient shaded from its color. Give it a `Style` to control the gradient:

```rust
use bevy::prelude::Color;
use bevy_gradmesh::Style;

node.with_color(Color::hsl(200.0, 0.7, 0.55))
    .with_style(Style::dual_directional_up(
        Color::hsl(200.0, 0.8, 0.22),
        Color::hsl(250.0, 0.85, 0.6),
    ))
```

Any `Style` of gradmesh works, so see its documentation for the full list.

## Blending

When a drag previews several states, the engine blends the nodes that exist in both. Styles blend with `Style::lerp` and shapes with `Shape::lerp`, so a gradient shifts and a shape morphs as the pointer travels between states. A node with a style blends with a node without one by taking the gradient derived from its color.

Shape morphs are quantized to 32 steps, which bounds the number of distinct meshes a blend builds.

## 2D Path Booleans, Strokes, and Offsets

Starting in `bevy_gradmesh` 0.4.1, the default `path-ops` module adds 2D boolean clipping (`Union`, `Intersect`, `Subtract`, `Xor`, `Divide`), Bezier stroke expansion (`expand_stroke`), and polygon offsetting (`offset_polygons`, `offset_path`). Every operation returns editable `Polygon2d` contours with a counter-clockwise outer ring and clockwise hole rings.

Pass a `Polygon2d` straight into `ViewNode::grad` as a flat 2D shape or a beveled 3D solid:

```rust
use bevy::math::Vec2;
use bevy_composable_dragging::ViewNode;
use bevy_gradmesh::path_ops::{BoolOp, FillRule, Path2d, boolean_paths};
use bevy_gradmesh::ShapeDetail;

let outer = Path2d::from_points(
    &[Vec2::new(-2.0, -2.0), Vec2::new(2.0, -2.0), Vec2::new(2.0, 2.0), Vec2::new(-2.0, 2.0)],
    true,
);
let hole = Path2d::from_points(
    &[Vec2::new(-0.7, -0.7), Vec2::new(0.7, -0.7), Vec2::new(0.7, 0.7), Vec2::new(-0.7, 0.7)],
    true,
);

if let Ok(polys) = boolean_paths(&outer, &hole, BoolOp::Subtract, FillRule::NonZero, 0.05) {
    for (idx, poly) in polys.iter().enumerate() {
        let _flat = ViewNode::<()>::grad(format!("flat-{idx}"), poly.to_shape(ShapeDetail::Low));
        let _solid = ViewNode::<()>::grad(
            format!("solid-{idx}"),
            poly.to_extruded_shape(0.5, 0.08, ShapeDetail::Low),
        );
    }
}
```

Flat `Polygon2d::to_shape` nodes use triangle-level outline picking, so pointer clicks inside carved holes pass straight through to nodes behind them.

- Interactive 2D Bezier boolean studio with `Divide` radial explode: `cargo run --example path_boolean_studio --features shapes-2d`.
- Interactive Bezier stroke caps/joins and dumbbell offset pinch-off lab: `cargo run --example stroke_and_offset_lab --features shapes-2d`.
- Live 2D boolean and offset profiles extruded into beveled 3D solids: `cargo run --example cookie_cutter_3d --features shapes-3d`.

## GPU-Instanced Nodes (`ViewNode::instanced`) and `MeshData`

When a scene scatters hundreds or thousands of repeated shapes, store per-instance transforms and `Style` attributes inside a `BatchInstances` Bevy asset and render the whole group as a single `ViewNode::instanced` entity backed by `bevy_gradmesh::InstancedBatchData`:

```rust
use bevy::prelude::*;
use bevy_composable_dragging::{BatchInstance, BatchInstances, InstancedBatch, ViewNode};
use bevy_gradmesh::{Shape, ShapeDetail, Style};

let style = Style::dual_directional_up(Color::srgb(0.12, 0.45, 0.55), Color::srgb(0.45, 0.88, 0.72));
let records: Vec<BatchInstance> = (0..256)
    .map(|i| {
        let x = (i % 16) as f32 * 0.4 - 3.0;
        let z = (i / 16) as f32 * 0.4 - 3.0;
        BatchInstance::with_style(Transform::from_xyz(x, 0.0, z), &style)
    })
    .collect();

let batch = InstancedBatch::add(
    &mut batch_assets,
    Shape::cone(0.12, 0.45, ShapeDetail::Low),
    records,
);
let _node = ViewNode::<()>::instanced("grove", batch);
```

Because `InstancedBatch` holds a `Handle<BatchInstances>`, cloning and comparing batches across speculative views runs in O(1), and the owning `ViewNode`'s world transform and effective opacity compose into every uploaded instance. Pass an `InstancedMesh::Mesh(mesh_geom)` (built from `bevy_gradmesh::MeshData::to_bevy_mesh()` and `MeshGeometry::add`) to instance custom procedural meshes with zero custom WGSL.

- Pass-aware 3D courtyard with 256 GPU-instanced crystals and Draft-to-Final `MeshData` handle swaps: `cargo run --example instanced_grove --features shapes-3d`.

*Towers of Hanoi in 3D where each gradmesh disk blends its gradient style as you drag it between pegs. Run `cargo run --example gradient_hanoi_3d --features shapes-3d`.*

*A 2D Kanban board using flat gradmesh cards whose gradient styles blend across columns. Run `cargo run --example gradient_kanban_2d --features shapes-2d`.*
