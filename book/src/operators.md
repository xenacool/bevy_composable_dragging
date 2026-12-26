# Operators

Operators build `DragSpec`s declaratively. They follow Figure 4 of the Dragology paper and compose freely, since specs are plain data that compile into per-frame behavior.

## `state`: Switch to a Fixed State

The simplest operator: dragging switches to the given state.

```rust
use bevy_composable_dragging::ops::state;

ViewNode::circle("button", 0.3)
    .draggable(|| state(true))
```

## `between`: Toggle Between States

Drag between a list of discrete states. The preview interpolates between them, and the nearest state wins on release.

```rust
use bevy_composable_dragging::ops::between;

ViewNode::circle("knob", 0.5)
    .draggable(|| between([false, true]))
```

*Three color states along a rail using `between`. Run `cargo run --example three_way --features pbr`.*

With custom interpolation and drop rules:

```rust
use bevy_composable_dragging::ops::{between_with, BetweenOptions, Interpolation, DropRule};

between_with([a, b, c, d], BetweenOptions::new()
    .with_interpolation(Interpolation::NaturalNeighbor)
    .with_drop_rule(DropRule::NearestTarget)
    .with_sharpness(2.0)
)
```

*Four states arranged in a square blended with `between_with`, `Interpolation::NaturalNeighbor`, and adjustable sharpness. Run `cargo run --example blend_square --features pbr`.*

### Interpolation Modes

`Interpolation` controls how weight is spread over the targets:

| Mode | Behavior |
|------|----------|
| `Hull` | Barycentric weights in the smallest triangle containing the pointer (default) |
| `Delaunay` | Barycentric weights in the Delaunay triangulation triangle |
| `NaturalNeighbor` | Sibson weights: smoother, every neighboring target shares the weight |

### Drop Rules

`DropRule` controls which target a drop commits to:

| Rule | Behavior |
|------|----------|
| `LargestWeight` | The target with the largest blend weight (default) |
| `NearestTarget` | The target nearest the pointer (Dragology's behavior) |

### Sharpness

`sharpness` raises every weight to a power before normalizing. A value of `1.0` changes nothing. Higher values make the dragged node pull toward the nearest target, approaching `closest` behavior at extreme values.

```rust
BetweenOptions::new().with_sharpness(4.0)  // strong pull to nearest
```

## `closest`: Pick the Nearest State

Evaluate many drag specs and pick the one whose dragged node is closest to the pointer.

```rust
use bevy_composable_dragging::ops::closest_states;

ViewNode::circle("item", 0.3)
    .draggable(|| closest_states((0..10).map(|i| {
        let mut s = state.clone();
        s.positions[i] = i as f32;
        s
    })))
```

*Drag items to reorder a list. Run `cargo run --example reorder_list --features pbr`.*

To resist flicker at the boundary between two branches, add stickiness:

```rust
use bevy_composable_dragging::ops::closest_states_with_stickiness;

closest_states_with_stickiness(
    [State { pos: 0 }, State { pos: 1 }, State { pos: 2 }],
    1.0,  // world units of bias toward the current branch
)
```

The current branch is kept until another branch is nearer to the pointer by more than the
stickiness value. A value of zero behaves like plain `closest_states`.

*Three slots with a sticky dot. Run `cargo run --example stickiness --features pbr`.*

## `vary`: Continuously Change a Value

Continuously change a numeric parameter of your state as you drag.

```rust
use bevy_composable_dragging::ops::vary;
use bevy_composable_dragging::param;

ViewNode::circle("handle", 0.3)
    .draggable(|| vary(state.clone(), [param!(Slider, value)]))
```

With range constraints, use `vary_constrained`:

```rust
use bevy_composable_dragging::ops::vary_constrained;
use bevy_composable_dragging::{param, constraint};

vary_constrained(
    state.clone(),
    [param!(Slider, value)],
    constraint::in_range(param!(Slider, value), 0.0, 10.0),
)
```

*A continuous slider. Run `cargo run --example slider --features pbr`.*

When the state depends on numbers that are not direct fields, use `vary_func` to vary raw
numbers and build the state from them. For example, a point constrained to a line `y = 2x` needs
only one solver variable:

```rust
use bevy_composable_dragging::ops::{VaryOptions, vary_func};

vary_func(
    [0.0],
    |v| Point { x: v[0], y: v[0] * 2.0 },
    VaryOptions::new().with_scale(10.0),
)
```

The `build` closure receives the current solver values and returns the complete state. The `scale`
option sizes the solver's first steps to match the typical magnitude of those values. `vary_func`
also accepts constraints and pins via [`VaryOptions`](#varyoptions).

## Constraints

The `constraint` module provides helpers that restrict how `vary` changes parameters. Each constraint reports a violation score: zero when satisfied, positive when violated. The solver minimizes both the pointer distance and the total violation.

| Constraint | Meaning |
|------------|---------|
| `constraint::less_than(a, b)` | `a <= b` |
| `constraint::more_than(a, b)` | `a >= b` |
| `constraint::equal(a, b)` | `a == b` |
| `constraint::in_order([a, b, c])` | `a <= b <= c` |
| `constraint::at_least(a, min)` | `a >= min` |
| `constraint::at_most(a, max)` | `a <= max` |
| `constraint::in_range(a, min, max)` | `min <= a <= max` |
| `constraint::and([c1, c2])` | All constraints at once |

For example, `equal` locks two parameters together so dragging one forces the other to match:

```rust
use bevy_composable_dragging::constraint::equal;
use bevy_composable_dragging::ops::vary_constrained;

vary_constrained(
    state.clone(),
    [param!(State, a), param!(State, b)],
    equal(param!(State, a), param!(State, b)),
)
```

*Two knobs locked together. Run `cargo run --example equal_constraint --features pbr`.*

## `substate`: Isolate One Item with a Lens (the Zipper Pattern)

`substate` is the most important operator for collections. When you drag one item in a list, grid, or graph, `substate` isolates that item's state so the inner drag spec operates on a small value instead of the entire collection. This is called the **zipper pattern**: you zoom into one element, manipulate it, and zip back out.

### Why Use Substate

**1. Sibling drag factories are preserved.** This is the primary benefit. Without `substate`, the preview frame strips drag factories from every node except the one being dragged. With `substate`, the library renders the full view (all nodes with their drag factories intact) and only merges the dragged node's transform from the inner spec. The result: while dragging one item, every sibling remains fully interactive and draggable.

**2. Smaller state means less cloning.** Each snap branch or `vary_constrained` baseline clones the state. With `substate`, each branch clones a small struct (e.g., a `Vec2` position or a `Pose { pos, rot }`) instead of the entire collection. For a board with 20 tiles and 15 snap positions, this reduces cloning from 15 full boards to 15 small structs.

**3. Scoped constraints.** Constraints operate on the isolated state, not the full collection. A `no_overlap` constraint sees only the dragged tile's pose, not the entire board. It cannot accidentally read or write another item's state.

### How It Works

A `Lens` defines how to extract and inject the isolated state:

```rust
use bevy_composable_dragging::ops::{substate, closest, state, Lens};

// Extract one tile's position from the full board.
let tile = Lens::new(
    |board: &Board| board.tiles[dragged_id].pos,
    |board: &Board, pos| {
        let mut b = board.clone();
        b.tiles[dragged_id].pos = pos;
        b
    },
);

// The inner spec operates on Vec2, not Board.
substate(tile, closest(branches))
```

The `substate` operator's `lift` function (the zipper) works like this:

1. Render the full view via the view function, preserving drag factories on every node.
2. Run the inner spec to get the dragged node's new transform.
3. Merge only that transform into the full view, leaving every other node untouched.

### Nested Substate

For operations like `when_far` inside `closest`, nest `substate` calls:

```rust
use bevy_composable_dragging::ops::{substate, closest, state, vary_constrained, Lens};

// Outer lens: Board -> Option<TilePose> (None if dropped on trash)
let tile = Lens::new(
    |board: &Board| board.tile_pose(id),
    |board: &Board, pose| board.with_tile(id, pose),
);

// Inner lens: Option<TilePose> -> TilePose (unwrap or use default)
let pose = Lens::new(
    |opt: &Option<TilePose>| opt.unwrap_or(default),
    |_, pose| Some(pose),
);

substate(
    tile,
    closest(branches)
        .when_far(substate(pose, free_drag), GAP),
)
```

The outer `substate` isolates the tile from the board. The inner `substate` unwraps the `Option` so `vary_constrained` operates on a concrete `TilePose`.

### Real Examples

- **`constellation`**: each star's position is isolated via `substate`. While dragging one star, the others stay draggable and their connecting lines stretch naturally.
- **`tactile_tessellations`**: one tile's pose (position + rotation) is isolated. Snap branches are `Some(TilePose)` instead of full board clones. The `no_overlap` constraint scores only the dragged tile's pose.
- **`tactile_tessellations_3d`**: same pattern in 3D, where one tile's `Pose` isolates position and rotation on a face grid.
- **`dag`**: an arrowhead's target is isolated via `substate`, snapping to nodes that keep the graph acyclic.
- **`scheduler`**: one meeting's `(lane, start, end)` is isolated from the full schedule. While dragging one meeting, others remain interactive.

*A starfield using `substate`: each star isolates its own position while connecting lines stretch and sibling stars stay draggable. Run `cargo run --example constellation --features gradmesh`.*

### When Not to Use It

If your state IS the value you're dragging (a single scalar, a toggle, a slider), `substate` adds unnecessary indirection. Use it when your state is a collection and you're dragging one element.

## `drop_target`: Define a Drop Zone

Mark a node as a drop target that accepts drops from other nodes.

```rust
use bevy_composable_dragging::ops::drop_target;

ViewNode::rectangle("zone", Vec2::splat(2.0))
    .draggable(|| drop_target("dropper", dropped_state))
```

## `react_to`: React to External Values

Rebuild the drag spec when an external input changes, like a modifier key:

```rust
use bevy_composable_dragging::ops::react_to;

ViewNode::circle("reactor", 0.3)
    .draggable(|| react_to(
        || shift_held.load(std::sync::atomic::Ordering::Relaxed),
        |shift| if *shift { /* spec with shift */ } else { /* normal spec */ },
    ))
```

## `button`: Click Without Dragging

A node that activates on press-and-release without moving:

```rust
use bevy_composable_dragging::ops::button;

ViewNode::circle("btn", 0.3)
    .draggable(|| button(clicked_state, 0.1))
```

## `custom`: Full Control

Provide a custom compile function for complete control over drag behavior.

```rust
use bevy_composable_dragging::ops::custom;

ViewNode::circle("custom", 0.3)
    .draggable(|| custom(|context| {
        // Build a DragBehavior from scratch
        // ...
    }))
```

## `during`: Transform the Preview State

`.during()` transforms the drop state on every frame and shows the transformed state as the preview. It is like `.on_drop_with()` but also changes what the user sees during the drag. The gap is measured from the dragged node of the transformed preview.

```rust
use bevy_composable_dragging::ops::closest_states;

// Show a magnified version while dragging, but drop the normal state
closest_states(states)
    .during(|state| {
        let mut s = state.clone();
        s.scale *= 1.5;
        s
    })
```

## `switch_to_state_and_follow`: Create and Follow a New Node

Switch to a new state and immediately start dragging a different node in that state. Used for chaining where the dragged node changes identity.

```rust
use bevy_composable_dragging::ops::{switch_to_state_and_follow, closest_states};

// Dragging a tool creates a tile that follows the pointer
switch_to_state_and_follow(
    new_state_with_tile,
    "tile",
    || closest_states(tile_positions),
)
```

*Tile grid with `drop_target` trash bin and toolbar items that spawn and follow a new tile via `switch_to_state_and_follow`. Run `cargo run --example tessellations --features pbr`.*

## `follow`: Make a Node Follow the Pointer

A simple operator that makes the dragged node follow the pointer position directly, with no snapping or targets.

```rust
use bevy_composable_dragging::ops::follow;

ViewNode::sphere("free", 0.5)
    .draggable(|| follow())
```

## Value Operators

Three operators for direct value editing along axes and planes. Unlike `vary`, which uses a solver to find parameters, these measure the pointer directly: distance along an axis, angle around an axis, or offset across a plane. They are exact and need no solver.

### `along_axis`

Change a value by dragging along a line:

```rust
use bevy_composable_dragging::ops::along_axis;

along_axis(|state, distance| {
    let mut s = state.clone();
    s.position.x += distance;
    s
})
```

### `around_axis`

Change a value by dragging around a ring (rotation):

```rust
use bevy_composable_dragging::ops::around_axis;

around_axis(|state, angle| {
    let mut s = state.clone();
    s.rotation += angle;
    s
})
```

### `across_plane`

Change a value by dragging across a plane:

```rust
use bevy_composable_dragging::ops::across_plane;

across_plane(|state, offset| {
    let mut s = state.clone();
    s.position.x += offset.x;
    s.position.z += offset.y;
    s
})
```

### `Snap`: Step Snapping for Value Operators

A `Snap` pulls the preview onto discrete steps. The preview is pulled toward the nearest step once the value is within the snap radius, and a drop commits the exact step.

```rust
use bevy_composable_dragging::ops::Snap;

// No snapping -- continuous values
Snap::NONE

// Snap to multiples of 0.1
Snap::step(0.1)

// Snap with a custom pull radius
Snap::step(0.5).within(0.3)
```

### `Tracked`: Deferred Snapping, Clamping, and Fallible Value Drags

Value operators return a `Tracked<S>` that converts to a `DragSpec` via `into()`, or accepts further configuration first:

- `.snap(Snap::step(0.5))`: pulls previews toward discrete steps; pair with `.snap_origin(origin)` / `.snap_origin_2d(origin)` (or `Snap::apply_from`) to snap onto a fixed world grid instead of relative drag deltas.
- `.clamp(min, max)`: clamps 1D axis/angle drag deltas and reports overshoot beyond `[min, max]` as `frame.gap`, letting bounded sliders and handles compose with `closest` and `.when_far(...)`.
- `.with_measured_gap()`: measures `frame.gap` from the actual rendered node position to the pointer (useful when `apply` enforces custom domain bounds).
- `try_along_axis`, `try_around_axis`, `try_across_plane`: fallible variants accepting `Fn(&S, V) -> Option<S>` that retain the last valid state when `None` is returned and report the pointer distance as `gap`.

```rust
use bevy_composable_dragging::ops::{along_axis, Snap};

let spec = along_axis(|state: &MyState, distance| {
    let mut s = state.clone();
    s.position.x += distance;
    s
})
.snap(Snap::step(0.5))
.snap_origin(state.position.x)
.clamp(-2.0, 2.0)
.into();
```

Value operators are used by gizmos, curve handles, and 2D widgets for precise editing with snapping.

*Value operators (`along_axis`, `around_axis`, `Snap::step`), click `button` chips, live Shift/toggle `react_to`, and a `.during()` / `.on_drop_with()` drag aura. Run `cargo run --example operators_advanced --features gradmesh`.*

## `paint_stroke` & `paint_polyline`: Continuous Brush Strokes

Accumulate world-space pointer samples from drag start to release as a single atomic transaction:

```rust
use bevy_composable_dragging::ops::{paint_stroke, paint_stroke_with, StrokeOptions};

// Fold consecutive `(from, to)` segments onto the running stroke state:
let spec = paint_stroke(|state: &Canvas, from, to| state.apply_segment(from, to));

// Subdivide fast pointer jumps into steps <= 0.25 world units:
let smooth = paint_stroke_with(
    StrokeOptions::new().with_max_step(0.25),
    |state: &Canvas, from, to| state.stamp(from, to),
);
```

Speculative preview frames show the full accumulated stroke while leaving `DragModel::state()` untouched until release; dropping commits once (recording one entry in `DragHistory`), and pressing `Escape` rolls back the entire stroke cleanly. Use `paint_polyline` when your stroke function computes globally from `(&start_state, &[Vec3])`.

## `draw_rect` & `draw_segment`: Canvas Rubber-Band Creation

Attach `draw_rect` or `draw_segment` to a background canvas node to drag out new rectangles (crop boxes, region annotations, obstacles) or oriented line segments with a minimum drag threshold, live rubber-band preview geometry, atomic drop commit, and clean `Escape` cancellation:

```rust
use bevy_composable_dragging::ops::{
    DrawRectOptions, DrawSegmentOptions, draw_rect_with, draw_segment_with,
};

let rect_spec = draw_rect_with(
    DrawRectOptions::new().with_min_drag(0.25),
    |state: &Canvas, drawn| state.with_obstacle(drawn.rect()),
)
.into();

let seg_spec = draw_segment_with(
    DrawSegmentOptions::new().with_min_drag(0.25).with_thickness(0.1),
    |state: &Canvas, seg| state.with_wall(seg.start, seg.end),
)
.into();
```

By default, both operators draw a live rubber-band overlay on top of the drag-start view while exposing the candidate drop state via `model.preview_drop_state()`. Call `.with_live_state_preview(true)` to render `view_fn(&next_state)` live during drag, or `.with_overlay(...)` to attach custom preview nodes. Drags shorter than `min_drag` are rejected without calling `apply`.

## `wire_port` & `would_create_cycle`: Typed-Port DAG Wiring

Build node-graph port wiring with type filtering, acyclicity checks, magnetic snapping, live valid-target overlays, and click-lock tap-to-wire:

```rust
use bevy_composable_dragging::ops::{WireTarget, wire_port, would_create_cycle};

let spec = wire_port(
    source_id,
    source_kind,
    targets, // Vec<WireTarget<PortId, PortKind>>
    |state, &from, &to| state.with_edge(from, to),
)
.with_snap_radius(32.0)
.with_compatible(|src, dst| src == dst)
.reject_if(move |&from, &to| {
    would_create_cycle(from, to, |&n| outgoing_edges(n))
})
.with_overlay(|preview| render_rubber_band_and_valid_halos(preview))
.into();
```

When the `shared-graph` feature is enabled, `Graph::can_reach` and `Graph::would_create_cycle` provide the same check directly on hash-consed `Graph<N>` documents.

## Multi-Selection & Group Transforms

Manage multi-selection sets declaratively with `Selection<Id>`, box-select with `marquee_select`, toggle items with Shift-click via `toggle_or_drag`, and transform selected groups together around a shared `centroid`:

```rust
use bevy_composable_dragging::ops::{
    Selection, centroid, group_rotate, group_scale, group_translate, marquee_select,
    toggle_or_drag,
};

// On the background canvas: corner-order invariant marquee box + translucent overlay
let marquee = marquee_select(|state: &Board, hits| state.with_selected_ids(hits))
    .with_filter(|id| id.starts_with("node-"))
    .into();

// On each selectable node: Shift-click toggles selection, normal drag translates the group
let active_ids = state.selected.ensure_selected(idx).to_vec();
let drag = group_translate(
    active_ids,
    |b: &Board, &i| b.nodes.get(i).map(|n| n.pos),
    |b: &mut Board, &i, pos| b.nodes[i].pos = pos,
);
let node_spec = toggle_or_drag(
    state.shift_held,
    move |b: &Board| b.with_toggled(idx),
    drag.into(),
);
```

`group_translate`, `group_translate_axis`, `group_rotate`, and `group_scale` all return `Tracked<S>`, so `.snap(...)`, `.clamp(...)`, and `.with_measured_gap()` compose on top of group drags. Run `cargo run --example widgets_and_selection --features shapes-2d` to see marquee selection, group translation, typed port wiring, and 2D SDF widgets together.

## Spec Modifiers

Every `DragSpec` supports modifier methods:

| Modifier | Purpose |
|----------|---------|
| `.with_floating()` | Lift the node along the space normal while dragging |
| `.when_far(background, gap)` | Switch to background spec when pointer is far |
| `.with_snap_radius(radius)` | Snap to the target within this radius |
| `.on_drop(state)` | Override the drop state |
| `.with_chaining()` | Continue dragging in the new state |
| `.with_overlay(fn)` | Show an overlay node during the drag |
| `.during(fn)` | Transform the state only during the drag |
| `.with_init_context(fn)` | Modify the drag context at start |

## Chaining

`.with_chaining()` lets a drag continue directly after switching states:

```rust
use bevy_composable_dragging::ops::closest_states;

ViewNode::circle("item", 0.3)
    .draggable(|| closest_states(states).with_chaining())
```

*Dragging across a chain of cells with `.with_chaining()`, an overlay underline, and drop transitions. Run `cargo run --example chain_of_cells --features pbr`.*

## Next Steps

- Control where drags happen with [Drag Spaces](./spaces.md)
- Smooth transitions with [Blending](./blending.md)
