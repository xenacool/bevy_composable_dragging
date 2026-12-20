//! A three-way selector: `between` blends inside the hull of three targets.
//!
//! The knob blends its color between the neighboring choices while it is dragged along the rail.

use bevy::prelude::*;
use bevy_composable_dragging::ops::between;
use bevy_composable_dragging::{DraggablePlugin, View, ViewNode};

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Point, Tour, TourPlugin, node, through_camera};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Choice {
    Red,
    Green,
    Blue,
}

const CHOICES: [Choice; 3] = [Choice::Red, Choice::Green, Choice::Blue];

impl Choice {
    fn x(&self) -> f32 {
        match self {
            Choice::Red => -2.5,
            Choice::Green => 0.0,
            Choice::Blue => 2.5,
        }
    }

    fn color(&self) -> Color {
        match self {
            Choice::Red => Color::srgb(0.9, 0.3, 0.3),
            Choice::Green => Color::srgb(0.3, 0.8, 0.4),
            Choice::Blue => Color::srgb(0.3, 0.5, 0.95),
        }
    }

    fn id(&self) -> &'static str {
        match self {
            Choice::Red => "red",
            Choice::Green => "green",
            Choice::Blue => "blue",
        }
    }
}

fn view(state: &Choice) -> View<Choice> {
    let mut view = View::new().with(
        ViewNode::rectangle("rail", Vec2::new(5.6, 0.25)).with_color(Color::srgb(0.3, 0.32, 0.38)),
    );
    for choice in CHOICES {
        view.push(
            ViewNode::circle(format!("dot-{}", choice.id()), 0.5)
                .at_xy(Vec2::new(choice.x(), 0.0))
                .with_z(0.05)
                .with_color(Color::srgb(0.55, 0.57, 0.62)),
        );
    }
    view.with(
        ViewNode::circle("knob", 1.1)
            .at_xy(Vec2::new(state.x(), 0.0))
            .with_z(0.1)
            .with_color(state.color())
            .draggable(|| between(CHOICES)),
    )
}

fn choice_pt(choice: Choice) -> Point {
    through_camera::<SceneCamera>(move |_| Some(Vec3::new(choice.x(), 0.0, 0.0)))
}

fn scripted_tour() -> Tour {
    Tour::new()
        .wait(0.2)
        .drag(node::<Choice, SceneCamera>("knob"), [choice_pt(Choice::Green)])
        .wait(0.3)
        .drag(node::<Choice, SceneCamera>("knob"), [choice_pt(Choice::Blue)])
        .wait(0.35)
}

fn setup_app(app: &mut App) {
    app.add_plugins(DraggablePlugin::new(Choice::Red, view))
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_cameras(&mut commands, 5.0);
        });
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("three_way"));
    setup_app(app);
    app.add_plugins(TourPlugin::new(scripted_tour)).add_plugins(
        AutoScreenshotPlugin::new("screenshot_three_way.gif")
            .with_title("three_way")
            .with_description("between: three targets")
            .animation(600),
    );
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

    #[test]
    fn tour_drags_knob_across_all_three_choices() {
        let mut mouse = Mouse::<Choice, SceneCamera>::new(setup_app);
        for target in [Choice::Green, Choice::Blue] {
            let from = mouse.scene_position_of("knob");
            let to = mouse.scene_point(Vec3::new(target.x(), 0.0, 0.0));
            mouse.drag(from, &[from.lerp(to, 0.5), to]);
            assert_eq!(*mouse.state(), target);
        }
    }
}
