//! Geometry morphing and `Presence` transitions with overshoot.
//!
//! Drag the central token between the four corners to watch its `bevy_gradmesh` shape and
//! gradient style morph smoothly across Disc, Star, Hexagon, and Square via `Shape::lerp` and
//! `Style::lerp`. Each active corner also reveals three companion nodes that demonstrate the
//! three `Presence` modes side by side:
//! - `Presence::Fade` (an outer halo ring around the active corner),
//! - `Presence::Emerge` (two orbiting pips growing out of the morphing token), and
//! - `Presence::Pop` (a sharp badge diamond switching at the midpoint).
//!
//! Releasing onto a corner settles with `.with_overshoot(0.18)`.
//!
//! Run with `cargo run --example morph_and_presence --features shapes-3d`.

use bevy::prelude::*;
use bevy_composable_dragging::label::{Label, LabelPlugin, LabelsResource};
use bevy_composable_dragging::ops::{BetweenOptions, Interpolation, between_with};
use bevy_composable_dragging::{DraggablePlugin, Presence, View, ViewNode};
use bevy_gradmesh::{Shape, ShapeDetail, Style};

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Point, Tour, TourPlugin, node, through_camera};

/// Half-extent of the square of corner pads.
const HALF: f32 = 2.4;
/// Render layer for text labels.
const LABEL_LAYER: usize = 3;

/// One of four distinct shapes arranged at the corners of a square.
#[derive(Clone, PartialEq, Eq)]
enum Form {
    Disc,
    Star,
    Hex,
    Square,
}

const FORMS: [Form; 4] = [Form::Disc, Form::Star, Form::Hex, Form::Square];

impl Form {
    fn id(&self) -> &'static str {
        match self {
            Self::Disc => "disc",
            Self::Star => "star",
            Self::Hex => "hex",
            Self::Square => "square",
        }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Disc => "Disc",
            Self::Star => "Star",
            Self::Hex => "Hex",
            Self::Square => "Square",
        }
    }

    fn position(&self) -> Vec2 {
        match self {
            Self::Disc => Vec2::new(-HALF, HALF),
            Self::Star => Vec2::new(HALF, HALF),
            Self::Hex => Vec2::new(HALF, -HALF),
            Self::Square => Vec2::new(-HALF, -HALF),
        }
    }

    fn shape(&self) -> Shape {
        let d = ShapeDetail::Medium;
        match self {
            Self::Disc => Shape::disc(1.05, d),
            Self::Star => Shape::star(5, 1.2, 0.5, d),
            Self::Hex => Shape::polygon(6, 1.1, d),
            Self::Square => Shape::rectangle(Vec2::splat(1.9), d),
        }
    }

    fn style(&self) -> Style {
        match self {
            Self::Disc => {
                Style::dual_directional_up(Color::srgb(0.18, 0.45, 0.88), Color::srgb(0.32, 0.88, 0.96))
            }
            Self::Star => {
                Style::dual_directional_up(Color::srgb(0.92, 0.34, 0.22), Color::srgb(0.98, 0.84, 0.28))
            }
            Self::Hex => {
                Style::dual_directional_up(Color::srgb(0.14, 0.58, 0.42), Color::srgb(0.45, 0.92, 0.62))
            }
            Self::Square => {
                Style::dual_directional_up(Color::srgb(0.48, 0.24, 0.82), Color::srgb(0.94, 0.42, 0.78))
            }
        }
    }

    fn accent(&self) -> Color {
        match self {
            Self::Disc => Color::srgb(0.35, 0.82, 0.96),
            Self::Star => Color::srgb(0.98, 0.72, 0.26),
            Self::Hex => Color::srgb(0.4, 0.88, 0.58),
            Self::Square => Color::srgb(0.88, 0.44, 0.82),
        }
    }
}

fn view(form: &Form) -> View<Form> {
    let mut view = View::new().with(
        ViewNode::rectangle("plate", Vec2::splat(2.0 * HALF + 2.4))
            .with_z(-0.2)
            .with_color(Color::srgb(0.12, 0.14, 0.19))
            .pickable(false),
    );

    // Corner pads showing each target form.
    for other in FORMS {
        view.push(
            ViewNode::ring(format!("pad-{}", other.id()), 0.52, 0.42)
                .at_xy(other.position())
                .with_z(-0.05)
                .with_style(Style::shaded(other.accent(), 0.45))
                .pickable(false),
        );
    }

    // Main morphing shape: same node ID across all four states so Geometry::lerp morphs the
    // outline and Style::lerp blends the gradient.
    let active_pos = form.position();
    view.push(
        ViewNode::grad("morph-shape", form.shape())
            .at_xy(active_pos)
            .with_z(0.1)
            .with_style(form.style())
            .with_overshoot(0.18)
            .draggable(|| {
                between_with(
                    FORMS,
                    BetweenOptions::new()
                        .with_interpolation(Interpolation::NaturalNeighbor)
                        .with_sharpness(1.25),
                )
            }),
    );

    // Three companion nodes exist only for the current Form, showcasing all three Presence modes.
    let tag = form.id();
    let accent = form.accent();

    // 1. Presence::Fade — halo ring fades in/out around the active pad.
    view.push(
        ViewNode::ring(format!("fade-{tag}"), 1.48, 1.36)
            .at_xy(active_pos)
            .with_z(0.02)
            .with_style(Style::shaded(accent, 0.7))
            .presence(Presence::Fade)
            .pickable(false),
    );

    // 2. Presence::Emerge — orbiting pips grow out of "morph-shape" and shrink back into it.
    let pip_offsets = [Vec2::new(-1.55, 0.75), Vec2::new(-1.55, -0.75)];
    for (idx, offset) in pip_offsets.iter().enumerate() {
        view.push(
            ViewNode::disc(format!("emerge-{tag}-{idx}"), 0.24)
                .at_xy(active_pos + *offset)
                .with_z(0.15)
                .with_style(Style::shaded(accent, 0.6))
                .emerge_from("morph-shape")
                .with_overshoot(0.2)
                .pickable(false),
        );
    }

    // 3. Presence::Pop — crisp diamond badge switches sharply at the midpoint.
    view.push(
        ViewNode::grad(
            format!("pop-{tag}"),
            Shape::polygon(4, 0.34, ShapeDetail::Low),
        )
        .at_xy(active_pos + Vec2::new(1.55, 0.0))
        .with_z(0.15)
        .with_style(Style::shaded(Color::srgb(0.98, 0.96, 0.85), 0.75))
        .presence(Presence::Pop)
        .pickable(false),
    );

    view
}

fn labels(form: &Form, _view: &View<Form>) -> Vec<Label> {
    let mut out: Vec<Label> = FORMS
        .iter()
        .map(|f| {
            Label::new(format!("lbl-{}", f.id()), f.name(), format!("pad-{}", f.id()))
                .with_offset(Vec2::new(0.0, -114.0))
                .with_font_size(14.0)
        })
        .collect();

    let tag = form.id();
    out.push(
        Label::new(
            format!("lbl-emerge-{tag}"),
            "Emerge",
            format!("emerge-{tag}-0"),
        )
        .with_offset(Vec2::new(-32.0, 26.0))
        .with_font_size(12.0),
    );
    out.push(
        Label::new(format!("lbl-pop-{tag}"), "Pop", format!("pop-{tag}"))
            .with_offset(Vec2::new(0.0, 34.0))
            .with_font_size(12.0),
    );
    out.push(
        Label::new(format!("lbl-fade-{tag}"), "Fade", format!("fade-{tag}"))
            .with_offset(Vec2::new(0.0, 114.0))
            .with_font_size(12.0),
    );
    out
}

fn corner(form: Form) -> Point {
    through_camera::<SceneCamera>(move |_| Some(form.position().extend(0.0)))
}

fn scripted_tour() -> Tour {
    Tour::new()
        .wait(0.25)
        // Disc -> Star (pausing briefly at center to show multi-way morph), then release with overshoot.
        .drag(
            node::<Form, SceneCamera>("morph-shape"),
            [
                through_camera::<SceneCamera>(|_| Some(Vec3::new(0.0, HALF, 0.0))),
                corner(Form::Star),
            ],
        )
        .wait(0.55)
        // Star -> Hex
        .drag(node::<Form, SceneCamera>("morph-shape"), [corner(Form::Hex)])
        .wait(0.55)
        // Hex -> Square
        .drag(
            node::<Form, SceneCamera>("morph-shape"),
            [corner(Form::Square)],
        )
        .wait(0.55)
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("morph_and_presence"))
        .add_plugins(DraggablePlugin::new(Form::Disc, view))
        .insert_resource(LabelsResource::<Form>::new(labels, LABEL_LAYER))
        .add_plugins(LabelPlugin::<Form>::default())
        .add_plugins(TourPlugin::new(scripted_tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_morph_and_presence.gif")
                .with_title("morph_and_presence")
                .with_description("Geometry morphing + Presence (Fade, Emerge, Pop)")
                .animation(600),
        )
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_cameras(&mut commands, 10.5);
            commands.spawn((
                DirectionalLight {
                    illuminance: 10_000.0,
                    ..default()
                },
                Transform::from_xyz(1.5, 3.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
            ));
        });
}

fn main() {
    let mut app = App::new();
    run(&mut app);
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::mouse::Mouse;

    fn setup_app(app: &mut App) {
        app.add_plugins(DraggablePlugin::new(Form::Disc, view))
            .insert_resource(LabelsResource::<Form>::new(labels, LABEL_LAYER))
            .add_plugins(LabelPlugin::<Form>::default())
            .add_systems(Startup, |mut commands: Commands| {
                common::spawn_cameras(&mut commands, 10.5);
            });
    }

    #[test]
    fn dragging_to_each_corner_commits_that_form() {
        let mut mouse = Mouse::<Form, SceneCamera>::new(setup_app);
        for target in [Form::Star, Form::Hex, Form::Square] {
            let from = mouse.scene_position_of("morph-shape");
            let to = mouse.scene_point(target.position().extend(0.0));
            mouse.drag(from, &[from.lerp(to, 0.5), to]);
            assert_eq!(
                mouse.state().id(),
                target.id(),
                "expected {:?} after drag, got {:?}",
                target.id(),
                mouse.state().id()
            );
        }
    }
}
