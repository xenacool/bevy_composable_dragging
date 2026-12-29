//! Rearranging an equation by direct manipulation, after Graspable Math: drag a term across the
//! equals sign to flip its sign, drag a factor across to divide or multiply the other side
//! (including negated products and negated fractions like `-(8/x)`), and drop a term on a like
//! term to combine them.
//!
//! Run with `cargo run --example graspable_math --features gradmesh,shared-graph`.

use bevy::prelude::*;
use bevy_composable_dragging::{DragModel, DraggablePlugin, NodeEntities, Rendering};

mod algebra;
#[path = "../common/mod.rs"]
mod common;
mod equation;
mod layout;
#[cfg(test)]
mod tests;

use common::screenshot::AutoScreenshotPlugin;
use common::tour::{self, Tour, TourPlugin};
use equation::Equation;
use layout::{EM, INK, VIEWPORT_HEIGHT, view};

/// Runs in `PostUpdate` after `sync_nodes` so newly spawned `Text2d` glyphs inherit transition
/// opacity before the first render frame.
pub(crate) fn sync_glyph_opacity(
    model: Res<DragModel<Equation>>,
    entities: Res<NodeEntities<Equation>>,
    mut colors: Query<&mut TextColor>,
) {
    let opacities = model.view().effective_opacities();
    for (id, entity) in entities.iter() {
        if let Ok(mut color) = colors.get_mut(entity) {
            let target = INK.with_alpha(opacities.get(id).copied().unwrap_or(1.0));
            if color.0 != target {
                color.0 = target;
            }
        }
    }
}

fn node_point(id: &'static str, offset: Vec2) -> tour::Point {
    tour::through_camera::<common::SceneCamera>(move |world| {
        let pos = world.resource::<DragModel<Equation>>().view().world_position(id)?;
        Some(pos + offset.extend(0.0))
    })
}

fn solve_tour() -> Tour {
    Tour::new()
        .wait(0.25)
        .drag(
            node_point("term-4", Vec2::ZERO),
            [node_point("term-8", Vec2::X * 2.0 * EM)],
        )
        .wait(0.30)
        .drag(
            node_point("term-4", Vec2::ZERO),
            [node_point("term-6", Vec2::ZERO)],
        )
        .wait(0.30)
        .drag(
            node_point("term-8", Vec2::ZERO),
            [node_point("term-1", Vec2::NEG_X * 1.1 * EM)],
        )
        .wait(0.30)
        .drag(
            node_point("term-8", Vec2::ZERO),
            [node_point("term-1", Vec2::ZERO)],
        )
        .wait(0.30)
        .drag(
            node_point("fac-2", Vec2::ZERO),
            [node_point("term-6", Vec2::NEG_Y * 0.8 * EM)],
        )
        .wait(0.45)
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("graspable_math"))
        .add_plugins(DraggablePlugin::new(Equation::initial(), view).with_rendering(Rendering::Flat))
        .add_plugins(TourPlugin::new(solve_tour))
        .add_plugins(
            AutoScreenshotPlugin::new("screenshot_graspable_math.gif")
                .with_title("graspable_math")
                .with_description(
                    "shared-graph: direct manipulation solving 2x + 4 = 12 - 2x to x = 2",
                )
                .animation(600),
        )
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_cameras_2d(&mut commands, VIEWPORT_HEIGHT);
        })
        .add_systems(PostUpdate, sync_glyph_opacity);
}

fn main() {
    let mut app = App::new();
    run(&mut app);
    app.run();
}
