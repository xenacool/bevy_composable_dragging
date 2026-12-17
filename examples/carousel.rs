//! A swipeable 3D card carousel with depth-based gradient blending.
//!
//! Cards orbit in a circle (coverflow style). Dragging the active card or the navigation
//! dot smoothly transitions between slides. Cards further away get dimmer styles, and the
//! transition interpolates the gradient as cards move through depth.
//!
//! Run with `cargo run --example carousel --features shapes-3d`.

use bevy::prelude::*;
use bevy_composable_dragging::ops::{between, closest};
use bevy_composable_dragging::{DragSpace, DraggablePlugin, View, ViewNode};
use bevy_gradmesh::Style;

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Tour, TourPlugin, node, through_camera};

/// The slides in the carousel (hue, saturation, lightness).
const SLIDES: [(&str, (f32, f32, f32)); 4] = [
    ("Slide 0", (210.0, 0.1, 0.95)),
    ("Slide 1", (45.0, 0.15, 0.90)),
    ("Slide 2", (140.0, 0.1, 0.95)),
    ("Slide 3", (320.0, 0.12, 0.93)),
];

/// Width of each card.
const CARD_WIDTH: f32 = 2.4;
/// Height of each card.
const CARD_HEIGHT: f32 = 1.6;
/// Depth radius of the carousel orbit.
const ORBIT_RADIUS: f32 = 3.0;
/// Number of slides.
const NUM_SLIDES: usize = SLIDES.len();

/// Which slide is currently active (as a float for interpolation).
#[derive(Clone)]
struct Carousel {
    slide: f32,
}

/// Round the slide value to the nearest integer index.
fn slide_index(slide: f32) -> usize {
    let wrapped = slide.round().rem_euclid(NUM_SLIDES as f32);
    (0..NUM_SLIDES)
        .find(|&i| (i as f32 - wrapped).abs() < 0.5)
        .unwrap_or(0)
}

/// The angle of slide `idx` relative to the active slide.
fn slide_angle(idx: usize, active: usize) -> f32 {
    let diff = if idx >= active {
        idx - active
    } else {
        NUM_SLIDES - (active - idx)
    };
    (diff as f32 / NUM_SLIDES as f32) * std::f32::consts::TAU
}

/// The 3D position of a slide in the carousel (active slide at +Z, facing the camera).
fn slide_position(idx: usize, state: &Carousel) -> Vec3 {
    let active = slide_index(state.slide);
    let angle = slide_angle(idx, active);
    Vec3::new(angle.sin() * ORBIT_RADIUS, 0.0, angle.cos() * ORBIT_RADIUS)
}

/// The gradient style of a slide based on its distance from active.
fn slide_style(idx: usize, state: &Carousel) -> Style {
    let (hue, sat, lit) = SLIDES[idx].1;
    let active = slide_index(state.slide);
    if idx == active {
        Style::dual_directional_up(Color::hsl(hue, sat, lit * 0.6), Color::hsl(hue, sat, lit))
    } else {
        Style::dual_directional_up(
            Color::hsl(hue, sat * 0.5, lit * 0.3),
            Color::hsl(hue, sat * 0.5, lit * 0.5),
        )
    }
}

fn view(state: &Carousel) -> View<Carousel> {
    let mut view = View::new();
    let active = slide_index(state.slide);

    // Ground plane
    let mut ground = ViewNode::cuboid("ground", Vec3::new(12.0, 0.1, 12.0), 0.05)
        .at(Vec3::new(0.0, -1.35, 0.0))
        .with_color(Color::srgb(0.12, 0.12, 0.18));
    ground.casts_shadow = false;
    view.push(ground);

    // Cards
    for (idx, &(_, (hue, sat, lit))) in SLIDES.iter().enumerate() {
        let pos = slide_position(idx, state);
        let angle = slide_angle(idx, active);
        let is_active = idx == active;
        let start = state.clone();

        let opacity = if is_active { 1.0 } else { 0.15 };

        let mut card = ViewNode::cuboid(
            format!("card-{idx}"),
            Vec3::new(CARD_WIDTH, CARD_HEIGHT, 0.12),
            0.08,
        )
        .at(pos)
        .with_color(Color::hsl(hue, sat, lit))
        .with_style(slide_style(idx, state))
        .with_rotation(Quat::from_rotation_y(angle))
        .with_opacity(opacity);

        // Only the active card is draggable — uses closest with between branches
        if is_active {
            card = card
                .draggable(move || {
                    let mut branches = Vec::new();
                    let current = slide_index(start.slide);
                    if current > 0 {
                        branches.push(between([
                            start.clone(),
                            Carousel {
                                slide: (current - 1) as f32,
                            },
                        ]));
                    }
                    if current < NUM_SLIDES - 1 {
                        branches.push(between([
                            start.clone(),
                            Carousel {
                                slide: (current + 1) as f32,
                            },
                        ]));
                    }
                    closest(branches)
                })
                .in_space(DragSpace::plane(Vec3::ZERO, Dir3::Y));
        }

        view.push(card);
    }

    // Navigation dots (placed in front of and below the active card so they are never occluded)
    let dot_y = -1.0;
    let dot_z = ORBIT_RADIUS + 0.6;
    for idx in 0..NUM_SLIDES {
        let is_active = idx == active;
        let dot_radius = if is_active { 0.12 } else { 0.07 };
        let dot_x = (idx as f32 - (NUM_SLIDES - 1) as f32 / 2.0) * 0.55;
        let mut dot = ViewNode::sphere(format!("dot-{idx}"), dot_radius)
            .at(Vec3::new(dot_x, dot_y, dot_z))
            .with_color(if is_active {
                Color::srgb(0.23, 0.51, 0.97)
            } else {
                Color::srgb(0.83, 0.84, 0.85)
            });
        dot.casts_shadow = false;

        // The active dot is draggable — uses between to interpolate across all slides
        if is_active {
            dot = dot
                .draggable(move || {
                    let targets: Vec<Carousel> = (0..NUM_SLIDES)
                        .map(|i| Carousel { slide: i as f32 })
                        .collect();
                    between(targets)
                })
                .in_space(DragSpace::plane(Vec3::new(0.0, dot_y, 0.0), Dir3::Y));
        }

        view.push(dot);
    }

    view
}

fn tour() -> Tour {
    Tour::new()
        .wait(0.3)
        // Swipe the active card left to advance to slide 1
        .drag(
            node::<Carousel, SceneCamera>("card-0"),
            [through_camera::<SceneCamera>(|_| {
                Some(Vec3::new(-2.2, 0.0, 1.5))
            })],
        )
        .wait(0.3)
        // Drag the active navigation dot to slide 2
        .drag(
            node::<Carousel, SceneCamera>("dot-1"),
            [node::<Carousel, SceneCamera>("dot-2")],
        )
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    let carousel = Carousel { slide: 0.0 };
    app.add_plugins(common::default_plugins("carousel"))
        .add_plugins(DraggablePlugin::new(carousel, view))
        .add_plugins(TourPlugin::new(tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_carousel.gif")
                .with_title("carousel")
                .with_description("closest + between")
                .animation(600),
        )
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_perspective_scene(
                &mut commands,
                Vec3::new(0.0, 2.0, 8.5),
                Vec3::new(0.0, -0.35, 0.0),
            );
        });
}

fn main() {
    let mut app = App::new();
    run(&mut app);
    app.run();
}
