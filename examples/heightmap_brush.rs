//! Interactive 3D heightmap terrain sculpting with `Heightmap::raised_segment`,
//! `Heightmap::with_holes_segment`, `DragSpace::heightfield`, `ops::paint_stroke`, and
//! `DragHistoryPlugin`.
//!
//! Click the mode chips along the top to switch tools, then drag smoothly across the terrain:
//! - **Raise**: sweeps gap-free hills (`Heightmap::raised_segment`).
//! - **Lower**: carves continuous valleys (`Heightmap::raised_segment` with negative amount).
//! - **Cut Hole**: cuts gap-free smooth hole trenches (`Heightmap::with_holes_segment` +
//!   `HoleEdge::Smooth`).
//! - **Fill Hole**: restores cut cells, preserving the heights underneath.
//! - **Escape** mid-stroke reverts the entire stroke atomically; **Z** / **Y** undo and redo whole
//!   strokes through `DragHistory`.
//!
//! Run with `cargo run --example heightmap_brush --features shapes-3d,basic-terrain`.

use bevy::prelude::*;
use bevy_composable_dragging::heightmap::{Brush, Grid, Heightmap};
use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};
use bevy_composable_dragging::ops::{button, paint_stroke};
use bevy_composable_dragging::{
    DragHistory, DragHistoryPlugin, DragModel, DragSpace, DraggablePlugin, View, ViewNode,
};
use bevy_gradmesh::{HeightfieldOptions, HoleEdge, Shape, Style};

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Tour, TourPlugin, through_camera};

const CHUNKS: u32 = 3;
const SIDE: usize = 10;
const HALF_EXTENT: f32 = 4.2;
const BRUSH_RADIUS: f32 = 1.2;
const LABEL_LAYER: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Raise,
    Lower,
    CutHole,
    FillHole,
}

impl Mode {
    const ALL: [Self; 4] = [Self::Raise, Self::Lower, Self::CutHole, Self::FillHole];

    fn id(self) -> &'static str {
        match self {
            Self::Raise => "raise",
            Self::Lower => "lower",
            Self::CutHole => "cut",
            Self::FillHole => "fill",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Raise => "Raise",
            Self::Lower => "Lower",
            Self::CutHole => "Cut Hole",
            Self::FillHole => "Fill Hole",
        }
    }

    fn color(self) -> Color {
        match self {
            Self::Raise => Color::srgb(0.28, 0.72, 0.42),
            Self::Lower => Color::srgb(0.76, 0.48, 0.24),
            Self::CutHole => Color::srgb(0.84, 0.3, 0.34),
            Self::FillHole => Color::srgb(0.3, 0.56, 0.88),
        }
    }
}

#[derive(Clone, PartialEq)]
struct TerrainDemo {
    map: Heightmap,
    mode: Mode,
    cursor: Option<Vec2>,
}

impl TerrainDemo {
    fn initial() -> Self {
        let total_verts = (CHUNKS as usize * SIDE - 1) as f32;
        let pitch = (HALF_EXTENT * 2.0) / total_verts;
        let grid = Grid::new(UVec2::splat(CHUNKS), SIDE, Vec2::splat(-HALF_EXTENT), pitch);
        let map = Heightmap::new(grid, 0.0, -1.6, 2.6)
            .raised(&Brush {
                center: Vec2::new(-1.4, -0.6),
                radius: 2.2,
                amount: 1.45,
                falloff: 1.0,
            })
            .raised(&Brush {
                center: Vec2::new(1.6, 0.8),
                radius: 1.8,
                amount: 0.95,
                falloff: 1.0,
            })
            .with_holes(Vec2::new(0.2, 1.5), 0.75, true);
        Self {
            map,
            mode: Mode::Raise,
            cursor: None,
        }
    }

    fn apply_segment(&self, from: Vec2, to: Vec2) -> Self {
        let clamp = |p: Vec2| p.clamp(Vec2::splat(-HALF_EXTENT), Vec2::splat(HALF_EXTENT));
        let (a, b) = (clamp(from), clamp(to));
        let map = match self.mode {
            Mode::Raise => self.map.raised_segment(
                a,
                b,
                &Brush {
                    center: b,
                    radius: BRUSH_RADIUS,
                    amount: 0.32,
                    falloff: 0.92,
                },
            ),
            Mode::Lower => self.map.raised_segment(
                a,
                b,
                &Brush {
                    center: b,
                    radius: BRUSH_RADIUS,
                    amount: -0.32,
                    falloff: 0.92,
                },
            ),
            Mode::CutHole => self
                .map
                .with_holes_segment(a, b, BRUSH_RADIUS * 0.55, true),
            Mode::FillHole => self
                .map
                .with_holes_segment(a, b, BRUSH_RADIUS * 0.65, false),
        };
        Self {
            map,
            cursor: Some(b),
            ..self.clone()
        }
    }
}

fn terrain_style(map: &Heightmap) -> Style {
    Style::opaque(Color::srgb(0.32, 0.56, 0.3)).with_height_bands(&[
        (map.lowest(), Color::srgb(0.32, 0.24, 0.18)),
        (-0.25, Color::srgb(0.34, 0.54, 0.28)),
        (0.85, Color::srgb(0.52, 0.48, 0.44)),
        (1.85, Color::srgb(0.92, 0.94, 0.97)),
    ])
}

fn view(demo: &TerrainDemo) -> View<TerrainDemo> {
    let mut view = View::new();
    let style = terrain_style(&demo.map);
    let chunk_size = UVec2::splat(u32::try_from(SIDE + 1).unwrap_or(u32::MAX));
    let extent = demo.map.chunk_extent();

    // Parent group carrying the heightfield `DragSpace` + continuous `paint_stroke` operator.
    // Every chunk mesh and the hole-catching base plane inherit this drag behavior.
    let space = DragSpace::heightfield(demo.map.clone());
    view.push(
        ViewNode::group("terrain-root").draggable_in(space, || {
            paint_stroke(|state: &TerrainDemo, from, to| {
                state.apply_segment(Vec2::new(from.x, from.z), Vec2::new(to.x, to.z))
            })
        }),
    );

    // Render every chunk of the Heightmap with smooth hole edges.
    for chunk in 0..demo.map.chunk_count() {
        let heights = demo.map.chunk_heights(chunk);
        let holes = demo.map.chunk_holes(chunk);
        let shape = Shape::heightfield_with_options(
            heights.as_slice().into(),
            chunk_size,
            extent,
            HeightfieldOptions::default()
                .with_holes(holes)
                .with_hole_edge(HoleEdge::Smooth),
        );
        view.push(
            ViewNode::grad(format!("chunk-{chunk}"), shape)
                .with_parent("terrain-root")
                .at(demo.map.chunk_center(chunk))
                .with_style(style.clone()),
        );
    }

    // Invisible base plane under holes so Fill Hole can still pick over cut-out cells.
    view.push(
        ViewNode::cuboid(
            "hole-catcher",
            Vec3::new(HALF_EXTENT * 2.0, 0.1, HALF_EXTENT * 2.0),
            0.0,
        )
        .with_parent("terrain-root")
        .at(Vec3::new(0.0, -0.08, 0.0))
        .with_opacity(0.0)
        .casts_shadow(false),
    );

    // Brush indicator ring floating at the sculpted point.
    if let Some(xz) = demo.cursor {
        let y = demo.map.surface(xz) + 0.12;
        view.push(
            ViewNode::torus("brush-ring", BRUSH_RADIUS * 0.72, 0.06)
                .at(Vec3::new(xz.x, y, xz.y))
                .with_style(Style::shaded(demo.mode.color(), 0.7))
                .pickable(false)
                .casts_shadow(false),
        );
    }

    // Mode chips along the top edge (rendered in world space facing the camera).
    for (i, mode) in Mode::ALL.iter().enumerate() {
        let x = (i as f32 - 1.5) * 2.1;
        let selected = demo.mode == *mode;
        let next = TerrainDemo {
            mode: *mode,
            ..demo.clone()
        };
        view.push(
            ViewNode::cuboid(
                format!("mode-{}", mode.id()),
                Vec3::new(1.8, 0.14, 0.65),
                0.25,
            )
            .at(Vec3::new(x, 0.4, -HALF_EXTENT - 0.9))
            .with_style(Style::shaded(
                if selected {
                    mode.color()
                } else {
                    Color::srgb(0.24, 0.27, 0.34)
                },
                0.65,
            ))
            .with_overshoot(0.15)
            .draggable(move || button(next.clone(), 0.9)),
        );
    }

    view
}

fn labels(_demo: &TerrainDemo, _view: &View<TerrainDemo>) -> Vec<Label> {
    Mode::ALL
        .iter()
        .map(|mode| {
            Label::new(
                format!("lbl-{}", mode.id()),
                mode.label(),
                format!("mode-{}", mode.id()),
            )
            .with_offset(Vec2::new(0.0, 0.45))
            .with_font_size(13.0)
        })
        .collect()
}

fn handle_undo_redo(
    keys: Res<ButtonInput<KeyCode>>,
    mut model: ResMut<DragModel<TerrainDemo>>,
    mut history: ResMut<DragHistory<TerrainDemo>>,
) {
    if keys.just_pressed(KeyCode::KeyZ) {
        let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        if shift {
            history.redo(&mut model);
        } else {
            history.undo(&mut model);
        }
    } else if keys.just_pressed(KeyCode::KeyY) {
        history.redo(&mut model);
    }
}

fn terrain_point(xz: Vec2) -> common::tour::Point {
    through_camera::<SceneCamera>(move |world| {
        let y = world
            .resource::<DragModel<TerrainDemo>>()
            .state()
            .map
            .surface(xz);
        Some(Vec3::new(xz.x, y, xz.y))
    })
}

fn scripted_tour() -> Tour {
    Tour::new()
        .wait(0.25)
        // Continuous raised ridge stroke across the center of the heightfield.
        .drag(
            terrain_point(Vec2::new(-2.4, 1.4)),
            [
                terrain_point(Vec2::new(-0.2, 0.2)),
                terrain_point(Vec2::new(2.2, -1.2)),
            ],
        )
        .wait(0.35)
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("heightmap_brush"))
        .insert_resource(ClearColor(Color::srgb(0.09, 0.12, 0.19)))
        .add_plugins(DraggablePlugin::new(TerrainDemo::initial(), view))
        .add_plugins(DragHistoryPlugin::<TerrainDemo>::new(32))
        .insert_resource(LabelsResource::<TerrainDemo>::new(labels, LABEL_LAYER))
        .add_plugins(LabelPlugin::<TerrainDemo>::default())
        .add_plugins(TourPlugin::new(scripted_tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_heightmap_brush.gif")
                .with_title("heightmap_brush")
                .with_description("Heightmap: continuous paint_stroke over DragSpace::heightfield")
                .animation(600),
        )
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_perspective_scene(
                &mut commands,
                Vec3::new(0.0, 7.6, 8.6),
                Vec3::new(0.0, 0.2, -0.3),
            );
        })
        .add_systems(Update, handle_undo_redo);
}

fn main() {
    let mut app = App::new();
    run(&mut app);
    app.run();
}
