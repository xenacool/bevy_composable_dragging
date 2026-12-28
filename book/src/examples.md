# Examples Index

Every runnable example registered in `Cargo.toml` is listed below with its required Cargo features. Animated GIFs and still PNGs for the demo set are packaged in `screenshots-v*.zip` on each [GitHub Release](https://github.com/xenacool/bevy_composable_dragging/releases), and interactive builds live in the [WASM demo gallery](https://xenacool.github.io/demos/gallery.html).

## Core Operators (`--features pbr`)

| Example | Focus | Run Command |
| --- | --- | --- |
| `toggle` | `between` binary toggle | `cargo run --example toggle --features pbr` |
| `three_way` | `between` across three target states | `cargo run --example three_way --features pbr` |
| `reorder_list` | `closest` with `with_floating` | `cargo run --example reorder_list --features pbr` |
| `ring_of_beads` | `closest` arranged on a ring | `cargo run --example ring_of_beads --features pbr` |
| `slider` | `vary` with `in_range` constraint | `cargo run --example slider --features pbr` |
| `stickiness` | `closest_states_with_stickiness` branch hysteresis | `cargo run --example stickiness --features pbr` |
| `equal_constraint` | `vary_constrained` with `constraint::equal` | `cargo run --example equal_constraint --features pbr` |
| `clock` | `vary` single angle driving linked hands | `cargo run --example clock --features pbr` |
| `scheduler` | `substate` meeting lane & time grid | `cargo run --example scheduler --features pbr` |
| `lists_in_lists` | Nested recursive rows with `substate`, `when_far`, and `with_overlay` | `cargo run --example lists_in_lists --features pbr` |
| `tessellations` | Grid-snapping tiles, toolbar palette, chaining, and trash bin | `cargo run --example tessellations --features pbr` |
| `chain_of_cells` | `with_chaining`, overlay underline, and drop transitions | `cargo run --example chain_of_cells --features pbr` |
| `blend_square` | `between_with` natural-neighbor weights and sharpness | `cargo run --example blend_square --features pbr` |

## 2D & 3D Gradient Shapes, Graphs, and Widgets

| Example | Features | Focus | Run Command |
| --- | --- | --- | --- |
| `constellation` | `gradmesh` | `substate` star zipper with focus ring overlay | `cargo run --example constellation --features gradmesh` |
| `dag` | `gradmesh` | Acyclic edge retargeting with `substate` and `when_far` | `cargo run --example dag --features gradmesh` |
| `operators_advanced` | `gradmesh` | `along_axis`, `around_axis`, `Snap::step`, `button`, `react_to`, `.during()`, `.on_drop_with()` | `cargo run --example operators_advanced --features gradmesh` |
| `graspable_math` | `gradmesh,shared-graph` | Shared `Graph<N>` equation manipulation and asset deduplication | `cargo run --example graspable_math --features gradmesh,shared-graph` |
| `memoized_mosaic` | `gradmesh,shared-graph` | Hash-consed `Graph<N>` 12-panel board with `View::push_subtree` memoization, live visited/skipped counters, and bounded entity pooling | `cargo run --example memoized_mosaic --features gradmesh,shared-graph` |
| `gradient_kanban_2d` | `shapes-2d` | Flat 2D gradient cards dragged across kanban columns | `cargo run --example gradient_kanban_2d --features shapes-2d` |
| `tactile_tessellations` | `shapes-2d` | Edge-to-edge 2D polygon snapping with rotation and trash bin | `cargo run --example tactile_tessellations --features shapes-2d` |
| `widgets_and_selection` | `shapes-2d` | 2D SDF widgets (`slider`, `range_slider`, `xy_pad`, `pill_button`, `wire`), `HudPlugin::with_overlay_camera`, `LabelSpace::HudLayer`, `marquee_select`, `group_translate`, typed `wire_port`, `DragHistory` | `cargo run --example widgets_and_selection --features shapes-2d` |
| `path_boolean_studio` | `shapes-2d` | Interactive 2D Bezier `boolean_paths` (`Union`, `Intersect`, `Subtract`, `Xor`, `Divide` + explode slider), `FillRule`, and `DragHistory` | `cargo run --example path_boolean_studio --features shapes-2d` |
| `stroke_and_offset_lab` | `shapes-2d` | Interactive Bezier `expand_stroke` (draggable curve/corner handles, width, caps, joins) and `offset_polygons` inflation / pinch-off deflation | `cargo run --example stroke_and_offset_lab --features shapes-2d` |
| `cookie_cutter_3d` | `shapes-3d` | Live 2D `path-ops` booleans and rim offsets extruded into beveled 3D solids (`to_extruded_shape`) with XZ cutter dies and vertical depth handle | `cargo run --example cookie_cutter_3d --features shapes-3d` |
| `instanced_grove` | `shapes-3d` | Pass-aware `EvalPass` courtyard with 256 GPU-instanced crystals (`ViewNode::instanced`), `MeshData` Draft-to-Final handle swaps, and `ViewNode::mesh_with_material` | `cargo run --example instanced_grove --features shapes-3d` |
| `gradient_hanoi_3d` | `shapes-3d` | 3D Tower of Hanoi with procedural gradient rings | `cargo run --example gradient_hanoi_3d --features shapes-3d` |
| `gradmesh_showcase` | `shapes-3d` | Overview of `bevy_gradmesh` styles, blend modes, surface effects, and morphing | `cargo run --example gradmesh_showcase --features shapes-3d` |
| `morph_and_presence` | `shapes-3d` | `Shape::lerp` geometry morphing and `Presence::{Fade, Emerge, Pop}` | `cargo run --example morph_and_presence --features shapes-3d` |
| `gizmo_3d` | `shapes-3d` | Translate, rotate, and scale 3D transform gizmos | `cargo run --example gizmo_3d --features shapes-3d` |
| `curve_handles_demo` | `shapes-3d` | All five `CurveHandles` tools (`move_point`, `raise_point`, `insert_point`, `width`, `roll`) | `cargo run --example curve_handles_demo --features shapes-3d` |
| `tactile_tessellations_3d` | `shapes-3d` | 3D convex `Polyhedron` face-to-face snapping with SAT overlap filtering | `cargo run --example tactile_tessellations_3d --features shapes-3d` |
| `surface_globe` | `shapes-3d` | Custom `DragSpace::surface_space` + `SurfaceSpace::normal_at` on a 3D sphere, mid-drag `set_active_space`, and click-lock toggle | `cargo run --example surface_globe --features shapes-3d` |
| `hud_and_radial` | `shapes-3d` | Standalone `HudPlugin` + `RadialMenuPlugin` blooming rings over a 3D sculpture | `cargo run --example hud_and_radial --features shapes-3d` |
| `orbiting_planet` | `shapes-3d` | `closest` + `vary` orbital transfers with gradient style blending | `cargo run --example orbiting_planet --features shapes-3d` |
| `gears` | `shapes-3d` | Interlocking 3D gears coupled through `vary` rotation ratios | `cargo run --example gears --features shapes-3d` |
| `carousel` | `shapes-3d` | 3D coverflow card carousel with depth-blended styles | `cargo run --example carousel --features shapes-3d` |
| `scene_3d` | `shapes-3d` | Native 3D perspective boxes constrained on a ground grid | `cargo run --example scene_3d --features shapes-3d` |

## Full Applications & Terrain

| Example | Features | Focus | Run Command |
| --- | --- | --- | --- |
| `heightmap_brush` | `shapes-3d,basic-terrain` | 3×3-chunk `Heightmap` sculpted with `DragSpace::heightfield`, `ops::paint_stroke`, `raised_segment`, `with_holes_segment`, and `DragHistory` | `cargo run --example heightmap_brush --features shapes-3d,basic-terrain` |
| `cozy_castle_3d` | `shapes-3d` | Castle builder with radial menu, speculative floor stacking, carved arches, and scale gizmos | `cargo run --example cozy_castle_3d --features shapes-3d` |
| `kart_racer_editor` | `shapes-3d,basic-terrain` | Track editor with `CurveHandles`, swept roads, heightfield terrain, and radial menus | `cargo run --example kart_racer_editor --features shapes-3d,basic-terrain` |
| `physics_lab` | `shapes-3d` | Avian3D rigid-body sandbox driven by declarative drag operators | `cargo run --example physics_lab --features shapes-3d` |
| `gradmesh_studio` | `shapes-3d` | Interactive 3D shape & PBR gradient material workbench with radial menu, turntable, and live sliders | `cargo run --example gradmesh_studio --features shapes-3d` |
