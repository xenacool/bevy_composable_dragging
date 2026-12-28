# Views and Nodes

A `View<S>` is a flat list of `ViewNode`s, each identified by a `NodeId` (a string). Nothing in a view touches the ECS; it is plain data that the engine evaluates cheaply for many speculative states.

## Building a View

```rust
use bevy_composable_dragging::{View, ViewNode};

fn view(state: &MyState) -> View<MyState> {
    View::new()
        .with(ViewNode::circle("a", 0.5).at_xy(Vec2::new(-1.0, 0.0)))
        .with(ViewNode::circle("b", 0.5).at_xy(Vec2::new(1.0, 0.0)))
}
```

## Node Geometry

Nodes handle several geometry types:

| Geometry | Method | Feature |
|----------|--------|---------|
| Circle (2D) | `ViewNode::circle(id, diameter)` | None |
| Rectangle (2D) | `ViewNode::rectangle(id, size)` | None |
| Sphere | `ViewNode::sphere(id, radius)` | `gradmesh` |
| Cuboid | `ViewNode::cuboid(id, size, roundness)` | `gradmesh` |
| Cylinder | `ViewNode::cylinder(id, radius, height)` | `gradmesh` |
| Cone | `ViewNode::cone(id, radius, height)` | `gradmesh` |
| Torus | `ViewNode::torus(id, radius, thickness)` | `gradmesh` |
| Disc | `ViewNode::disc(id, radius)` | `gradmesh` |
| Ring | `ViewNode::ring(id, outer, inner)` | `gradmesh` |
| Star | `ViewNode::star(id, points, outer, inner)` | `gradmesh` |
| SDF shape | `ViewNode::sdf(id, shape)` | `gradmesh` |
| Custom mesh | `ViewNode::mesh(id, mesh_geometry)` | `pbr` |
| External mesh + material | `ViewNode::mesh_with_material(id, mesh_geometry, material)` | `pbr` |
| GPU-instanced batch | `ViewNode::instanced(id, instanced_batch)` | `gradmesh` |
| Group | `ViewNode::group(id)` | `gradmesh` |

## Transforms and Hierarchy

Nodes accept full 3D transforms and parent-child hierarchy. A child node is positioned relative to its parent using `.with_parent()`:

```rust
View::new()
    .with(ViewNode::sphere("parent", 1.0).at(Vec3::new(0.0, 2.0, 0.0)))
    .with(ViewNode::sphere("child", 0.3)
        .with_parent("parent")
        .at(Vec3::new(1.5, 0.0, 0.0)))
```

Transform methods:
- `at(Vec3)`: full 3D position
- `at_xy(Vec2)`: 2D shorthand
- `with_rotation(Quat)`: full rotation
- `with_rotation_xy(f32)`: Z-axis rotation in radians
- `scaled(Vec3)`: full scale
- `scaled_xy(Vec2)`: uniform 2D scale

## Colors and Styles

```rust
ViewNode::sphere("colored", 1.0)
    .with_color(Color::srgb(0.9, 0.3, 0.2))
```

With the `gradmesh` feature, nodes can carry a `Style` for gradient shading:

```rust
use bevy::prelude::{Color, Vec3};
use bevy_gradmesh::Style;

ViewNode::sphere("gradient", 1.0)
    .with_style(Style::dual_directional(
        Color::srgb(0.3, 0.2, 0.1),
        Color::srgb(0.9, 0.7, 0.5),
        Vec3::Y,
    ))
```

## Presence and Opacity

Control how nodes appear and disappear during blends:

```rust
use bevy_composable_dragging::Presence;

ViewNode::sphere("fade", 1.0)
    .presence(Presence::Fade)            // fades in/out during blends
    .with_opacity(0.8)                   // semi-transparent
```

Presence options:
- `Presence::Fade`: node fades in and out
- `Presence::Emerge { from }` (shorthand `.emerge_from(id)`): node emerges from another node's position
- `Presence::Pop`: node appears instantly

*Geometry morphing and all three `Presence` modes (`Fade`, `Emerge`, and `Pop`) with overshoot. Run `cargo run --example morph_and_presence --features shapes-3d`.*

## Rendering Modes

```rust
// 3D spatial rendering (default)
ViewNode::sphere("spatial", 1.0).spatial()

// 2D flat rendering (requires gradmesh)
ViewNode::sphere("flat", 1.0).flat()
```

`ViewNode::spatial()` draws a node as a `Mesh3d` for a `Camera3d`, and `ViewNode::flat()` draws it as a `Mesh2d` for a `Camera2d`, overriding the plugin default. Together with `.on_layer()`, they build a HUD from ordinary nodes over a 3D scene: give the HUD nodes `.flat().on_layer(HUD)` and add a `Camera2d` with that layer and a higher `order` next to the scene camera. Each camera only draws the nodes on its own layers, and a press from it only picks those nodes, so the HUD and the scene never take presses from each other.

## Persistent ECS Components with `with_scene`

A node can carry persistent ECS components that survive state changes. `with_scene` takes a closure that returns a Bevy `Scene`, applied once when the node first appears. The node keeps its entity for as long as it is in the view, so the components and observers survive every change of state.

```rust
use bevy::prelude::*;

ViewNode::sphere("interactive", 1.0)
    .with_scene(|| (
        Name::new("My Node"),
        SomeCustomComponent,
    ))
```

The scene runs only for nodes that are actually shown, never during speculative preview evaluation. The engine owns the transform, mesh, material, render layers, picking, and visibility, so the scene cannot override them. The scene must not describe children, because the engine owns the node hierarchy.

## Layers

Nodes live on render layers for picking and rendering isolation:

```rust
ViewNode::sphere("hud", 1.0).on_layer(2)
```

Gizmo handles use layer 31 (`GIZMO_LAYER`) so they are always picked first.

## Visibility, Entity Lookup, and Pooling

Toggle node visibility declaratively without despawning `with_scene` components:

```rust
ViewNode::sphere("gizmo-tip", 0.3).visible(show_tip)
```

Setting `.visible(false)` sets `Visibility::Hidden` and `Pickable::IGNORE` while keeping the node's entity, mesh, material, and `with_scene` state intact; hidden nodes and their descendants are excluded from `View::hit_test` and `View::world_bounds()`.

When views add and remove many scene-free nodes across frames (timeline ticks, search lists, grid cells), `sync_nodes` recycles departing scene-free entities from a bounded internal pool (default cap `256`). Configure or disable the cap per plugin with `DraggablePlugin::with_max_pooled_entities(cap)` or `DraggableConfig::with_max_pooled_entities(cap)` (set `0` to despawn immediately). Parked entities have `DragNode<S>`, `Name`, `ChildOf`, meshes, and materials stripped so active ECS queries ignore them and weak-`AssetId` materials still free cleanly. Nodes with `with_scene` components are always despawned normally so custom components never leak.

## Subtree Memoization (`push_subtree` and `memo_key`)

Large scenes often change only one panel, room, or spline while hundreds of sibling nodes stay untouched. Tag a node with `.with_memo_key(key)` (any `Into<u64>`, including a `graph::Id`) and push its children inside `View::push_subtree`:

```rust
use bevy::prelude::*;
use bevy_composable_dragging::{View, ViewNode};

fn push_panel<S>(view: &mut View<S>, id: &str, content_hash: u64, pos: Vec2) {
    let root = ViewNode::rectangle(id.to_owned(), Vec2::new(2.0, 1.2))
        .at_xy(pos)
        .with_memo_key(content_hash);
    view.push_subtree(root, |v| {
        // Children with `parent: None` attach to the subtree root automatically.
        v.push(ViewNode::circle(format!("{id}-badge"), 0.25).at_xy(Vec2::new(0.7, 0.35)));
    });
}
```

`View::push_subtree` records the contiguous child span and folds any nested child `memo_key`s into the root key. When a node's key, parent, inherited opacity, and visibility match the previous frame, `sync_nodes` skips diffing its descendants in O(1) and updates only the root `Transform` if the whole subtree translated or rotated. Calling `View::get_mut` or `View::set_world_transform` on a descendant invalidates every enclosing subtree key automatically.

Inspect how much work the last sync pass saved through `NodeEntities::last_sync_visited()` and `NodeEntities::last_sync_skipped()`. Run `cargo run --example memoized_mosaic --features gradmesh,shared-graph` to see live visited and skipped counts on a 12-panel board.

Downstream ECS systems can inspect managed entities directly without scanning `Name` components:

```rust
use bevy_composable_dragging::{DragNode, NodeEntities};

fn highlight_nodes(
    entities: Res<NodeEntities<MyState>>,
    nodes: Query<&DragNode<MyState>>,
) {
    if let Some(entity) = entities.get("panel") {
        let _ = entity;
    }
    for node in &nodes {
        let _id: &str = node.id();
    }
}
```

For inspection, camera framing, and picking ergonomics, `View` and `ViewNode` also provide:
- `ViewNode::with_hit_slop_px(logical_px)`: overrides the screen-space pick margin on a thin handle or divider line for both mouse and touch pointers (set `0.0` to opt a node out of plugin-wide `PointerHitSlop`).
- `ViewNode::is_draggable(&self)` and `ViewNode::without_drag(self)`: inspect or strip a node's attached drag spec.
- `View::effective_opacities(&self)`: ancestor-multiplied opacity per node id, useful for keeping custom `with_scene` content (like `Text2d`) in sync during crossfades.
- `View::world_bounds(&self) -> Option<(Vec3, Vec3)>`: axis-aligned bounding box over all visible finite nodes (accounting for parent hierarchies, rotations, scales, and `Geometry::bounds()`).
- `View::hit_test_in_slop(&self, ray, visible, slop)`: inflates pickable bounds by `slop` world units (exact hits beat slop hits; slop ties break by smallest ray-to-center perpendicular distance).

## Next Steps

- Learn how to make nodes draggable with [Operators](./operators.md)
- Control where drags happen with [Drag Spaces](./spaces.md)
