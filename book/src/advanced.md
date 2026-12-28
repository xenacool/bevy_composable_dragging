# Advanced Topics

## Custom Operators

Build a custom operator by returning a `DragSpec` from a function. The spec compiles once per drag into a `DragBehavior`, a closure from the `Pointer` to the `Frame` to show:

```rust
use bevy_composable_dragging::{DragSpec, DragContext, Frame};
use bevy_composable_dragging::ops::custom;

/// Always drops on `target`, whatever the pointer does.
fn always<S: Clone + Send + Sync + 'static>(target: S) -> DragSpec<S> {
    custom(move |context: &DragContext<S>| {
        let view = context.render(&target);
        let context = context.clone();
        let target = target.clone();
        Box::new(move |pointer| {
            let gap = context.gap_in(&view, &pointer);
            Frame::new(view.clone(), target.clone(), gap)
        })
    })
}
```

Build frames with `Frame::new` so your operator keeps working when frames gain fields.

## Custom Modifiers

A modifier wraps another spec. `DragSpec::wrap` is the extension point for it, and the counterpart of Dragology's `modifier`: it runs once per drag with the context and the compiled behavior of the wrapped spec, and returns the behavior that replaces it. The wrapper can keep state between frames, change the pointer on the way in and change the frame on the way out:

```rust
use bevy_composable_dragging::DragSpec;

/// Lets the wrapped spec see a pointer that trails the real one.
fn smooth_pointer<S: Clone + Send + Sync + 'static>(
    spec: DragSpec<S>,
    follow: f32,
) -> DragSpec<S> {
    spec.wrap(move |_context, mut inner| {
        let mut trailing = None;
        Box::new(move |pointer| {
            let from = trailing.unwrap_or(pointer.point);
            let point = from.lerp(pointer.point, follow.clamp(0.0, 1.0));
            trailing = Some(point);
            inner(pointer.moved_to(point))
        })
    })
}
```

State lives in the closure, so every drag starts afresh. When a modifier needs neither the context nor state, `change_frame` (remap the pointer point), `change_gap` and `change_result` (rewrite the frame) are shorter.

## Tuning Defaults

Values that used to be fixed are options with the old values as defaults:

| Option | Default | What it does |
|---|---|---|
| `FloatingOptions::with_lift` | `0.5` | How far a floating node is lifted along the normal of the drag space |
| `OverlayOptions::with_lift` | `1.0` | How far overlay nodes are lifted above the preview |
| `BetweenOptions::with_sharpness` | `1.0` | How strongly `between` pulls towards the nearest target |
| `DragModel::set_transition_duration` | `0.2` | Seconds the animation after a drop takes |

```rust
use bevy_composable_dragging::ops::{FloatingOptions, OverlayOptions};

spec.with_floating_options(FloatingOptions::new().with_lift(2.0))
    .with_overlay_options(|frame| marks(frame), OverlayOptions::new().with_lift(3.0))
```

## Parameters and Constraints

The `param!` macro builds getter/setter pairs for `f32` fields:

```rust
use bevy_composable_dragging::{param, Param};
use bevy_composable_dragging::constraint;

struct Meeting { start: f32 }
struct Schedule { meetings: Vec<Meeting> }

let second_start = param!(Schedule, meetings[1].start);

// Constrain a parameter to a range
let bounded = constraint::in_range(
    param!(Schedule, meetings[0].start),
    0.0, 24.0,
);
```

Combine constraints:

```rust
use bevy_composable_dragging::constraint::{and, less_than, at_least};

let ordered = and([
    at_least(param!(State, x), 0.0),
    less_than(param!(State, x), param!(State, y)),
]);
```

Set parameter scale for faster solver convergence:

```rust
let scaled = param!(State, pixel_x).with_scale(100.0);
```

## Chaining Drags

`.with_chaining()` continues a drag after switching states:

```rust
use bevy_composable_dragging::ops::closest_states;

ViewNode::circle("item", 0.3).draggable(|| {
    closest_states(states).with_chaining()
})
```

The `Chaining` struct controls which node and spec continue the drag:

```rust
use bevy_composable_dragging::Chaining;

Chaining::<MyState>::new()
    .dragging("new_node")
    .following(new_spec)
    .with_transition(0.2)
```

## Branch Transitions

When a spec switches between branches (e.g., from one target to another), the preview blends:

```rust
DragSpec::new(|ctx| /* ... */)
    .with_branch_transition(0.15)  // 150ms blend
```

## Drop Transitions

Control the animation duration after a drop:

```rust
DragSpec::new(|ctx| /* ... */)
    .with_drop_transition(0.3)  // 300ms animation
```

## Custom Meshes and External Handle Swaps

Use application-generated meshes as node geometry (requires the `pbr` feature):

```rust
use bevy::prelude::*;
use bevy_composable_dragging::{Bounds, MeshGeometry, ViewNode};

// Register a Bevy Mesh once and measure its local-space bounds automatically:
let mesh_geom = MeshGeometry::add(&mut meshes, my_mesh);
let _node = ViewNode::<()>::mesh("terrain", mesh_geom);

// Or wrap an existing Handle<Mesh> with explicit bounds and a custom Material handle:
let draft_or_final = MeshGeometry::from_handle(mesh_handle, Bounds::new(Vec3::ZERO, Vec3::splat(1.0), false));
let _swappable = ViewNode::<()>::mesh_with_material("crystal", draft_or_final, material_handle);
```

`MeshGeometry` compares by `Handle<Mesh>` id. Swapping to a new mesh handle or material handle (for example, promoting an async Draft asset to a Final mesh) updates `Mesh3d`, `MeshMaterial3d<M>`, and `Aabb` in place without despawning the entity or resetting `with_scene` components.

## Pass-Aware Views (`EvalPass`)

By default, `DraggablePlugin::new` and `DragModel::new` run the same `Fn(&S) -> View<S>` closure for speculative drop probing, live drag previews, and settled states. For procedural scenes where full geometry synthesis is expensive, build a pass-aware view with `ViewFn::with_pass`, `DraggablePlugin::new_with_pass`, or `DragModel::new_with_pass`:

```rust
use bevy_composable_dragging::{DraggablePlugin, EvalPass, View, ViewNode};

fn view(state: &SceneState, pass: EvalPass) -> View<SceneState> {
    let mut view = View::new();
    // Always emit draggable anchors so operators can measure drop gaps during Probe.
    push_anchors(&mut view, state);
    match pass {
        EvalPass::Probe => {}
        EvalPass::InteractiveDrag => push_draft_preview(&mut view, state),
        EvalPass::Settled => push_final_scene(&mut view, state),
    }
    view
}

// Register with the plugin (or DragModel::new_with_pass in headless code):
let _plugin = DraggablePlugin::new_with_pass(SceneState::default(), view);
```

Operators like `closest`, `between_with`, `drop_target`, `vary`, and `when_far` evaluate candidate states under `EvalPass::Probe`, upgrade only the winning live preview to `EvalPass::InteractiveDrag`, and invoke `EvalPass::Settled` when the drag commits, cancels, or rests. Custom operators can call `context.probe(&state)` or `context.render_in(&state, pass)` directly. Run `cargo run --example instanced_grove --features shapes-3d` to see Draft-to-Final swaps across all three passes.

## Mixing 2D and 3D

Overlay a 2D HUD on a 3D scene by mixing rendering modes:

```rust
use bevy_composable_dragging::SdfShape;

// 3D scene nodes (default)
ViewNode::sphere("object", 1.0)

// 2D HUD nodes
ViewNode::sdf("panel", SdfShape::rect(Vec2::new(200.0, 100.0)).with_corner_radius(8.0))
    .flat()
    .on_layer(2)
```

## Physics Integration

Combine dragging with physics engines like `avian3d`. The `physics_lab` example demonstrates dragging shapes onto a grid, simulating them with rigid bodies, and grabbing bodies during simulation.

## Undo / Redo History (`DragHistory`)

Add `DragHistoryPlugin<S>` to record one undoable transaction per committed non-noop drag (`before != after`) while automatically excluding speculative preview frames, cancelled drags, and no-op clicks:

```rust
use std::time::Duration;
use bevy_composable_dragging::{DragHistory, DragHistoryPlugin, DragModel};

app.add_plugins(
    DragHistoryPlugin::<MyState>::new(128)
        .with_coalesce_window(Duration::from_millis(400)),
);

fn handle_undo(
    keys: Res<ButtonInput<KeyCode>>,
    mut model: ResMut<DragModel<MyState>>,
    mut history: ResMut<DragHistory<MyState>>,
) {
    if keys.just_pressed(KeyCode::KeyZ) {
        history.undo(&mut model);
    } else if keys.just_pressed(KeyCode::KeyY) {
        history.redo(&mut model);
    }
}
```

Use `history.checkpoint(&mut model, next_state)` (or `history.record_transition(before, after)`) to record non-drag mutations onto the same stack.

## Pointer Hit-Slop & Multi-Touch Handoff (`PointerHitSlop`, `TouchConfig`)

Give thin handles, divider lines, and touch targets a forgiving screen-space pick radius without altering exact mesh hit priority. Both `PointerHitSlop` and `TouchConfig` are stored per state `S` in `DraggableConfig<S>`, and individual nodes can override the logical-pixel margin with `ViewNode::with_hit_slop_px(px)` (or pass `0.0` to opt out):

```rust
use bevy_composable_dragging::{DraggablePlugin, PointerHitSlop, TouchConfig, ViewNode};

DraggablePlugin::new(initial, view)
    .with_pointer_hit_slop(PointerHitSlop::new().with_mouse_px(6.0).with_touch_px(20.0))
    .with_touch_config(TouchConfig::new().with_cancel_on_multi_touch(true));

// Or keep mouse picking pixel-exact globally and inflate only thin handles:
let divider = ViewNode::rectangle("divider", Vec2::new(2.0, 180.0))
    .with_hit_slop_px(10.0);
```

Exact mesh hits on external widgets, draggable nodes, and closer occluders always win over slop hits. Pressing a second finger during a touch drag cancels the drag and suppresses new touch grabs until all fingers lift, handing off cleanly to multi-touch camera gestures.

## Multi-Plugin Isolation (`DraggableConfig<S>`), Activation, Layered Escape, and Click-Lock

- **Multiple `DraggablePlugin` instances in one `App`:** `DraggablePlugin<S>` stores its `Rendering`, `DragPlane`, `TouchConfig`, `PointerHitSlop`, `max_pooled_entities`, and `RenderConfig` inside a per-state `DraggableConfig<S>` resource. You can mount a 3D `Rendering::Spatial` viewport and a 2D `Rendering::Flat` minimap side by side, configure each with `.with_rendering(...)` / `.with_drag_plane(...)` / `.with_max_pooled_entities(...)`, and mutate `ResMut<DraggableConfig<S>>` at runtime without affecting other state types.
- **Pause / resume a plugin without `bevy_state`:** configure `.with_active(false)` on `DraggablePlugin` or toggle `ResMut<DraggableActive<S>>::set_active(bool)` at runtime. Deactivating mid-drag cancels any active session cleanly and automatically hides `LabelPlugin<S>` entities and pauses its `LabelCamera`; re-enabling restores them with the latest state.
- **Layered `Escape` handling:** check `model.consumed_escape()` (or `model.cancelled_this_frame()`) in `Update` systems so pressing `Escape` during a drag cancels only the drag without also closing an overlay or clearing selection on the same frame. Both flags clear automatically in `Last` without waking `DragModel` change detection.
- **Click-lock mode:** enable click-to-grab / click-to-drop globally with `DraggablePlugin::with_click_lock(true)`, per-node with `ViewNode::with_click_lock(bool)`, or at runtime via `DragModel::set_click_lock(bool)` / `DragModel::click_lock()`. Click-lock drop detection consults Bevy's `HoverMap`, so clicking a pickable non-`DragNode<S>` widget or overlay button does not accidentally drop the drag onto the scene behind it.

## Programmatic & Headless Model API

Drive or inspect `DragModel<S>` directly from Bevy systems or headless tests without a window or GPU:

- **Lifecycle events (`DragLifecycleEvent<S>`):** peek pending events with `model.events()` (used by `DragHistoryPlugin`) or drain them with `model.drain_events()`. Each event carries `{ node, before, kind }` where `kind` is `DragLifecycleKind::{Started, Committed { after, chained }, Cancelled}`.
- **Non-drag mutations (`patch_state`):** mutate external fields in-place via `model.patch_state(|s| ...)` without cancelling an active drag or triggering a full transition tween.
- **Headless gestures:** `model.begin_drag(id, point)`, `model.update_drag(point)`, `model.commit_drag()`, and `model.cancel_drag()` exercise the exact same drag state machine used by pointer input.

## Render Quantization (`RenderConfig`)

When using `gradmesh`, insert or configure the `RenderConfig` resource to tune mesh/material quantization:

- `morph_steps` (default `32.0`): quantization buckets for `Shape::lerp` morphing; higher counts give smoother morphs at the cost of more distinct cached meshes.
- `alpha_steps` (default `16.0`): quantization buckets for opacity fades on gradient materials.
- `gradient_shade` (default `0.35`): bottom shade factor for nodes that specify a flat color without an explicit `Style`.

## Performance

- Views are plain data, incurring zero ECS overhead for speculative evaluation.
- Pass-aware views (`EvalPass`) skip heavy synthesis during `Probe` and emit draft assets during `InteractiveDrag`, reserving full synthesis for `Settled`.
- Subtree memoization (`View::push_subtree` + `ViewNode::with_memo_key`) skips unchanged subtrees in O(1) so dragging one node inside a large scene visits O(dirty) nodes.
- GPU-instanced nodes (`ViewNode::instanced`) draw hundreds or thousands of repeated instances through a single `bevy_gradmesh::InstancedBatchData` entity.
- Geometry morphing is quantized to 32 steps.
- `Looks` pools `StandardMaterial`, `ColorMaterial`, `GradMeshMaterial2d`, and `SdfMaterial2d` with weak `AssetId` caches alongside `GradMeshMaterialPool`, deduplicating identical materials while still letting Bevy free unused assets cleanly on despawn.
- `sync_nodes` pools scene-free entities internally (up to `DraggableConfig::max_pooled_entities`, default `256`) to avoid spawn/despawn churn in changing views.
- A heightmap is two flat buffers, so a copy is two memory copies and an edit names only the chunks it reaches.
- Gizmo handles use a dedicated render layer for fast picking.

## Differences from Dragology

This port stays faithful to the operators and behavior of Dragology. These differences are deliberate:

- **Solver.** Dragology minimizes with COBYLA. The only COBYLA crate for Rust declares no license, so `vary` uses a Nelder-Mead search with a penalty stage instead (`src/solver.rs`). It reproduces the cases of Dragology's `optimization.test.ts` that are ported into the unit tests, including equality lines and a pin on a fixed distance from a point. It is meant for the one to three parameters that drags vary; with many parameters or hard curved constraints COBYLA may do better.
- **`between` drop rule.** Dragology drops onto the target nearest the pointer. The default here drops onto the target with the largest blend weight; `DropRule::NearestTarget` selects Dragology's rule.
- **`drop_target` bounds.** The default measures the target in the state the drag started from, so it keeps working when a drop removes the target. Dragology measures it in the target state; `drop_target_with_bounds` does that.
- **`with_overlay`.** The overlay is a list of ordinary non-draggable nodes, in the `overlay-` namespace, instead of SVG. There is no tree view or overlay visualization of operators.
- **`with_chaining`** and the chaining of `with_snap_radius_options` need a state that can be compared with `PartialEq`, because Dragology compares drop and start state with deep equality.
- **`substate`** previews keep all nodes draggable. The inner spec focuses on one node (a zipper over the view), merging its transform into the full view while preserving every sibling's drag factory.
- **`tactile_tessellations`.** A new tile starts at its palette item instead of the canvas origin, and the spec lifts the dragged tile instead of using a z-index from the dragged id. Resetting the grab offset (Dragology's `withInitContext({ anchorPos })`) keeps the tile center under the pointer, while polygon outlines draw as a larger polygon behind it. Snap candidates, the overlap test, rotation along the shortest arc, `when_far` and the trash bin behave as in the original.
- **3D drag spaces and gizmos are additions.** Dragology drags in the plane of the page. Here a drag resolves the pointer in a `DragSpace` (plane, axis or camera-facing plane), operators work on world positions and `Transform`s, nodes are picked by oriented bounds, and the value operators and `Gizmo` build on that. `Geometry::Grad` takes any `bevy_gradmesh` shape where Dragology renders SVG elements; text, filters and drop shadows have no counterpart.
- **Blending of different point counts.** Dragology morphs paths with different segment counts; `bevy_gradmesh` 0.4 resamples polygons of different lengths in `Shape::lerp`, so tiles that change their number of sides morph here too. Shapes of different kinds still come from the nearer state.
- **Not ported:** the SVG and React layer, the tree and path utilities, the studio and benchmark pages, `amb` (a helper of the demos), and the studio demos nodes and noodles, sticky notes, twisted trees, animate algebra and the spec designer.

The test cases of Dragology's `closest.test.tsx`, `userOps.test.tsx`, `math/delaunay.test.ts`, `math/natural-neighbor.test.ts` and `math/optimization.test.ts` are ported into the unit tests of `closest`, `custom`, `weights` and the solver.

## Gallery

See the complete [Examples Index](./examples.md) for all 42 runnable examples and their Cargo feature flags, including `surface_globe`, `orbiting_planet`, `gears`, `carousel`, `scene_3d`, `gradmesh_showcase`, `instanced_grove`, and `memoized_mosaic`.

| Example | Description |
|---|---|
| `toggle` | `between` |
| `three_way` | `between` over three states |
| `reorder_list` | `closest` + floating |
| `ring_of_beads` | `closest` on a ring |
| `slider` | `vary` with a range constraint |
| `equal_constraint` | `vary` with `equal` constraint linking two parameters |
| `stickiness` | `closest` with stickiness bias toward the current branch |
| `clock` | `vary` one angle |
| `constellation` | `substate`: a star focuses on its own position, kept in the sky, while its lines stretch and every other star stays draggable |
| `dag` | `substate`: a node focuses on its position and an arrowhead on one end of one edge, which snaps to nodes that keep the graph acyclic, floats when far and deletes the edge if dropped loose |
| `scheduler` | `substate`: one meeting's lane and time, siblings stay draggable |
| `lists_in_lists` | `substate`: rows nested to any depth, `when_far` snap-or-free, `with_overlay` insertion marker |
| `tessellations` | `substate`: one tile's cell, toolbar and trash bin |
| `gradient_hanoi_3d` | `shapes-3d` |
| `gradient_kanban_2d` | `shapes-2d` |
| `chain_of_cells` | `with_chaining`, overlay underline, drop transition |
| `blend_square` | `between_with` natural neighbor and sharpness |
| `morph_and_presence` | geometry morphing (`Shape::lerp`) + `Presence::Fade`, `Emerge`, and `Pop` with overshoot |
| `operators_advanced` | `along_axis`, `around_axis`, `Snap::step`, `button`, `react_to`, and `.during()` / `.on_drop_with()` |
| `tactile_tessellations` | edge-to-edge snaps with rotation |
| `gizmo_3d` | translate, rotate and scale gizmos in 3D drag spaces |
| `curve_handles_demo` | all five `CurveHandles` tools (`move_point`, `raise_point`, `insert_point`, `width`, `roll`) on a 3D spline ribbon |
| `heightmap_brush` | 3x3-chunk `Heightmap` terrain sculpted with `DragSpace::heightfield`, `ops::paint_stroke`, `raised_segment`, `with_holes_segment` (`HoleEdge::Smooth`), and `DragHistory` |
| `widgets_and_selection` | 2D SDF widgets (`slider`, `range_slider`, `xy_pad`, `pill_button`, curved `wire`), `HudPlugin::with_overlay_camera`, `LabelSpace::HudLayer`, `marquee_select`, `group_translate`, typed `wire_port`, and `DragHistory` |
| `surface_globe` | custom `DragSpace::surface_space` + `SurfaceSpace::normal_at` on a 3D sphere, mid-drag `set_active_space`, and click-lock toggle |
| `hud_and_radial` | minimal standalone `HudPlugin` and `RadialMenuPlugin` controlling a 3D gradmesh sculpture |
| `physics_lab` | 3D physics shapes dragged onto a grid, simulated with avian |
| `graspable_math` | equation manipulation by dragging terms across the equals sign |
| `tactile_tessellations_3d` | 3D polyhedra that snap face-to-face |
| `cozy_castle` | radial menu, stacking rooms speculatively, an arch carved into a swept wall |
| `kart_racer_editor` | a pulled curve, a scaled sweep road, hills and a radial menu |
| `gradmesh_studio` | interactive 3D `bevy_gradmesh` shape and PBR gradient material workbench with radial menu, turntable, light handle and live sliders |
| `instanced_grove` | pass-aware `EvalPass` courtyard with `ViewNode::instanced` scatter, `bevy_gradmesh::MeshData` Draft-to-Final handle swaps, and `ViewNode::mesh_with_material` |
| `memoized_mosaic` | hash-consed `Graph<N>` 12-panel board with `View::push_subtree` memoization, live `last_sync_visited`/`last_sync_skipped` counters, and bounded entity pooling |

`tessellations` snaps tiles to a grid and shows a toolbar and chaining, while `tactile_tessellations` is a port of Dragology's demo of the same name: regular polygons that snap edge to edge with rotation, `closest` with `when_far`, a palette and a trash bin.

## Credits

- **Dragology** and the paper *Declarative Dragging* by Joshua Horowitz, Andrew Blinn and Jeffrey Heer (UIST '26) are the source of the model, the operators and several of the demos. Dragology is open source, and this crate is a port of its published source and paper: nothing here is reverse engineered. See <https://github.com/declarative-dragging/dragology>. Please cite the paper if you build on this.
- **[bevy_gradmesh](https://github.com/xenacool/bevy_gradmesh)** provides the optional gradient shapes. `examples/common/screenshot.rs` is copied from it, from the same maintainer, and keeps its original header.
- **[Bevy](https://bevyengine.org)** is the engine this crate is built on.
