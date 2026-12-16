# 2D Control Widgets

The `widgets` module (behind the `gradmesh` feature) provides ready-to-use 2D SDF control widgets built purely on `View`, `Lens`, `SdfShape`, and `SdfMaterial2d`. Every widget returns plain `ViewNode<S>` values (or pushes them into a `View<S>` via `.push_into(...)`), so controls participate automatically in speculative previews, `DragHistory` undo/redo, `LabelSpace::HudLayer` labels, and weak-`AssetId` material pooling.

## Shared Styling (`WidgetStyle`)

Configure track, accent, thumb, border, layer, depth, and overshoot once, or derive a palette from `hud::Theme`:

```rust
use bevy::prelude::*;
use bevy_composable_dragging::hud::{DEFAULT_LAYER, Theme};
use bevy_composable_dragging::widgets::WidgetStyle;

let style = WidgetStyle::from_theme(&Theme::default(), Color::srgb(0.24, 0.62, 0.96))
    .on_layer(DEFAULT_LAYER);
```

## Available Controls

| Widget | Value Type | Interaction |
|--------|------------|-------------|
| `slider` | `f32` via `Lens<S, f32>` | Horizontal or vertical bounded track, active fill, and draggable thumb (optional `.with_step(step)`) |
| `range_slider` | `(f32, f32)` via `Lens<S, (f32, f32)>` | Two non-crossing thumbs (`min <= lo <= hi <= max`, optional `.with_min_gap`) plus width-conserving draggable active span |
| `pill_button` | `S` (target state) | Clickable rounded SDF pill with active/inactive styling and cancel radius |
| `xy_pad` | `Vec2` via `Lens<S, Vec2>` | 2D bounded pad with live crosshairs and draggable puck (optional `.with_step(Vec2)`) |
| `wire` | `(Vec2, Vec2)` | Anti-aliased SDF capsule segment or quadratic Bézier curve (`.curved` / `.bowed`) with optional directional SDF arrowhead (`.with_arrow`) |

## Example

```rust
use bevy::prelude::*;
use bevy_composable_dragging::ops::Lens;
use bevy_composable_dragging::widgets::{
    WidgetStyle, pill_button, range_slider, slider, wire, xy_pad,
};
use bevy_composable_dragging::View;

fn inspector_view(state: &Inspector) -> View<Inspector> {
    let mut view = View::new();
    let style = WidgetStyle::default();

    slider(
        "gain",
        Vec2::new(0.0, 140.0),
        220.0,
        (0.0, 1.0),
        Lens::new(|s: &Inspector| s.gain, |s, v| Inspector { gain: v, ..*s }),
    )
    .with_style(style)
    .push_into(state, &mut view);

    range_slider(
        "trim",
        Vec2::new(0.0, 70.0),
        220.0,
        (0.0, 10.0),
        Lens::new(|s: &Inspector| s.trim, |s, v| Inspector { trim: v, ..*s }),
    )
    .with_min_gap(0.5)
    .with_style(style)
    .push_into(state, &mut view);

    xy_pad(
        "tint",
        Vec2::new(0.0, -50.0),
        Vec2::new(180.0, 140.0),
        (-1.0, 1.0),
        (-1.0, 1.0),
        Lens::new(|s: &Inspector| s.tint, |s, v| Inspector { tint: v, ..*s }),
    )
    .with_style(style)
    .push_into(state, &mut view);

    pill_button(
        "snap",
        Vec2::new(0.0, -165.0),
        Vec2::new(120.0, 34.0),
        state.snap,
        Inspector { snap: !state.snap, ..*state },
    )
    .with_style(style)
    .push_into(&mut view);

    wire("edge-0", Vec2::new(-80.0, -220.0), Vec2::new(80.0, -200.0))
        .bowed(24.0)
        .with_arrow(7.5)
        .push_into(&mut view);

    view
}
```

Pair widgets with `HudPlugin::with_overlay_camera` and `Label::new(...).in_hud_layer(HUD_LAYER)` for crisp, zero-boilerplate 2D inspector panels. Run `cargo run --example widgets_and_selection --features shapes-2d` for a complete interactive studio combining all five widgets with marquee multi-selection, group translation, typed port wiring, and `DragHistory` undo/redo.
