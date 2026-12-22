use bevy::math::Vec2;
use bevy::prelude::Transform;

use super::*;
use crate::core::ViewNode;
use crate::ops::{between, closest_states};

/// The ray of a pointer that looks straight down at `point` of the XY plane.
fn ray_at(point: Vec2) -> Ray3d {
    Ray3d::new(point.extend(10.0), Dir3::NEG_Z)
}

fn press_at<S: Clone + Send + Sync + 'static>(
    model: &mut DragModel<S>,
    node: &str,
    point: Vec2,
) -> bool {
    model.press(
        node,
        Entity::PLACEHOLDER,
        ray_at(point),
        Dir3::NEG_Z,
        DragSpace::default(),
        |_| true,
    )
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Switch {
    Off,
    On,
}

fn switch_view(state: Switch) -> View<Switch> {
    let x = match state {
        Switch::Off => -50.0,
        Switch::On => 50.0,
    };
    View::new().with(
        ViewNode::circle("knob", 20.0)
            .at_xy(Vec2::new(x, 0.0))
            .draggable(|| between([Switch::Off, Switch::On])),
    )
}

fn model() -> DragModel<Switch> {
    DragModel::new(Switch::Off, |state| switch_view(*state))
}

#[test]
fn dragging_previews_and_drops_on_the_nearer_state() {
    let mut model = model();
    model.set_transition_duration(0.0);
    assert!(press_at(&mut model, "knob", Vec2::new(-50.0, 0.0)));
    assert!(model.start_drag().is_some());
    assert_eq!(model.dragged_node(), Some("knob"));

    model.drive(ray_at(Vec2::new(0.0, 0.0)));
    let preview = model.view().world_position("knob").unwrap();
    assert!(preview.x.abs() < 1e-3, "knob should be halfway: {preview}");

    model.drive(ray_at(Vec2::new(30.0, 20.0)));
    model.drop_drag();
    assert_eq!(*model.state(), Switch::On);
    assert!(!model.is_dragging());
    assert!((model.view().world_position("knob").unwrap().x - 50.0).abs() < 1e-3);
}

#[test]
fn dropping_animates_from_the_preview_to_the_new_layout() {
    let mut model = model();
    press_at(&mut model, "knob", Vec2::new(-50.0, 0.0));
    model.start_drag();
    model.drive(ray_at(Vec2::new(30.0, 0.0)));
    let released_at = model.view().world_position("knob").unwrap().x;
    model.drop_drag();
    assert!(model.is_transitioning());
    assert_eq!(*model.state(), Switch::On);

    model.advance_transition(0.05);
    let mid = model.view().world_position("knob").unwrap().x;
    assert!(mid > released_at && mid < 50.0);

    model.advance_transition(1.0);
    assert!(!model.is_transitioning());
    assert!((model.view().world_position("knob").unwrap().x - 50.0).abs() < 1e-3);
}

#[test]
fn a_node_can_be_grabbed_again_while_animating() {
    let mut model = model();
    press_at(&mut model, "knob", Vec2::new(-50.0, 0.0));
    model.start_drag();
    model.drive(ray_at(Vec2::new(30.0, 0.0)));
    model.drop_drag();
    model.advance_transition(0.05);
    let visible = model.view().world_position("knob").unwrap();
    assert!(press_at(&mut model, "knob", visible.truncate()));
    assert!(model.start_drag().is_some());
    assert!(!model.is_transitioning());
}

#[test]
fn the_grab_offset_keeps_the_knob_under_the_cursor() {
    let mut model = model();
    // Grab the knob 10 units to the right of its center.
    press_at(&mut model, "knob", Vec2::new(-40.0, 0.0));
    model.start_drag();
    model.drive(ray_at(Vec2::new(-30.0, 0.0)));
    assert!((model.view().world_position("knob").unwrap().x + 40.0).abs() < 1e-3);
}

#[test]
fn dropping_near_the_start_keeps_the_state() {
    let mut model = model();
    press_at(&mut model, "knob", Vec2::new(-50.0, 0.0));
    model.start_drag();
    model.drive(ray_at(Vec2::new(-40.0, 0.0)));
    model.drop_drag();
    assert_eq!(*model.state(), Switch::Off);
}

#[test]
fn a_press_released_without_moving_is_a_tap_that_drops_where_it_stands() {
    let mut model = model();
    model.set_transition_duration(0.0);
    assert!(press_at(&mut model, "knob", Vec2::new(-50.0, 0.0)));
    assert!(model.tap(ray_at(Vec2::new(-50.0, 0.0))));
    assert!(!model.is_dragging());
    assert_eq!(*model.state(), Switch::Off);
    assert!(press_at(&mut model, "knob", Vec2::new(-30.0, 0.0)));
    assert!(model.tap(ray_at(Vec2::new(-30.0, 0.0))));
    assert_eq!(*model.state(), Switch::Off);
    assert!(press_at(&mut model, "knob", Vec2::new(-50.0, 0.0)));
    model.start_drag();
    assert!(
        !model.tap(ray_at(Vec2::new(-50.0, 0.0))),
        "a drag has no tap"
    );
}

#[test]
fn a_tap_without_a_press_does_nothing() {
    let mut model = model();
    assert!(!model.tap(ray_at(Vec2::ZERO)));
    assert!(!model.is_dragging());
}

#[test]
fn pressing_a_missing_node_does_not_start_a_drag() {
    let mut model = model();
    assert!(!press_at(&mut model, "nothing", Vec2::ZERO));
    assert!(model.start_drag().is_none());
}

#[test]
fn set_state_cancels_a_drag() {
    let mut model = model();
    press_at(&mut model, "knob", Vec2::new(-50.0, 0.0));
    model.start_drag();
    model.set_state(Switch::On);
    assert!(!model.is_dragging());
    assert_eq!(*model.state(), Switch::On);
}

/// Two lanes the item can be dragged between; the state is the item's lane.
#[derive(Clone)]
struct Lane(usize);

/// The item sits in its lane; a bystander moves the opposite way.
fn lanes_view(lane: &Lane) -> View<Lane> {
    View::new()
        .with(
            ViewNode::circle("item", 10.0)
                .at_xy(Vec2::new(0.0, lane.0 as f32 * 100.0))
                .draggable(|| closest_states([Lane(0), Lane(1)])),
        )
        .with(
            ViewNode::circle("bystander", 10.0)
                .at_xy(Vec2::new(50.0, -(lane.0 as f32) * 100.0)),
        )
}

#[test]
fn switching_branches_blends_the_preview_over_time() {
    let mut model = DragModel::new(Lane(0), lanes_view);
    press_at(&mut model, "item", Vec2::ZERO);
    model.start_drag();
    model.drive(ray_at(Vec2::new(0.0, 10.0)));
    assert!(!model.is_transitioning());
    assert_eq!(model.view().world_position("item").unwrap().y, 0.0);

    // Crossing to the other lane starts a blend for the rest of the view instead of a jump.
    model.drive(ray_at(Vec2::new(0.0, 90.0)));
    assert!(model.is_transitioning());
    let bystander =
        |model: &DragModel<Lane>| model.view().world_position("bystander").unwrap().y;
    assert!(
        bystander(&model).abs() < 1e-3,
        "the blend starts at the old preview"
    );
    // The dragged node never lags behind: it is already in its new lane.
    assert!((model.view().world_position("item").unwrap().y - 100.0).abs() < 1e-3);

    model.advance_transition(0.05);
    let middle = bystander(&model);
    assert!(middle < 0.0 && middle > -100.0, "blending: {middle}");

    model.advance_transition(1.0);
    assert!(!model.is_transitioning());
    assert!((bystander(&model) + 100.0).abs() < 1e-3);
}

/// A walker on cells 100 apart that can move one cell per drag step.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Walker(i32);

fn walker_view(walker: Walker) -> View<Walker> {
    let step = move |delta: i32| Walker((walker.0 + delta).clamp(0, 3));
    View::new().with(
        ViewNode::circle("walker", 10.0)
            .at_xy(Vec2::new(walker.0 as f32 * 100.0, 0.0))
            .draggable(move || {
                closest_states([step(-1), step(0), step(1)])
                    .with_chaining()
                    .with_drop_transition(0.0)
            }),
    )
}

#[test]
fn chaining_walks_across_several_states_in_one_drag() {
    let mut model = DragModel::new(Walker(0), |walker| walker_view(*walker));
    press_at(&mut model, "walker", Vec2::ZERO);
    model.start_drag();
    model.drive(ray_at(Vec2::new(240.0, 0.0)));
    assert!(model.is_dragging());
    assert_eq!(*model.state(), Walker(2), "each chained state is committed");
    assert!(
        model.is_transitioning(),
        "the preview blends into the chain"
    );

    model.drop_drag();
    assert_eq!(*model.state(), Walker(2));
}

#[test]
fn a_spec_chooses_its_own_drop_duration() {
    let mut model = DragModel::new(Walker(0), |walker| walker_view(*walker));
    press_at(&mut model, "walker", Vec2::ZERO);
    model.start_drag();
    model.drive(ray_at(Vec2::new(90.0, 0.0)));
    model.drop_drag();
    assert_eq!(*model.state(), Walker(1));
    assert!(
        !model.is_transitioning(),
        "a zero drop transition is instant"
    );
}

#[test]
fn a_zero_transition_duration_switches_branches_instantly() {
    let mut model = DragModel::new(Lane(0), lanes_view);
    model.set_transition_duration(0.0);
    press_at(&mut model, "item", Vec2::ZERO);
    model.start_drag();
    model.drive(ray_at(Vec2::new(0.0, 10.0)));
    model.drive(ray_at(Vec2::new(0.0, 90.0)));
    assert!(!model.is_transitioning());
    assert!((model.view().world_position("bystander").unwrap().y + 100.0).abs() < 1e-3);
}

/// A state whose only job is to carry the drag of a knob that follows the pointer point.
#[derive(Clone, PartialEq, Debug)]
struct Probe;

/// A knob at `home` that moves to the pointer point of its drag space, whatever the space is.
fn probe_view(space: DragSpace, home: Vec3) -> impl Fn(&Probe) -> View<Probe> + Clone {
    move |_| {
        View::new().with(ViewNode::circle("knob", 1.0).at(home).draggable_in(
            space.clone(),
            move || {
                crate::ops::custom(move |context| {
                    let context = context.clone();
                    Box::new(move |pointer| {
                        let mut view = context.render(&Probe);
                        view.set_world_transform(
                            "knob",
                            Transform::from_translation(pointer.point),
                        );
                        Frame::new(view, Probe, 0.0)
                    })
                })
            },
        ))
    }
}

fn probe_model(space: DragSpace, home: Vec3) -> DragModel<Probe> {
    let mut model = DragModel::new(Probe, probe_view(space, home));
    model.set_transition_duration(0.0);
    model
}

fn press_ray(model: &mut DragModel<Probe>, ray: Ray3d, forward: Dir3) -> bool {
    model.press(
        "knob",
        Entity::PLACEHOLDER,
        ray,
        forward,
        DragSpace::default(),
        |_| true,
    )
}

fn toward(from: Vec3, to: Vec3) -> Ray3d {
    Ray3d::new(from, Dir3::new(to - from).unwrap())
}

#[test]
fn a_drag_on_an_axis_stays_on_the_axis() {
    let space = DragSpace::axis(Vec3::ZERO, Dir3::X);
    let mut model = probe_model(space, Vec3::ZERO);
    assert!(press_ray(
        &mut model,
        toward(Vec3::new(0.1, 0.0, 10.0), Vec3::ZERO),
        Dir3::NEG_Z
    ));
    assert!(model.start_drag().is_some());
    model.drive(toward(Vec3::new(4.0, 3.0, 10.0), Vec3::new(4.0, 3.0, 0.0)));
    let knob = model.view().world_position("knob").unwrap();
    assert!(knob.distance(Vec3::new(4.0, 0.0, 0.0)) < 1e-3, "{knob}");
    model.drive(toward(
        Vec3::new(-2.0, 1.0, 5.0),
        Vec3::new(-2.0, -1.0, 0.0),
    ));
    let knob = model.view().world_position("knob").unwrap();
    assert!(
        knob.y.abs() < 1e-4 && knob.z.abs() < 1e-4 && knob.x < 0.0,
        "{knob}"
    );
}

#[test]
fn a_drag_on_a_tilted_plane_stays_on_the_plane() {
    let normal = Dir3::new(Vec3::new(0.0, 1.0, 1.0)).unwrap();
    let origin = Vec3::new(0.0, 0.0, 1.0);
    let mut model = probe_model(DragSpace::plane(origin, normal), origin);
    assert!(press_ray(
        &mut model,
        toward(Vec3::new(0.0, 0.0, 10.0), origin),
        Dir3::NEG_Z
    ));
    model.start_drag();
    let ray = toward(Vec3::new(2.0, 3.0, 10.0), Vec3::new(2.0, 0.0, 0.0));
    model.drive(ray);
    let knob = model.view().world_position("knob").unwrap();
    assert!(normal.dot(knob - origin).abs() < 1e-4, "{knob}");
    let hit = DragSpace::plane(origin, normal).resolve(ray).unwrap();
    assert!(knob.distance(hit - Vec3::ZERO) < 1e-3);
}

#[test]
fn a_screen_space_drags_in_a_plane_facing_the_camera() {
    let home = Vec3::new(0.0, 0.0, 3.0);
    let mut model = probe_model(DragSpace::screen(), home);
    assert!(press_ray(
        &mut model,
        toward(Vec3::new(0.0, 0.0, 10.0), home),
        Dir3::NEG_Z
    ));
    model.start_drag();
    model.drive(toward(Vec3::new(1.0, 2.0, 10.0), Vec3::new(1.0, 2.0, 0.0)));
    let knob = model.view().world_position("knob").unwrap();
    assert!(knob.distance(Vec3::new(1.0, 2.0, 3.0)) < 1e-3, "{knob}");
}

#[test]
fn a_node_without_a_space_uses_the_default_one() {
    let mut model = DragModel::new(Probe, |_: &Probe| {
        View::new().with(ViewNode::circle("knob", 1.0).draggable(|| {
            crate::ops::custom(|context| {
                let context = context.clone();
                Box::new(move |pointer| {
                    let mut view = context.render(&Probe);
                    view.set_world_transform(
                        "knob",
                        Transform::from_translation(pointer.point),
                    );
                    Frame::new(view, Probe, 0.0)
                })
            })
        }))
    });
    assert!(model.press(
        "knob",
        Entity::PLACEHOLDER,
        ray_at(Vec2::ZERO),
        Dir3::NEG_Z,
        DragSpace::world_plane(2.0),
        |_| true
    ));
    model.start_drag();
    model.drive(ray_at(Vec2::new(3.0, 1.0)));
    let knob = model.view().world_position("knob").unwrap();
    assert!(knob.distance(Vec3::new(3.0, 1.0, 2.0)) < 1e-4, "{knob}");
}

#[test]
fn a_ray_that_misses_the_space_keeps_the_last_frame() {
    let mut model = probe_model(DragSpace::world_plane(0.0), Vec3::ZERO);
    assert!(press_ray(&mut model, ray_at(Vec2::ZERO), Dir3::NEG_Z));
    model.start_drag();
    model.drive(ray_at(Vec2::new(2.0, 0.0)));
    let before = model.view().world_position("knob").unwrap();
    model.drive(Ray3d::new(Vec3::new(5.0, 5.0, 1.0), Dir3::X));
    assert_eq!(model.view().world_position("knob").unwrap(), before);
}

#[test]
fn the_grab_offset_is_a_vector_in_the_space() {
    let space = DragSpace::plane(Vec3::ZERO, Dir3::Z);
    let mut model = probe_model(space, Vec3::new(5.0, 0.0, 0.0));
    // The knob has diameter one, so a press at x = 5.4 hits it 0.4 from its center.
    assert!(press_ray(
        &mut model,
        ray_at(Vec2::new(5.4, 0.0)),
        Dir3::NEG_Z
    ));
    model.start_drag();
    model.drive(ray_at(Vec2::new(10.4, 0.0)));
    // The probe moves to the point it receives, which has the 0.4 offset removed.
    let knob = model.view().world_position("knob").unwrap();
    assert!(knob.distance(Vec3::new(10.0, 0.0, 0.0)) < 1e-4, "{knob}");
}

#[test]
fn a_press_on_an_unknown_node_falls_back_to_the_ray() {
    let mut model = DragModel::new(Probe, |_: &Probe| {
        View::new().with(ViewNode::circle("knob", 1.0).draggable(|| crate::ops::state(Probe)))
    });
    assert!(model.press(
        "gone",
        Entity::PLACEHOLDER,
        ray_at(Vec2::ZERO),
        Dir3::NEG_Z,
        DragSpace::default(),
        |_| true
    ));
    assert_eq!(model.pending_node(), Some("knob"));
    assert!(!model.press(
        "gone",
        Entity::PLACEHOLDER,
        ray_at(Vec2::new(9.0, 9.0)),
        Dir3::NEG_Z,
        DragSpace::default(),
        |_| true
    ));
}

#[test]
fn a_press_on_a_child_grabs_its_draggable_ancestor() {
    let mut model = DragModel::new(Probe, |_: &Probe| {
        View::new()
            .with(ViewNode::circle("parent", 1.0).draggable(|| crate::ops::state(Probe)))
            .with(
                ViewNode::circle("child", 1.0)
                    .with_parent("parent")
                    .with_z(1.0),
            )
    });
    assert!(model.press(
        "child",
        Entity::PLACEHOLDER,
        ray_at(Vec2::ZERO),
        Dir3::NEG_Z,
        DragSpace::default(),
        |_| true
    ));
    assert_eq!(model.pending_node(), Some("parent"));
}

#[test]
fn a_press_only_picks_nodes_on_the_layers_the_camera_shows() {
    fn press(model: &mut DragModel<Probe>, visible: fn(usize) -> bool) -> bool {
        model.press(
            "gone",
            Entity::PLACEHOLDER,
            ray_at(Vec2::ZERO),
            Dir3::NEG_Z,
            DragSpace::default(),
            visible,
        )
    }
    let mut model = DragModel::new(Probe, |_: &Probe| {
        View::new()
            .with(ViewNode::circle("scene", 1.0).draggable(|| crate::ops::state(Probe)))
            .with(
                ViewNode::circle("hud", 1.0)
                    .on_layer(2)
                    .with_z(1.0)
                    .draggable(|| crate::ops::state(Probe)),
            )
    });
    // The HUD node is nearer to both cameras, but only its own camera can pick it.
    assert!(press(&mut model, |layer| layer == 2));
    assert_eq!(model.pending_node(), Some("hud"));
    assert!(press(&mut model, |layer| layer == 0));
    assert_eq!(model.pending_node(), Some("scene"));
    assert!(!press(&mut model, |layer| layer == 5));
}

#[test]
fn headless_drag_previews_commits_and_emits_lifecycle_events() {
    let mut model = model();
    model.set_transition_duration(0.0);
    assert_eq!(model.preview_drop_state(), None);
    assert_eq!(model.drain_events(), Vec::new());

    assert!(model.begin_drag("knob", Vec3::new(-50.0, 0.0, 0.0)));
    assert!(model.is_dragging());
    assert_eq!(model.dragged_node(), Some("knob"));
    assert_eq!(model.drag_camera(), None);
    assert_eq!(model.preview_drop_state(), Some(&Switch::Off));

    assert!(model.update_drag(Vec3::new(30.0, 0.0, 0.0)));
    assert_eq!(model.preview_drop_state(), Some(&Switch::On));
    assert_eq!(*model.state(), Switch::Off);

    let committed = model.commit_drag();
    assert_eq!(committed, Some((Switch::Off, Switch::On)));
    assert!(!model.is_dragging());
    assert_eq!(model.preview_drop_state(), None);
    assert_eq!(*model.state(), Switch::On);

    assert_eq!(
        model.drain_events(),
        vec![
            DragLifecycleEvent::started(NodeId::from("knob"), Switch::Off),
            DragLifecycleEvent::committed(NodeId::from("knob"), Switch::Off, Switch::On, false),
        ]
    );
    assert_eq!(model.drain_events(), Vec::new());
}

#[test]
fn cancel_drag_rolls_back_across_chains_and_emits_cancelled() {
    let mut model = DragModel::new(Walker(0), |walker| walker_view(*walker));
    assert!(!model.cancel_drag());
    assert_eq!(model.drain_events(), Vec::new());

    assert!(model.begin_drag("walker", Vec3::ZERO));
    assert!(model.update_drag(Vec3::new(240.0, 0.0, 0.0)));
    assert_eq!(*model.state(), Walker(2));
    assert!(model.is_transitioning());

    assert!(model.cancel_drag());
    assert!(!model.is_dragging());
    assert!(!model.is_transitioning());
    assert_eq!(model.preview_drop_state(), None);
    assert_eq!(*model.state(), Walker(0));
    assert!(
        model
            .view()
            .world_position("walker")
            .unwrap()
            .distance(Vec3::ZERO)
            < 1e-4
    );
    assert_eq!(
        model.drain_events(),
        vec![
            DragLifecycleEvent::started(NodeId::from("walker"), Walker(0)),
            DragLifecycleEvent::cancelled(NodeId::from("walker"), Walker(0)),
        ]
    );
}

#[test]
fn committed_chained_drag_reports_gesture_start_state_and_chained_flag() {
    let mut model = DragModel::new(Walker(0), |walker| walker_view(*walker));
    assert!(model.begin_drag("walker", Vec3::ZERO));
    assert!(model.update_drag(Vec3::new(240.0, 0.0, 0.0)));
    assert_eq!(*model.state(), Walker(2));

    let committed = model.commit_drag();
    assert_eq!(committed, Some((Walker(0), Walker(2))));
    assert_eq!(
        model.drain_events(),
        vec![
            DragLifecycleEvent::started(NodeId::from("walker"), Walker(0)),
            DragLifecycleEvent::committed(NodeId::from("walker"), Walker(0), Walker(2), true),
        ]
    );
}

#[test]
fn set_state_cancels_active_drag_with_gesture_start_state() {
    let mut model = DragModel::new(Walker(0), |walker| walker_view(*walker));
    // Idle set_state emits no lifecycle events.
    model.set_state(Walker(1));
    assert_eq!(model.drain_events(), Vec::new());

    // Active (and chained) drag interrupted by set_state emits Cancelled with pre-gesture state.
    assert!(model.begin_drag("walker", Vec3::new(100.0, 0.0, 0.0)));
    assert!(model.update_drag(Vec3::new(290.0, 0.0, 0.0)));
    assert_eq!(*model.state(), Walker(3));

    model.set_state(Walker(0));
    assert!(!model.is_dragging());
    assert_eq!(*model.state(), Walker(0));
    assert_eq!(
        model.drain_events(),
        vec![
            DragLifecycleEvent::started(NodeId::from("walker"), Walker(1)),
            DragLifecycleEvent::cancelled(NodeId::from("walker"), Walker(1)),
        ]
    );
}

#[test]
fn tap_emits_started_and_committed_events() {
    let mut model = model();
    model.set_transition_duration(0.0);
    assert!(press_at(&mut model, "knob", Vec2::new(-50.0, 0.0)));
    assert!(model.tap(ray_at(Vec2::new(-50.0, 0.0))));
    assert_eq!(
        model.drain_events(),
        vec![
            DragLifecycleEvent::started(NodeId::from("knob"), Switch::Off),
            DragLifecycleEvent::committed(NodeId::from("knob"), Switch::Off, Switch::Off, false),
        ]
    );
}

#[test]
fn headless_screen_space_and_default_space_resolution() {
    let home = Vec3::new(0.0, 0.0, 3.0);
    let mut model = probe_model(DragSpace::screen(), home);
    assert!(model.begin_drag("knob", home));
    assert!(model.update_drag(Vec3::new(1.0, 2.0, 99.0)));
    let knob = model.view().world_position("knob").unwrap();
    assert!(knob.distance(Vec3::new(1.0, 2.0, 3.0)) < 1e-3, "{knob}");
    assert_eq!(model.commit_drag(), Some((Probe, Probe)));

    let mut default_space_model = DragModel::new(Probe, |_: &Probe| {
        View::new().with(ViewNode::circle("knob", 1.0).draggable(|| {
            crate::ops::custom(|context| {
                let context = context.clone();
                Box::new(move |pointer| {
                    let mut view = context.render(&Probe);
                    view.set_world_transform(
                        "knob",
                        Transform::from_translation(pointer.point),
                    );
                    Frame::new(view, Probe, 0.0)
                })
            })
        }))
    });
    assert!(default_space_model.begin_drag_in(
        "knob",
        Vec3::new(0.0, 0.0, 2.0),
        DragSpace::world_plane(2.0),
    ));
    assert!(default_space_model.update_drag(Vec3::new(3.0, 1.0, 99.0)));
    let knob = default_space_model.view().world_position("knob").unwrap();
    assert!(knob.distance(Vec3::new(3.0, 1.0, 2.0)) < 1e-4, "{knob}");
}

#[test]
fn begin_drag_walks_draggable_ancestor() {
    let mut model = DragModel::new(Probe, |_: &Probe| {
        View::new()
            .with(ViewNode::circle("parent", 1.0).draggable(|| crate::ops::state(Probe)))
            .with(ViewNode::circle("child", 1.0).with_parent("parent"))
    });
    assert!(model.begin_drag("child", Vec3::ZERO));
    assert_eq!(model.dragged_node(), Some("parent"));
    assert_eq!(
        model.drain_events(),
        vec![DragLifecycleEvent::started(NodeId::from("parent"), Probe)]
    );
}

#[test]
fn non_finite_inputs_are_rejected_without_mutating_state() {
    let mut model = model();
    model.set_transition_duration(0.0);
    let bad_points = [
        Vec3::new(f32::NAN, 0.0, 0.0),
        Vec3::new(0.0, f32::INFINITY, 0.0),
        Vec3::new(0.0, 0.0, f32::NEG_INFINITY),
    ];
    for bad in bad_points {
        assert!(!model.begin_drag("knob", bad));
        assert!(!model.begin_drag_in("knob", bad, DragSpace::default()));
        assert!(!model.is_dragging());
        assert_eq!(model.drain_events(), Vec::new());
    }

    assert!(model.begin_drag("knob", Vec3::new(-50.0, 0.0, 0.0)));
    assert!(model.update_drag(Vec3::new(30.0, 0.0, 0.0)));
    let pos_before = model.view().world_position("knob").unwrap();
    let preview_before = *model.preview_drop_state().unwrap();

    for bad in bad_points {
        assert!(!model.update_drag(bad));
        assert_eq!(model.view().world_position("knob").unwrap(), pos_before);
        assert_eq!(model.preview_drop_state(), Some(&preview_before));
    }
}

#[test]
fn begin_drag_while_dragging_and_idle_operations_are_noops() {
    let mut model = model();
    assert!(!model.update_drag(Vec3::ZERO));
    assert_eq!(model.commit_drag(), None);
    assert!(!model.cancel_drag());
    assert!(!model.begin_drag("missing", Vec3::ZERO));
    assert_eq!(model.drain_events(), Vec::new());

    assert!(model.begin_drag("knob", Vec3::new(-50.0, 0.0, 0.0)));
    assert!(!model.begin_drag("knob", Vec3::new(50.0, 0.0, 0.0)));
    assert_eq!(model.drain_events().len(), 1);
}

#[test]
fn headless_and_picking_paths_produce_identical_results() {
    let mut picking = DragModel::new(Walker(0), |walker| walker_view(*walker));
    let mut headless = DragModel::new(Walker(0), |walker| walker_view(*walker));
    picking.set_transition_duration(0.0);
    headless.set_transition_duration(0.0);

    let points = [
        Vec2::new(40.0, 0.0),
        Vec2::new(140.0, 0.0),
        Vec2::new(240.0, 0.0),
        Vec2::new(190.0, 0.0),
    ];

    assert!(press_at(&mut picking, "walker", Vec2::ZERO));
    assert!(picking.start_drag().is_some());
    assert!(headless.begin_drag("walker", Vec3::ZERO));

    for point in points {
        picking.drive(ray_at(point));
        assert!(headless.update_drag(point.extend(0.0)));
        assert_eq!(picking.state(), headless.state());
        assert_eq!(picking.preview_drop_state(), headless.preview_drop_state());
        assert!(
            picking
                .view()
                .world_position("walker")
                .unwrap()
                .distance(headless.view().world_position("walker").unwrap())
                < 1e-4
        );
    }

    picking.drop_drag();
    let committed = headless.commit_drag();
    assert_eq!(committed, Some((Walker(0), *picking.state())));
    assert_eq!(picking.state(), headless.state());
    assert_eq!(picking.drain_events(), headless.drain_events());
}

mod proptest_oracle {
    use proptest::prelude::*;

    use super::*;

    /// View with a draggable chaining walker, a child that resolves to the walker ancestor,
    /// and an unattached non-draggable bystander.
    fn oracle_view(walker: Walker) -> View<Walker> {
        let step = move |delta: i32| Walker((walker.0 + delta).clamp(0, 3));
        View::new()
            .with(
                ViewNode::circle("walker", 10.0)
                    .at_xy(Vec2::new(walker.0 as f32 * 100.0, 0.0))
                    .draggable(move || {
                        closest_states([step(-1), step(0), step(1)])
                            .with_chaining()
                            .with_drop_transition(0.0)
                    }),
            )
            .with(ViewNode::circle("child", 5.0).with_parent("walker"))
            .with(ViewNode::circle("bystander", 10.0).at_xy(Vec2::new(0.0, 200.0)))
    }

    #[derive(Clone, Debug)]
    enum Op {
        BeginDrag {
            node_idx: u8,
            x: f32,
            y: f32,
            non_finite: bool,
        },
        UpdateDrag {
            x: f32,
            y: f32,
            non_finite: bool,
        },
        CommitDrag,
        CancelDrag,
        SetState(i32),
        Tap {
            node_idx: u8,
            x: f32,
            y: f32,
        },
        AdvanceTransition(f32),
        DrainEvents,
    }

    fn node_name(idx: u8) -> &'static str {
        match idx % 4 {
            0 => "walker",
            1 => "child",
            2 => "bystander",
            _ => "missing",
        }
    }

    #[allow(clippy::disallowed_types)] // `prop_oneof!` expands to `std::sync::Arc` internally.
    fn op_strategy() -> impl Strategy<Value = Op> {
        prop_oneof![
            (0u8..4, -100.0f32..400.0, -50.0f32..50.0, prop::bool::weighted(0.15)).prop_map(
                |(node_idx, x, y, non_finite)| Op::BeginDrag {
                    node_idx,
                    x,
                    y,
                    non_finite,
                }
            ),
            (-100.0f32..400.0, -50.0f32..50.0, prop::bool::weighted(0.15)).prop_map(
                |(x, y, non_finite)| Op::UpdateDrag { x, y, non_finite }
            ),
            Just(Op::CommitDrag),
            Just(Op::CancelDrag),
            (0i32..=3).prop_map(Op::SetState),
            (0u8..4, -100.0f32..400.0, -50.0f32..50.0)
                .prop_map(|(node_idx, x, y)| Op::Tap { node_idx, x, y }),
            (0.0f32..0.5).prop_map(Op::AdvanceTransition),
            Just(Op::DrainEvents),
        ]
    }

    fn check_event_stream(
        bracket: &mut Option<(NodeId, Walker)>,
        events: &[DragLifecycleEvent<Walker>],
    ) -> Result<(), TestCaseError> {
        for event in events {
            match &event.kind {
                DragLifecycleKind::Started => {
                    prop_assert!(
                        bracket.is_none(),
                        "I1 violated: duplicate Started while bracket open: {bracket:?}"
                    );
                    *bracket = Some((event.node.clone(), event.before));
                }
                DragLifecycleKind::Committed { .. } => {
                    let open = bracket.take();
                    prop_assert_eq!(
                        open,
                        Some((event.node.clone(), event.before)),
                        "I1/I2 violated: Committed did not match Started"
                    );
                }
                DragLifecycleKind::Cancelled => {
                    let open = bracket.take();
                    prop_assert_eq!(
                        open,
                        Some((event.node.clone(), event.before)),
                        "I1/I2 violated: Cancelled did not match Started"
                    );
                }
            }
        }
        Ok(())
    }

    proptest! {
        #[test]
        fn state_machine_preserves_invariants_i1_through_i6(
            ops in prop::collection::vec(op_strategy(), 1..80)
        ) {
            let mut model = DragModel::new(Walker(0), |walker| oracle_view(*walker));
            let mut dragging = false;
            let mut start_node: Option<NodeId> = None;
            let mut gesture_start_state: Option<Walker> = None;
            let mut bracket: Option<(NodeId, Walker)> = None;

            for op in ops {
                match op {
                    Op::BeginDrag { node_idx, x, y, non_finite } => {
                        let name = node_name(node_idx);
                        let point = if non_finite {
                            Vec3::new(f32::NAN, y, 0.0)
                        } else {
                            Vec3::new(x, y, 0.0)
                        };
                        let state_before = *model.state();
                        let preview_before = model.preview_drop_state().copied();
                        let ok = model.begin_drag(name, point);
                        let expect_ok = !dragging && !non_finite && matches!(name, "walker" | "child");
                        prop_assert_eq!(ok, expect_ok);
                        if ok {
                            dragging = true;
                            start_node = Some(NodeId::from("walker"));
                            gesture_start_state = Some(state_before);
                            prop_assert_eq!(model.dragged_node(), Some("walker"));
                        } else {
                            prop_assert_eq!(*model.state(), state_before);
                            prop_assert_eq!(model.preview_drop_state().copied(), preview_before);
                        }
                    }
                    Op::UpdateDrag { x, y, non_finite } => {
                        let point = if non_finite {
                            Vec3::new(x, f32::INFINITY, 0.0)
                        } else {
                            Vec3::new(x, y, 0.0)
                        };
                        let state_before = *model.state();
                        let preview_before = model.preview_drop_state().copied();
                        let ok = model.update_drag(point);
                        prop_assert_eq!(ok, dragging && !non_finite);
                        if !ok {
                            prop_assert_eq!(*model.state(), state_before);
                            prop_assert_eq!(model.preview_drop_state().copied(), preview_before);
                        }
                    }
                    Op::CommitDrag => {
                        let res = model.commit_drag();
                        if dragging {
                            let (before, after) = res.expect("commit while dragging returns Some");
                            prop_assert_eq!(Some(before), gesture_start_state);
                            prop_assert_eq!(after, *model.state());
                            dragging = false;
                            start_node = None;
                            gesture_start_state = None;
                        } else {
                            prop_assert_eq!(res, None);
                        }
                    }
                    Op::CancelDrag => {
                        let ok = model.cancel_drag();
                        prop_assert_eq!(ok, dragging);
                        if ok {
                            let expected = gesture_start_state.take().unwrap();
                            prop_assert_eq!(*model.state(), expected);
                            prop_assert!(!model.is_transitioning());
                            let pos = model.view().world_position("walker").unwrap();
                            prop_assert!((pos.x - expected.0 as f32 * 100.0).abs() < 1e-4);
                            dragging = false;
                            start_node = None;
                        }
                    }
                    Op::SetState(v) => {
                        let target = Walker(v);
                        model.set_state(target);
                        prop_assert_eq!(*model.state(), target);
                        prop_assert!(!model.is_dragging());
                        prop_assert!(!model.is_transitioning());
                        dragging = false;
                        start_node = None;
                        gesture_start_state = None;
                    }
                    Op::Tap { node_idx, x, y } => {
                        let name = node_name(node_idx);
                        let pressed = press_at(&mut model, name, Vec2::new(x, y));
                        let tapped = model.tap(ray_at(Vec2::new(x, y)));
                        if dragging {
                            prop_assert!(!pressed);
                            prop_assert!(!tapped);
                        } else {
                            prop_assert_eq!(tapped, pressed);
                        }
                    }
                    Op::AdvanceTransition(dt) => {
                        model.advance_transition(dt);
                    }
                    Op::DrainEvents => {
                        let events = model.drain_events();
                        check_event_stream(&mut bracket, &events)?;
                        prop_assert_eq!(bracket.is_some(), dragging);
                        if let Some((ref n, s)) = bracket {
                            prop_assert_eq!(Some(n.clone()), start_node.clone());
                            prop_assert_eq!(Some(s), gesture_start_state);
                        }
                    }
                }

                // I6: preview_drop_state matches is_dragging at every step.
                prop_assert_eq!(model.is_dragging(), dragging);
                prop_assert_eq!(model.preview_drop_state().is_some(), dragging);
            }

            // Final drain checks global I1/I2 consistency for any undrained events.
            let tail = model.drain_events();
            check_event_stream(&mut bracket, &tail)?;
            prop_assert_eq!(bracket.is_some(), dragging);
        }

        #[test]
        fn headless_matches_picking_over_random_drag_paths(
            start_cell in 0i32..=3,
            xs in prop::collection::vec(-50.0f32..350.0, 1..20),
        ) {
            let start = Walker(start_cell);
            let start_pos = Vec2::new(start_cell as f32 * 100.0, 0.0);
            let mut picking = DragModel::new(start, |walker| oracle_view(*walker));
            let mut headless = DragModel::new(start, |walker| oracle_view(*walker));
            picking.set_transition_duration(0.0);
            headless.set_transition_duration(0.0);

            prop_assert!(press_at(&mut picking, "walker", start_pos));
            prop_assert!(picking.start_drag().is_some());
            prop_assert!(headless.begin_drag("walker", start_pos.extend(0.0)));

            for x in xs {
                let pt = Vec2::new(x, 0.0);
                picking.drive(ray_at(pt));
                prop_assert!(headless.update_drag(pt.extend(0.0)));
                prop_assert_eq!(picking.state(), headless.state());
                prop_assert_eq!(picking.preview_drop_state(), headless.preview_drop_state());
            }

            picking.drop_drag();
            let committed = headless.commit_drag();
            prop_assert_eq!(committed, Some((start, *picking.state())));
            prop_assert_eq!(picking.state(), headless.state());
            prop_assert_eq!(picking.drain_events(), headless.drain_events());
        }
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    struct DualState {
        cell: i32,
        bg: i32,
    }

    fn dual_view(state: DualState) -> View<DualState> {
        let step = move |delta: i32| DualState {
            cell: (state.cell + delta).clamp(0, 3),
            bg: state.bg,
        };
        View::new()
            .with(
                ViewNode::circle("walker", 10.0)
                    .at_xy(Vec2::new(state.cell as f32 * 100.0, 0.0))
                    .with_click_lock(state.bg % 2 != 0)
                    .draggable(move || {
                        closest_states([step(-1), step(0), step(1)])
                            .with_chaining()
                            .with_drop_transition(0.0)
                    }),
            )
            .with(ViewNode::circle("bg-marker", 5.0).at_xy(Vec2::new(0.0, state.bg as f32)))
    }

    #[derive(Clone, Debug)]
    enum ExtendedOp {
        Begin(f32),
        Move(f32),
        Commit,
        Cancel,
        PatchBg(i32),
        Set(i32, i32),
        TapAt(f32),
        Advance(f32),
        ClearCapture,
    }

    #[allow(clippy::disallowed_types)] // `prop_oneof!` expands to `std::sync::Arc` internally.
    fn extended_op_strategy() -> impl Strategy<Value = ExtendedOp> {
        prop_oneof![
            (-50.0f32..350.0).prop_map(ExtendedOp::Begin),
            (-50.0f32..350.0).prop_map(ExtendedOp::Move),
            Just(ExtendedOp::Commit),
            Just(ExtendedOp::Cancel),
            (-20i32..20).prop_map(ExtendedOp::PatchBg),
            (0i32..=3, -20i32..20).prop_map(|(c, b)| ExtendedOp::Set(c, b)),
            (-50.0f32..350.0).prop_map(ExtendedOp::TapAt),
            (0.0f32..0.5).prop_map(ExtendedOp::Advance),
            Just(ExtendedOp::ClearCapture),
        ]
    }

    proptest! {
        #[test]
        fn patch_state_and_click_lock_preserve_invariants(
            ops in prop::collection::vec(extended_op_strategy(), 1..60)
        ) {
            let mut model = DragModel::new(DualState { cell: 0, bg: 0 }, |s| dual_view(*s));
            let mut bracket: Option<(NodeId, DualState)> = None;
            let mut expected_bg = 0;

            for op in ops {
                match op {
                    ExtendedOp::Begin(x) => {
                        let _ = model.begin_drag("walker", Vec3::new(x, 0.0, 0.0));
                    }
                    ExtendedOp::Move(x) => {
                        let _ = model.update_drag(Vec3::new(x, 0.0, 0.0));
                    }
                    ExtendedOp::Commit => {
                        if let Some((before, after)) = model.commit_drag() {
                            prop_assert_eq!(before.bg, expected_bg);
                            prop_assert_eq!(after.bg, expected_bg);
                            prop_assert!(model.captures_pointer());
                        }
                    }
                    ExtendedOp::Cancel => {
                        if model.cancel_drag() {
                            prop_assert_eq!(model.state().bg, expected_bg);
                            prop_assert!(model.captures_pointer());
                        }
                    }
                    ExtendedOp::PatchBg(new_bg) => {
                        let was_dragging = model.is_dragging();
                        let was_click_locked = model.is_click_locked();
                        expected_bg = new_bg;
                        model.patch_state(|s| s.bg = new_bg);
                        prop_assert_eq!(model.is_dragging(), was_dragging);
                        prop_assert_eq!(model.is_click_locked(), was_click_locked);
                        prop_assert_eq!(model.state().bg, expected_bg);
                        if let Some(preview) = model.preview_drop_state() {
                            prop_assert_eq!(preview.bg, expected_bg);
                        }
                        let settled_y = model.settled_view().world_position("bg-marker").unwrap().y;
                        prop_assert!((settled_y - expected_bg as f32).abs() < 1e-4);
                        if !model.is_transitioning() {
                            let marker_y = model.view().world_position("bg-marker").unwrap().y;
                            prop_assert!((marker_y - expected_bg as f32).abs() < 1e-4);
                        }
                    }
                    ExtendedOp::Set(c, b) => {
                        expected_bg = b;
                        model.set_state(DualState { cell: c, bg: b });
                        prop_assert!(!model.is_dragging());
                    }
                    ExtendedOp::TapAt(x) => {
                        if press_at(&mut model, "walker", Vec2::new(x, 0.0)) {
                            prop_assert!(model.captures_pointer());
                            prop_assert!(model.tap(ray_at(Vec2::new(x, 0.0))));
                            prop_assert!(model.captures_pointer());
                        }
                    }
                    ExtendedOp::Advance(dt) => {
                        model.advance_transition(dt);
                        if !model.is_transitioning() {
                            let marker_y = model.view().world_position("bg-marker").unwrap().y;
                            prop_assert!((marker_y - expected_bg as f32).abs() < 1e-4);
                        }
                    }
                    ExtendedOp::ClearCapture => {
                        model.clear_pointer_capture();
                        prop_assert_eq!(model.captures_pointer(), model.is_dragging());
                    }
                }

                for ev in model.drain_events() {
                    match ev.kind {
                        DragLifecycleKind::Started => {
                            prop_assert!(bracket.is_none());
                            bracket = Some((ev.node, ev.before));
                        }
                        DragLifecycleKind::Committed { after, .. } => {
                            let (open_node, open_before) = bracket.take().expect("open bracket");
                            prop_assert_eq!(ev.node, open_node);
                            prop_assert_eq!(ev.before, open_before);
                            prop_assert_eq!(after.bg, expected_bg);
                        }
                        DragLifecycleKind::Cancelled => {
                            let (open_node, open_before) = bracket.take().expect("open bracket");
                            prop_assert_eq!(ev.node, open_node);
                            prop_assert_eq!(ev.before, open_before);
                        }
                    }
                }
                // I2: FrameCapture lattice implication holds at every step.
                if model.consumed_escape() {
                    prop_assert!(model.cancelled_this_frame());
                }
                if model.cancelled_this_frame() {
                    prop_assert!(model.captures_pointer());
                }
                // Keep bracket's expected `before.bg` synced when `PatchBg` ran mid-drag.
                if let Some((_, ref mut b)) = bracket {
                    b.bg = expected_bg;
                }
                prop_assert_eq!(bracket.is_some(), model.is_dragging());
            }
        }

        #[test]
        fn frame_capture_lattice_is_monotonic_until_clear(
            ops in prop::collection::vec(0u8..4, 1..64)
        ) {
            let mut capture = FrameCapture::default();
            for op in ops {
                let prev_ptr = capture.pointer();
                let prev_cancel = capture.cancelled();
                let prev_esc = capture.escape();
                match op {
                    0 => {
                        capture.mark_pointer();
                        prop_assert!(capture.pointer());
                        prop_assert_eq!(capture.cancelled(), prev_cancel);
                        prop_assert_eq!(capture.escape(), prev_esc);
                    }
                    1 => {
                        capture.mark_cancelled();
                        prop_assert!(capture.pointer());
                        prop_assert!(capture.cancelled());
                        prop_assert_eq!(capture.escape(), prev_esc);
                    }
                    2 => {
                        capture.mark_escape_cancelled();
                        prop_assert!(capture.pointer());
                        prop_assert!(capture.cancelled());
                        prop_assert!(capture.escape());
                    }
                    _ => {
                        capture.clear();
                        prop_assert!(!capture.any());
                        prop_assert!(!capture.pointer());
                        prop_assert!(!capture.cancelled());
                        prop_assert!(!capture.escape());
                        continue;
                    }
                }
                // Monotonicity and lattice implication: escape => cancelled => pointer == any.
                prop_assert!(capture.pointer() >= prev_ptr);
                prop_assert!(capture.cancelled() >= prev_cancel);
                prop_assert!(capture.escape() >= prev_esc);
                prop_assert_eq!(capture.any(), capture.pointer());
                if capture.escape() {
                    prop_assert!(capture.cancelled());
                }
                if capture.cancelled() {
                    prop_assert!(capture.pointer());
                }
            }
        }
    }
}

#[test]
fn patch_state_preserves_active_drag_across_subsequent_moves_and_commit() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    struct Scene {
        knob_x: i32,
        hud_width: i32,
    }

    fn view(scene: Scene) -> View<Scene> {
        View::new()
            .with(
                ViewNode::circle("knob", 20.0)
                    .at_xy(Vec2::new(scene.knob_x as f32, 0.0))
                    .draggable(move || {
                        closest_states([
                            Scene {
                                knob_x: -50,
                                ..scene
                            },
                            Scene { knob_x: 50, ..scene },
                        ])
                    }),
            )
            .with(
                ViewNode::rectangle("hud", Vec2::ONE)
                    .at_xy(Vec2::new(0.0, scene.hud_width as f32)),
            )
    }

    let mut model = DragModel::new(
        Scene {
            knob_x: -50,
            hud_width: 800,
        },
        |scene| view(*scene),
    );
    model.set_transition_duration(0.0);

    // Idle patch updates shown view without emitting events.
    model.patch_state(|s| s.hud_width = 1024);
    assert_eq!(model.state().hud_width, 1024);
    assert!((model.view().world_position("hud").unwrap().y - 1024.0).abs() < 1e-4);
    assert_eq!(model.drain_events(), Vec::new());

    // Start drag and move toward +10; then patch hud_width mid-drag.
    assert!(model.begin_drag("knob", Vec3::new(-50.0, 0.0, 0.0)));
    assert!(model.update_drag(Vec3::new(10.0, 0.0, 0.0)));
    assert_eq!(
        model.preview_drop_state(),
        Some(&Scene {
            knob_x: 50,
            hud_width: 1024,
        })
    );

    model.patch_state(|s| s.hud_width = 1440);
    assert!(model.is_dragging());
    assert_eq!(model.state().hud_width, 1440);
    assert!((model.view().world_position("hud").unwrap().y - 1440.0).abs() < 1e-4);

    // Subsequent pointer move MUST NOT revert hud_width back to 1024!
    assert!(model.update_drag(Vec3::new(35.0, 0.0, 0.0)));
    assert_eq!(
        model.preview_drop_state(),
        Some(&Scene {
            knob_x: 50,
            hud_width: 1440,
        })
    );

    let committed = model.commit_drag();
    assert_eq!(
        committed,
        Some((
            Scene {
                knob_x: -50,
                hud_width: 1440,
            },
            Scene {
                knob_x: 50,
                hud_width: 1440,
            },
        ))
    );
    assert_eq!(
        model.drain_events(),
        vec![
            DragLifecycleEvent::started(
                NodeId::from("knob"),
                Scene {
                    knob_x: -50,
                    hud_width: 1024,
                },
            ),
            DragLifecycleEvent::committed(
                NodeId::from("knob"),
                Scene {
                    knob_x: -50,
                    hud_width: 1440,
                },
                Scene {
                    knob_x: 50,
                    hud_width: 1440,
                },
                false,
            ),
        ]
    );
}

#[test]
fn patch_state_survives_cancel_drag_and_drop_transitions() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    struct Pair(i32, i32);

    let mut model = DragModel::new(Pair(0, 1), |p| {
        let base = *p;
        View::new()
            .with(
                ViewNode::circle("knob", 20.0)
                    .at_xy(Vec2::new(p.0 as f32 * 50.0, 0.0))
                    .draggable(move || between([Pair(0, base.1), Pair(1, base.1)])),
            )
            .with(ViewNode::circle("bg", 5.0).at_xy(Vec2::new(0.0, p.1 as f32)))
    });

    // Patch during drag followed by cancel_drag preserves patched bg while rolling back knob.
    assert!(model.begin_drag("knob", Vec3::ZERO));
    assert!(model.update_drag(Vec3::new(40.0, 0.0, 0.0)));
    model.patch_state(|p| p.1 = 42);
    assert!(model.cancel_drag());
    assert_eq!(*model.state(), Pair(0, 42));

    // Patch during active post-drop transition retargets transition without cancelling it.
    assert!(model.begin_drag("knob", Vec3::ZERO));
    assert!(model.update_drag(Vec3::new(40.0, 0.0, 0.0)));
    assert!(model.commit_drag().is_some());
    assert!(model.is_transitioning());
    model.patch_state(|p| p.1 = 100);
    assert!(model.is_transitioning());
    model.advance_transition(1.0);
    assert!(!model.is_transitioning());
    assert!((model.view().world_position("bg").unwrap().y - 100.0).abs() < 1e-4);
}

#[test]
fn click_lock_and_captures_pointer_follow_gesture_lifecycle() {
    let mut model = model();
    model.set_transition_duration(0.0);
    assert!(!model.click_lock());
    assert!(!model.captures_pointer());

    // Idle set_state never marks captures_pointer.
    model.set_state(Switch::Off);
    assert!(!model.captures_pointer());

    // Pending press captures pointer; cancelling pending holds capture until clear_pointer_capture.
    assert!(press_at(&mut model, "knob", Vec2::new(-50.0, 0.0)));
    assert!(model.captures_pointer());
    assert!(model.cancel_pending());
    assert!(model.captures_pointer());
    model.clear_pointer_capture();
    assert!(!model.captures_pointer());

    // Enable click_lock: press + tap promotes to click-locked drag instead of dropping!
    model.set_click_lock(true);
    assert!(model.click_lock());
    assert!(press_at(&mut model, "knob", Vec2::new(-50.0, 0.0)));
    assert!(model.tap(ray_at(Vec2::new(-50.0, 0.0))));
    assert!(model.is_dragging());
    assert!(model.is_click_locked());
    assert!(model.captures_pointer());
    assert_eq!(
        model.drain_events(),
        vec![DragLifecycleEvent::started(
            NodeId::from("knob"),
            Switch::Off,
        )]
    );

    // Unheld pointer movement updates preview; drop_drag commits and holds capture for release frame.
    model.drive(ray_at(Vec2::new(40.0, 0.0)));
    assert_eq!(model.preview_drop_state(), Some(&Switch::On));
    model.drop_drag();
    assert!(!model.is_dragging());
    assert!(!model.is_click_locked());
    assert!(model.captures_pointer());
    assert_eq!(*model.state(), Switch::On);
    assert_eq!(
        model.drain_events(),
        vec![DragLifecycleEvent::committed(
            NodeId::from("knob"),
            Switch::Off,
            Switch::On,
            false,
        )]
    );

    model.clear_pointer_capture();
    assert!(!model.captures_pointer());
}

#[test]
fn set_active_space_switches_plane_axis_plane_smoothly_without_jumping() {
    use crate::ops::across_plane;

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Pos(Vec3);

    let view = |pos: &Pos| {
        View::new().with(
            ViewNode::rectangle("box", Vec2::ONE)
                .at(pos.0)
                .in_space(DragSpace::world_plane(0.0))
                .draggable(|| across_plane(|p: &Pos, delta| Pos(p.0 + delta)).into()),
        )
    };

    let mut model = DragModel::new(Pos(Vec3::ZERO), view);
    model.set_transition_duration(0.0);

    // Idle set_active_space fails without mutating.
    assert_eq!(model.active_space(), None);
    assert!(!model.set_active_space(DragSpace::axis(Vec3::ZERO, Dir3::X)));

    // Start drag with an off-center grab offset of (0.25, 0.5, 0).
    assert!(model.begin_drag("box", Vec3::new(0.25, 0.5, 0.0)));
    assert_eq!(model.active_space(), Some(DragSpace::world_plane(0.0)));

    // Screen space is rejected without mutating active space.
    assert!(!model.set_active_space(DragSpace::Screen));
    assert_eq!(model.active_space(), Some(DragSpace::world_plane(0.0)));

    // Drag in plane to pointer (3.25, 2.5, 0) -> node lands at (3.0, 2.0, 0).
    model.drive(Ray3d::new(Vec3::new(3.25, 2.5, 10.0), Dir3::NEG_Z));
    let before_lock = model.view().world_position("box").unwrap();
    assert!(before_lock.distance(Vec3::new(3.0, 2.0, 0.0)) < 1e-4, "{before_lock}");

    // Lock to X axis mid-drag: must stay at (3.0, 2.0, 0) with zero jump.
    let x_axis = DragSpace::axis(Vec3::ZERO, Dir3::X);
    assert!(model.set_active_space(x_axis.clone()));
    assert_eq!(model.active_space(), Some(x_axis));
    assert!(model.is_dragging());
    let at_lock = model.view().world_position("box").unwrap();
    assert!(at_lock.distance(before_lock) < 1e-4, "jumped from {before_lock} to {at_lock}");

    // Move pointer diagonally to (6.25, 9.0, 0): locked axis slides purely along X to (6.0, 2.0, 0).
    model.drive(Ray3d::new(Vec3::new(6.25, 9.0, 10.0), Dir3::NEG_Z));
    let along_axis = model.view().world_position("box").unwrap();
    assert!(along_axis.distance(Vec3::new(6.0, 2.0, 0.0)) < 1e-4, "{along_axis}");

    // Release back to XY plane: must stay at (6.0, 2.0, 0) with zero jump.
    assert!(model.set_active_space(DragSpace::world_plane(0.0)));
    let after_unlock = model.view().world_position("box").unwrap();
    assert!(
        after_unlock.distance(along_axis) < 1e-4,
        "jumped from {along_axis} to {after_unlock}"
    );

    // Next plane move by (+1, -1) from (6.25, 9.0) -> (7.25, 8.0) moves node to (7.0, 1.0, 0).
    model.drive(Ray3d::new(Vec3::new(7.25, 8.0, 10.0), Dir3::NEG_Z));
    let resumed = model.view().world_position("box").unwrap();
    assert!(resumed.distance(Vec3::new(7.0, 1.0, 0.0)) < 1e-4, "{resumed}");

    let (before, after) = model.commit_drag().expect("commit after space switches");
    assert_eq!(before, Pos(Vec3::ZERO));
    assert!(after.0.distance(Vec3::new(7.0, 1.0, 0.0)) < 1e-4);
}
