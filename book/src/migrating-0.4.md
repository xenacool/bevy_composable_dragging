# Migrating from 0.3 to 0.4

Version 0.4 adopts `bevy_gradmesh` 0.4, cleans up `DragLifecycleEvent`, and encapsulates `ViewNode`'s drag factory behind typed methods.

## `bevy_gradmesh` 0.4

The optional `gradmesh`, `shapes-2d`, and `shapes-3d` features now depend on `bevy_gradmesh` 0.4. If your app calls `bevy_gradmesh` directly alongside this crate, update removed free-function material presets (`opaque`, `dual_directional`, `imm_*`) to `Style::*(...).build()`, replace `From<&Style>` conversions with `style.build()` / `style.build_uniforms()`, and use the unified `Shape`/`Style`/`Transform` methods on `BatchRecorder`, `RetainedWorld`, and `ImmediateRecorder`.

Nodes built through `ViewNode::with_style(Style::...)` keep working with `Color::srgb` / `Color::srgba` and `Vec3` arguments:

```rust
use bevy::prelude::{Color, Vec3};
use bevy_composable_dragging::ViewNode;
use bevy_gradmesh::Style;

ViewNode::<()>::sphere("orb", 0.5).with_style(Style::dual_directional(
    Color::srgb(0.3, 0.2, 0.1),
    Color::srgb(0.9, 0.7, 0.5),
    Vec3::Y,
));
```

## `DragLifecycleEvent` and `DragLifecycleKind`

Previously, every variant of `DragLifecycleEvent<S>` repeated `node` and `before`. In 0.4, `DragLifecycleEvent<S>` is a struct carrying the shared gesture envelope (`node`, `before`, `kind`), and `DragLifecycleKind<S>` holds the per-transition payload (`Started`, `Committed { after, chained }`, `Cancelled`).

| 0.3 | 0.4 |
|-----|-----|
| `DragLifecycleEvent::Started { node, before }` | `DragLifecycleEvent { node, before, kind: DragLifecycleKind::Started }` (or `DragLifecycleEvent::started(node, before)`) |
| `DragLifecycleEvent::Committed { node, before, after, chained }` | `DragLifecycleEvent { node, before, kind: DragLifecycleKind::Committed { after, chained } }` (or `DragLifecycleEvent::committed(node, before, after, chained)`) |
| `DragLifecycleEvent::Cancelled { node, before }` | `DragLifecycleEvent { node, before, kind: DragLifecycleKind::Cancelled }` (or `DragLifecycleEvent::cancelled(node, before)`) |

Matching a committed event now reads `event.node` and `event.before` directly:

```rust
use bevy_composable_dragging::{DragLifecycleEvent, DragLifecycleKind};

fn inspect<S>(event: &DragLifecycleEvent<S>) {
    if let DragLifecycleKind::Committed { after, chained } = &event.kind {
        let _ = (&event.node, &event.before, after, chained);
    }
}
```

## `ViewNode` drag encapsulation

The `pub type DragFactory<S>` alias has been removed, and `ViewNode::drag` is now crate-internal. Call the typed methods on `ViewNode` instead:

| 0.3 | 0.4 |
|-----|-----|
| `node.drag.is_some()` / `node.drag.is_none()` | `node.is_draggable()` / `!node.is_draggable()` |
| `node.drag = None;` | `node = node.without_drag();` |
| `ViewNode::draggable(...)` / `draggable_by(...)` / `drag_spec(&state)` | Unchanged |

## New: `View::effective_opacities`

`View::effective_opacities(&self) -> HashMap<&str, f32>` is now public. Apps attaching custom components through `ViewNode::with_scene` (like `Text2d` + `TextColor` in `examples/graspable_math.rs`) can read ancestor-multiplied opacity directly without walking parent chains by hand.
