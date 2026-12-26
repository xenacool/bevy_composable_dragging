# Text Labels

Text labels provide a way to add readable names to draggable nodes. The [`LabelPlugin`](https://docs.rs/bevy_composable_dragging/latest/bevy_composable_dragging/label/struct.LabelPlugin.html) keeps `Text2d` entities in sync with `ViewNode` positions, so labels follow their nodes when dragged.

## Setup

Add the plugin after inserting a `LabelsResource` that describes the labels for each state:

```rust
use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};

#[derive(Clone)]
struct Editor {
    nodes: Vec<(u32, String)>,
}

fn labels(state: &Editor, _view: &View<Editor>) -> Vec<Label> {
    state.nodes.iter()
        .map(|(id, name)| Label::new(format!("label-{id}"), name.clone(), format!("node-{id}")))
        .collect()
}

app.insert_resource(LabelsResource::<Editor>::new(labels, 3))
   .add_plugins(LabelPlugin::<Editor>::default());
```

The second argument to `LabelsResource::new` is the render layer for the labels. Choose a layer that no scene camera renders, otherwise the text would be drawn twice at the wrong size.

If your scene camera renders a non-zero layer, tell `LabelsResource` with `.with_scene_layer(layer)`. Spawned `Text2d` entities automatically carry `Pickable::IGNORE` so they never block pointer hits, and `labels_fn` receives `model.preview_drop_state().unwrap_or_else(|| model.state())` so label text stays live during active drags.

## 2D HUD-Layer Labels and Viewport Clamping

Labels can follow 2D HUD nodes (like `HudPlugin` panels or `widgets` controls) without needing a 3D layer-0 scene camera by selecting `LabelSpace::HudLayer(hud_layer)` per label or as the resource default:

```rust
use bevy_composable_dragging::hud::DEFAULT_LAYER as HUD_LAYER;
use bevy_composable_dragging::label::{Label, LabelsResource};

// Mix 3D scene labels and 2D HUD labels in one LabelPlugin:
let hud_label = Label::new("btn", "Save", "save-button").in_hud_layer(HUD_LAYER);

// Or default every label to a 2D HUD layer (works with zero 3D cameras):
let res = LabelsResource::<Editor>::new(labels, 3).with_hud_layer(HUD_LAYER);

// Clamp callout labels to stay at least 24px inside the viewport:
let clamped = Label::new("callout", "Target", "node-0").clamped(Vec2::splat(24.0));
```

When an active camera renders `hud_layer` (like `HudOverlayCamera`), HUD labels project through that camera so they stay aligned across every window resize while still rendering at crisp 1:1 logical pixel font sizes. When no camera renders `hud_layer`, HUD labels position directly from the node's 2D `(x, y)` coordinates.

## Box-Fitted, Auto-Rotated, and Fallback-Tier Typography

Dense 2D layouts, floorplans, and zoomed-out node graphs can fit labels inside a world-space box instead of overflowing small tiles:

```rust
Label::new("room-0", "Conference Room", "tile-0")
    .with_font_size(20.0)
    .with_min_font_size(8.0)
    .with_fit_world_box(Vec2::new(width, height))
    .with_allow_rotate_90(true)
    .with_fallbacks(["Conf Rm", "CR"])
```

`LabelPlugin` projects `fit_world_box` through the active camera at the node's depth and picks the first string in `[text, fallbacks...]` that fits at or above `min_font_size`. When `allow_rotate_90` is enabled and a tall narrow box yields strictly larger text, the label rotates 90 degrees counter-clockwise; if no candidate fits, the label hides cleanly. Labels without `fit_world_box` render horizontally at their fixed `font_size`.

## Pausing and Multi-Plugin Isolation

Each `LabelPlugin<S>` tags its spawned `Text2d` entities and `LabelCamera` with `LabelScope<S>`, so multiple label plugins coexist in one `App` without clobbering each other. Setting `DraggableActive<S>::set_active(false)` hides `S`'s labels and pauses `S`'s `LabelCamera`; re-enabling refreshes them immediately from the latest model state.

## How it works

Whenever the state or the scene camera changes, the plugin projects each label's parent node through the scene camera to a screen pixel and moves the text there. A frame in which neither changed does no work, so a scene can hold tens of thousands of labels. For the same reason the labels function runs only when the state changes, and must depend on its two arguments alone. The label camera uses one world unit per logical pixel with the origin at the center of the window, so text has the exact pixel size requested regardless of window size or camera scaling mode.

This projection works with flat, isometric, and perspective cameras. A label whose node is behind the camera or outside its depth range is automatically hidden.

## Label API

Each `Label` has:

- `key`: a stable identifier so the plugin reuses the same entity across frames.
- `text`: the string to display.
- `parent`: the `ViewNode` id the label follows. When `None`, the label sits at a fixed world position given by `at`.
- `offset`: pixel offset from the projected position, with Y pointing up. The default centers the text on the node.
- `color`: text color, defaulting to white.
- `font_size`: font size in pixels, defaulting to 14.
- `layer`: render layer, defaulting to 0.
- `space`: optional `LabelSpace` override (`SceneProjected` or `HudLayer(usize)`).
- `clamp_margin`: optional viewport edge margin in logical pixels (`.clamped(margin)`).
- `fit_world_box`: optional world-space `(width, height)` box to scale text into (`.with_fit_world_box(size)`).
- `min_font_size`: minimum logical font size before a fitted label hides, defaulting to `8.0` (`.with_min_font_size(px)`).
- `allow_rotate_90`: rotates fitted labels 90 degrees on tall narrow boxes when that improves readability (`.with_allow_rotate_90(true)`).
- `fallbacks`: ordered shorter strings tried after `text` when fitting inside `fit_world_box` (`.with_fallbacks([...])`).

```rust
Label::new("label-1", "Start", "node-1")
    .with_offset(Vec2::new(0.0, 20.0))
    .with_color(Color::WHITE)
    .with_font_size(16.0)
```

### Fixed position labels

Labels without a parent sit at a fixed world position:

```rust
Label::at("fps", "60 FPS", Vec3::new(-200.0, 200.0, 0.0))
```

### Label offsets

The `offset` field moves the text in pixels from the projected node position. Positive Y moves the text up, positive X moves it right. Use this to place labels above, below, or beside nodes:

```rust
// Label above the node
Label::new("label-1", "Node A", "node-1")
    .with_offset(Vec2::new(0.0, 20.0))

// Label below the node
Label::new("label-1", "Node A", "node-1")
    .with_offset(Vec2::new(0.0, -20.0))
```

## Helper: labels_from_view

The `labels_from_view` function builds labels for every node in a view:

```rust
use bevy_composable_dragging::label::labels_from_view;

let labels = labels_from_view(view, &|id| {
    Some(format!("Node {id}"))
});
```

## Example

*A directed acyclic graph with `LabelPlugin` node labels (A-E) that track each node as it is dragged and rewired. Run `cargo run --example dag --features gradmesh`.*
