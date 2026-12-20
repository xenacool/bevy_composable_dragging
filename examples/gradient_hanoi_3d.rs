//! The Towers of Hanoi with gradient 3D shapes from `bevy_gradmesh`.
//!
//! Only the top disk of a peg can be dragged. It floats under the pointer while the preview
//! shows the nearest legal peg, and settles into place when it gets close.
//!
//! Every disk carries its own gradient `Style`, which changes with the peg it rests on. While a
//! disk is dragged, the engine blends the styles of the previewed pegs with `Style::lerp` from
//! `bevy_gradmesh` 0.2.0, so the gradient shifts as the disk travels.
//!
//! Run with `cargo run --example gradient_hanoi_3d --features shapes-3d`.

use bevy::prelude::*;
use bevy_composable_dragging::ops::closest_states;
use bevy_composable_dragging::{DragModel, DraggablePlugin, View, ViewNode};
use bevy_gradmesh::Style;

mod common;
use common::SceneCamera;
use common::screenshot::AutoScreenshotPlugin;
use common::tour::{Point, Tour, TourPlugin, through_camera};

const DISKS: usize = 4;
const PEG_SPACING: f32 = 3.0;
const DISK_HEIGHT: f32 = 0.4;
/// The preview settles into a peg once the disk is this close to it.
const SNAP: f32 = 0.35;

/// The disks on each peg from bottom to top; a disk is identified by its size.
#[derive(Clone)]
struct Hanoi {
    pegs: [Vec<usize>; 3],
}

fn peg_x(peg: usize) -> f32 {
    (peg as f32 - 1.0) * PEG_SPACING
}

fn disk_position(peg: usize, level: usize) -> Vec2 {
    Vec2::new(
        peg_x(peg),
        0.2 + (level as f32 + 0.5) * (DISK_HEIGHT + 0.05),
    )
}

fn disk_diameter(disk: usize) -> f32 {
    1.0 + 0.55 * disk as f32
}

/// The states reachable by moving the top disk of `peg` to any peg it may rest on, including
/// leaving it where it is.
fn moves(hanoi: &Hanoi, peg: usize) -> Vec<Hanoi> {
    let disk = *hanoi.pegs[peg].last().expect("a peg with a draggable disk");
    let mut options = vec![hanoi.clone()];
    for target in (0..3).filter(|&target| target != peg) {
        if hanoi.pegs[target].last().is_none_or(|&top| top > disk) {
            let mut moved = hanoi.clone();
            moved.pegs[peg].pop();
            moved.pegs[target].push(disk);
            options.push(moved);
        }
    }
    options
}

/// A unit cuboid, scaled by the caller.
fn cuboid(id: String) -> ViewNode<Hanoi> {
    ViewNode::cuboid(id, Vec3::ONE, 0.08)
}

/// A unit cylinder, scaled by the caller.
fn cylinder(id: String) -> ViewNode<Hanoi> {
    ViewNode::cylinder(id, 0.5, 1.0)
}

/// The gradient of a disk: a dark shade of its hue at the bottom and a bright color at the top
/// whose hue depends on the peg, so the two ends of the gradient change independently.
fn disk_style(disk: usize, peg: usize) -> Style {
    let hue = disk as f32 * 360.0 / DISKS as f32;
    Style::dual_directional_up(
        Color::hsl(hue, 0.8, 0.22),
        Color::hsl(hue + peg as f32 * 50.0, 0.85, 0.6),
    )
}

fn view(hanoi: &Hanoi) -> View<Hanoi> {
    let mut view = View::new();
    let mut base = cuboid("base".into())
        .at_xy(Vec2::new(0.0, 0.05))
        .with_color(Color::srgb(0.45, 0.4, 0.38));
    base.transform.scale = Vec3::new(10.0, 0.3, 2.2);
    view.push(base);
    for peg in 0..3 {
        let mut post = cylinder(format!("peg-{peg}"))
            .at_xy(Vec2::new(peg_x(peg), 1.35))
            .with_color(Color::srgb(0.7, 0.68, 0.65));
        post.transform.scale = Vec3::new(0.18, 2.6, 0.18);
        view.push(post);
    }
    for (peg, disks) in hanoi.pegs.iter().enumerate() {
        for (level, &disk) in disks.iter().enumerate() {
            let hue = disk as f32 * 360.0 / DISKS as f32;
            let mut shape = cylinder(format!("disk-{disk}"))
                .at_xy(disk_position(peg, level))
                .with_color(Color::hsl(hue, 0.7, 0.55))
                .with_style(disk_style(disk, peg));
            let diameter = disk_diameter(disk);
            shape.transform.scale = Vec3::new(diameter, DISK_HEIGHT, diameter);
            if level + 1 == disks.len() {
                let snapshot = hanoi.clone();
                shape = shape.draggable(move || {
                    closest_states(moves(&snapshot, peg))
                        .with_floating()
                        .with_snap_radius(SNAP)
                });
            }
            view.push(shape);
        }
    }
    view
}

fn disk_pt(peg: usize, level: usize) -> Point {
    through_camera::<SceneCamera>(move |_| Some(disk_position(peg, level).extend(0.0)))
}

/// Grabs a disk on its rim (+X offset) so the tilted perspective ray avoids hitting the vertical
/// peg post rising through the disk's center.
fn disk_rim(id: &'static str) -> Point {
    through_camera::<SceneCamera>(move |world| {
        let pos = world
            .resource::<DragModel<Hanoi>>()
            .view()
            .world_position(id)?;
        Some(pos + Vec3::new(0.35, 0.0, 0.0))
    })
}

/// Three legal Tower of Hanoi moves showing floating preview, snap settling, and per-peg gradients.
fn scripted_tour() -> Tour {
    Tour::new()
        .wait(0.25)
        // Move smallest disk (0) from peg 0 -> peg 1.
        .drag(disk_rim("disk-0"), [disk_pt(1, 0)])
        .wait(0.35)
        // Move disk 1 from peg 0 -> peg 2.
        .drag(disk_rim("disk-1"), [disk_pt(2, 0)])
        .wait(0.35)
        // Stack disk 0 from peg 1 onto disk 1 on peg 2.
        .drag(disk_rim("disk-0"), [disk_pt(2, 1)])
        .wait(0.45)
}

fn setup_app(app: &mut App) {
    let hanoi = Hanoi {
        pegs: [(0..DISKS).rev().collect(), Vec::new(), Vec::new()],
    };
    app.add_plugins(DraggablePlugin::new(hanoi, view))
        .add_systems(Startup, |mut commands: Commands| {
            common::spawn_perspective_scene(
                &mut commands,
                Vec3::new(0.0, 3.2, 9.5),
                Vec3::new(0.0, 1.3, 0.0),
            );
        });
}

/// Run this example. Called by the WASM runner.
pub fn run(app: &mut App) {
    app.add_plugins(common::default_plugins("gradient_hanoi_3d"));
    setup_app(app);
    app.add_plugins(TourPlugin::new(scripted_tour)).add_plugins(
        AutoScreenshotPlugin::new("screenshot_gradient_hanoi_3d.gif")
            .with_title("gradient_hanoi_3d")
            .with_description("shapes-3d: legal peg moves with Style::lerp gradients")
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
    fn tour_moves_three_disks_legally_across_pegs() {
        let mut mouse = Mouse::<Hanoi, SceneCamera>::new(setup_app);
        let drag_disk = |mouse: &mut Mouse<Hanoi, SceneCamera>, id: &str, peg: usize, level: usize| {
            let pos = mouse
                .app
                .world()
                .resource::<DragModel<Hanoi>>()
                .view()
                .world_position(id)
                .unwrap();
            let from = mouse.scene_point(pos + Vec3::new(0.35, 0.0, 0.0));
            let to = mouse.scene_point(disk_position(peg, level).extend(0.0));
            mouse.drag(from, &[from.lerp(to, 0.5), to]);
        };

        drag_disk(&mut mouse, "disk-0", 1, 0);
        assert_eq!(mouse.state().pegs[1], vec![0]);

        drag_disk(&mut mouse, "disk-1", 2, 0);
        assert_eq!(mouse.state().pegs[2], vec![1]);

        drag_disk(&mut mouse, "disk-0", 2, 1);
        assert_eq!(mouse.state().pegs[2], vec![1, 0]);
        assert!(mouse.state().pegs[1].is_empty());
    }
}
