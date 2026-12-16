//! Turns picking events into drags.

use std::marker::PhantomData;

use bevy::camera::visibility::RenderLayers;
use bevy::picking::events::{
    PointerClick, PointerDrag, PointerDragEnd, PointerDragStart, PointerPress,
};
use bevy::picking::hover::HoverMap;
use bevy::picking::pointer::{PointerAction, PointerButton, PointerId, PointerInput};
use bevy::prelude::*;

use crate::model::DragModel;
use crate::plugin::{DraggableActive, is_plugin_active};
use crate::render::DragNode;
use crate::space::DragSpace;

/// Per-model input state for click-lock pointer tracking, drop-click suppression, and `Escape`
/// cancellation.
#[derive(Resource)]
pub(crate) struct DragInputState<S: 'static> {
    pub(crate) escape_cancel: bool,
    /// Pointer whose press committed a click-locked drag; `on_press` and `on_click` ignore it
    /// until its matching `Release(Primary)`.
    pub(crate) suppressed_pointer: Option<PointerId>,
    /// Pointer that owns the current pending press or click-locked drag, if any.
    pub(crate) active_pointer: Option<PointerId>,
    marker: PhantomData<fn() -> S>,
}

impl<S: 'static> DragInputState<S> {
    pub(crate) fn new(escape_cancel: bool) -> Self {
        Self {
            escape_cancel,
            suppressed_pointer: None,
            active_pointer: None,
            marker: PhantomData,
        }
    }
}

/// The space that drags happen in when a node does not choose one with
/// [`ViewNode::draggable_in`](crate::ViewNode::draggable_in): the XY plane at depth `z`.
///
/// Drag specs work with positions in that plane. For 2D-style scenes the default of `z = 0` is
/// what you want; scenes with a perspective camera can move the plane to the depth of the
/// objects being dragged.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct DragPlane {
    /// The depth of the plane.
    pub z: f32,
}

impl DragPlane {
    /// The drag space of the plane.
    #[must_use]
    pub fn space(self) -> DragSpace {
        DragSpace::world_plane(self.z)
    }
}

/// The ray from `camera` through a pointer position in window coordinates.
fn pointer_ray(
    cameras: &Query<(&Camera, &GlobalTransform)>,
    camera: Entity,
    position: Vec2,
) -> Option<Ray3d> {
    let (camera, transform) = cameras.get(camera).ok()?;
    camera.viewport_to_world(transform, position).ok()
}

/// Entities that may be clicked to drop an active click-locked drag: managed nodes of `S` and
/// the background `Window` hit emitted over empty space.
type DropTargetFilter<S> = Or<(With<DragNode<S>>, With<Window>)>;

/// Drives an active click-locked session from raw [`PointerInput`] messages after
/// `generate_hovermap` and before `pointer_events`, so moving over empty space works while
/// clicking a pickable non-[`DragNode<S>`] entity (such as an overlay button or UI widget) does
/// not drop the drag onto the scene behind it.
pub(crate) fn drive_click_lock<S: Clone + Send + Sync + 'static>(
    mut events: MessageReader<PointerInput>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    drop_targets: Query<(), DropTargetFilter<S>>,
    hover_map: Option<Res<HoverMap>>,
    mut input_state: ResMut<DragInputState<S>>,
    mut model: ResMut<DragModel<S>>,
) {
    for event in events.read() {
        if input_state.suppressed_pointer == Some(event.pointer_id) {
            continue;
        }
        if !model.is_click_locked() {
            continue;
        }
        if input_state
            .active_pointer
            .is_some_and(|active| active != event.pointer_id)
        {
            continue;
        }
        match event.action {
            PointerAction::Move { .. } => {
                if let Some(camera) = model.drag_camera()
                    && let Some(ray) = pointer_ray(&cameras, camera, event.location.position)
                {
                    model.drive(ray);
                }
            }
            PointerAction::Press(PointerButton::Primary) => {
                // Clicking an external pickable target (neither a `DragNode<S>` nor the background
                // `Window` hit emitted over empty space) must not drop through onto the scene
                // behind it; clicking empty space or any `DragNode<S>` drops normally.
                let hit_external = hover_map
                    .as_ref()
                    .and_then(|map| map.get(&event.pointer_id))
                    .is_some_and(|hits| hits.keys().any(|entity| drop_targets.get(*entity).is_err()));
                if hit_external {
                    continue;
                }
                if let Some(camera) = model.drag_camera()
                    && let Some(ray) = pointer_ray(&cameras, camera, event.location.position)
                {
                    model.drive(ray);
                }
                model.drop_drag();
                input_state.active_pointer = None;
                input_state.suppressed_pointer = Some(event.pointer_id);
            }
            PointerAction::Cancel => {
                model.cancel_drag();
                input_state.active_pointer = None;
            }
            _ => {}
        }
    }
}

/// Runs in `PreUpdate` after `PickingSystems::Hover` to clear drop-click suppression on button
/// release, clean up any pending press that was released off-entity, and handle `Escape`
/// cancellation.
pub(crate) fn finish_pointer_input<S: Clone + Send + Sync + 'static>(
    mut events: MessageReader<PointerInput>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut input_state: ResMut<DragInputState<S>>,
    mut model: ResMut<DragModel<S>>,
) {
    for event in events.read() {
        if input_state.suppressed_pointer == Some(event.pointer_id)
            && matches!(
                event.action,
                PointerAction::Release(PointerButton::Primary) | PointerAction::Cancel
            )
        {
            input_state.suppressed_pointer = None;
        }
        if input_state.active_pointer == Some(event.pointer_id)
            && matches!(
                event.action,
                PointerAction::Release(PointerButton::Primary) | PointerAction::Cancel
            )
            && !model.is_click_locked()
        {
            model.cancel_pending();
            input_state.active_pointer = None;
        }
    }
    if input_state.escape_cancel
        && model.is_dragging()
        && keys
            .as_ref()
            .is_some_and(|keys| keys.just_pressed(KeyCode::Escape))
    {
        model.cancel_drag_from_escape();
        input_state.active_pointer = None;
    }
}

/// Cancels any active or pending drag when [`DraggableActive<S>`] is paused so paused plugins
/// never leave stale pointer capture or sessions behind.
pub(crate) fn deactivate_if_inactive<S: Clone + Send + Sync + 'static>(
    mut input_state: ResMut<DragInputState<S>>,
    mut model: ResMut<DragModel<S>>,
) {
    if model.is_dragging() {
        model.cancel_drag();
    }
    if model.pending_node().is_some() {
        model.cancel_pending();
    }
    if input_state.active_pointer.is_some() {
        input_state.active_pointer = None;
    }
    if input_state.suppressed_pointer.is_some() {
        input_state.suppressed_pointer = None;
    }
}

/// Clears the per-frame pointer capture flag at the end of the frame without waking change
/// detection on `DragModel<S>`.
pub(crate) fn clear_frame_capture<S: Clone + Send + Sync + 'static>(
    model: Option<ResMut<DragModel<S>>>,
) {
    if let Some(mut model) = model
        && model.has_frame_capture()
    {
        model.bypass_change_detection().clear_pointer_capture();
    }
}

/// Remembers a press on a draggable node.
pub(crate) fn on_press<S: Clone + Send + Sync + 'static>(
    mut press: On<PointerPress>,
    active: Option<Res<DraggableActive<S>>>,
    nodes: Query<&DragNode<S>>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    camera_layers: Query<&RenderLayers, With<Camera>>,
    plane: Res<DragPlane>,
    mut input_state: ResMut<DragInputState<S>>,
    mut model: ResMut<DragModel<S>>,
) {
    if !is_plugin_active(active) {
        return;
    }
    if press.button != PointerButton::Primary {
        return;
    }
    if input_state.suppressed_pointer == Some(press.pointer.id) {
        press.propagate(false);
        return;
    }
    let Ok(node) = nodes.get(press.entity) else {
        return;
    };
    let camera = press.hit.camera;
    let Some(ray) = pointer_ray(&cameras, camera, press.pointer.position) else {
        return;
    };
    let Ok((_, transform)) = cameras.get(camera) else {
        return;
    };
    // A camera without `RenderLayers` shows layer 0 only.
    let layers = camera_layers.get(camera).cloned().unwrap_or_default();
    let visible = |layer| layers.intersects(&RenderLayers::layer(layer));
    if model.press(
        &node.id,
        camera,
        ray,
        transform.forward(),
        plane.space(),
        visible,
    ) {
        input_state.active_pointer = Some(press.pointer.id);
        press.propagate(false);
    }
}

/// Applies the press of a node that was released without any movement, so that a click works
/// like a drag that does not move (or enters click-lock mode when configured). A press that
/// turned into a drag has no pending press left.
pub(crate) fn on_click<S: Clone + Send + Sync + 'static>(
    mut click: On<PointerClick>,
    active: Option<Res<DraggableActive<S>>>,
    nodes: Query<&DragNode<S>>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    mut input_state: ResMut<DragInputState<S>>,
    mut model: ResMut<DragModel<S>>,
) {
    if !is_plugin_active(active) {
        return;
    }
    if click.button != PointerButton::Primary {
        return;
    }
    if input_state.suppressed_pointer == Some(click.pointer.id) {
        click.propagate(false);
        return;
    }
    if nodes.get(click.entity).is_err() {
        return;
    }
    let Some(ray) = pointer_ray(&cameras, click.hit.camera, click.pointer.position) else {
        return;
    };
    if model.tap(ray) {
        if !model.is_click_locked() {
            input_state.active_pointer = None;
        }
        click.propagate(false);
    }
}

/// Starts the drag once the pointer moves after a press.
pub(crate) fn on_drag_start<S: Clone + Send + Sync + 'static>(
    mut start: On<PointerDragStart>,
    active: Option<Res<DraggableActive<S>>>,
    nodes: Query<&DragNode<S>>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    mut model: ResMut<DragModel<S>>,
) {
    if !is_plugin_active(active) {
        return;
    }
    let Ok(node) = nodes.get(start.entity) else {
        return;
    };
    if model.pending_node() != Some(node.id.as_ref()) {
        return;
    }
    let Some(camera) = model.start_drag() else {
        return;
    };
    start.propagate(false);
    if let Some(ray) = pointer_ray(&cameras, camera, start.pointer.position) {
        model.drive(ray);
    }
}

/// Updates the preview while the pointer moves.
pub(crate) fn on_drag<S: Clone + Send + Sync + 'static>(
    mut drag: On<PointerDrag>,
    active: Option<Res<DraggableActive<S>>>,
    nodes: Query<&DragNode<S>>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    mut model: ResMut<DragModel<S>>,
) {
    if !is_plugin_active(active) {
        return;
    }
    let Ok(node) = nodes.get(drag.entity) else {
        return;
    };
    if model.dragged_node() != Some(node.id.as_ref()) {
        return;
    }
    drag.propagate(false);
    let Some(camera) = model.drag_camera() else {
        return;
    };
    if let Some(ray) = pointer_ray(&cameras, camera, drag.pointer.position) {
        model.drive(ray);
    }
}

/// Drops the dragged node on release.
pub(crate) fn on_drag_end<S: Clone + Send + Sync + 'static>(
    mut end: On<PointerDragEnd>,
    active: Option<Res<DraggableActive<S>>>,
    nodes: Query<&DragNode<S>>,
    mut input_state: ResMut<DragInputState<S>>,
    mut model: ResMut<DragModel<S>>,
) {
    if !is_plugin_active(active) {
        return;
    }
    let Ok(node) = nodes.get(end.entity) else {
        return;
    };
    if model.dragged_node() != Some(node.id.as_ref()) {
        return;
    }
    end.propagate(false);
    input_state.active_pointer = None;
    model.drop_drag();
}

#[cfg(all(test, feature = "gradmesh"))]
mod tests {
    use std::time::Duration;

    use bevy::camera::RenderTarget;
    use bevy::log::LogPlugin;
    use bevy::picking::pointer::Location;
    use bevy::render::RenderPlugin;
    use bevy::render::settings::{RenderCreation, WgpuSettings};
    use bevy::time::TimeUpdateStrategy;
    use bevy::window::{PrimaryWindow, WindowRef};
    use bevy::winit::WinitPlugin;

    use super::*;
    use crate::DraggablePlugin;
    use crate::geometry::Geometry;
    use crate::model::DragLifecycleEvent;
    use crate::ops::between;
    use crate::view::{NodeId, View, ViewNode};

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Switch {
        Off,
        On,
    }

    #[derive(Resource, Default)]
    #[allow(clippy::struct_excessive_bools)]
    struct SawCaptureInUpdate {
        captures: bool,
        cancelled: bool,
        consumed_escape: bool,
        model_changed: bool,
    }

    fn observe_capture_in_update(
        model: Res<DragModel<Switch>>,
        mut saw: ResMut<SawCaptureInUpdate>,
    ) {
        saw.captures = model.captures_pointer();
        saw.cancelled = model.cancelled_this_frame();
        saw.consumed_escape = model.consumed_escape();
        saw.model_changed = model.is_changed();
    }

    fn headless_drag_app(click_lock: bool, use_proxy: bool) -> App {
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(RenderPlugin {
                    render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
                        backends: None,
                        ..default()
                    })),
                    ..default()
                })
                .disable::<WinitPlugin>()
                .disable::<LogPlugin>(),
        )
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            16,
        )))
        .init_resource::<SawCaptureInUpdate>()
        .add_plugins(
            DraggablePlugin::new(Switch::Off, move |state| {
                let x = match state {
                    Switch::Off => -2.0,
                    Switch::On => 2.0,
                };
                let knob = if use_proxy {
                    ViewNode::proxy("knob", Geometry::Circle).scaled_xy(Vec2::splat(2.0))
                } else {
                    ViewNode::circle("knob", 2.0)
                };
                View::new().with(
                    knob.at_xy(Vec2::new(x, 0.0))
                        .draggable(|| between([Switch::Off, Switch::On])),
                )
            })
            .with_transition_duration(0.0)
            .with_click_lock(click_lock),
        )
        .add_systems(Update, observe_capture_in_update);

        app.world_mut()
            .spawn((Camera3d::default(), Transform::from_xyz(0.0, 0.0, 10.0)));
        app.finish();
        app.cleanup();
        for _ in 0..4 {
            app.update();
        }
        app
    }

    fn screen_pos_of(app: &mut App, world: Vec3) -> Vec2 {
        let mut cameras = app.world_mut().query::<(&Camera, &GlobalTransform)>();
        let (camera, transform) = cameras.single(app.world()).expect("single camera");
        camera
            .world_to_viewport(transform, world)
            .expect("point on screen")
    }

    fn send_pointer(app: &mut App, pos: Vec2, action: PointerAction) {
        let window = app
            .world_mut()
            .query_filtered::<Entity, With<PrimaryWindow>>()
            .single(app.world())
            .expect("primary window");
        let target = RenderTarget::Window(WindowRef::Entity(window))
            .normalize(Some(window))
            .expect("normalized window target");
        app.world_mut().write_message(PointerInput::new(
            PointerId::Mouse,
            Location {
                target,
                position: pos,
            },
            action,
        ));
        app.update();
    }

    #[test]
    fn click_lock_moves_over_empty_space_and_drops_without_regrabbing() {
        // Use a proxy node too so we verify MeshPickingPlugin + ViewVisibility on proxy nodes end-to-end!
        let mut app = headless_drag_app(true, true);
        let start_px = screen_pos_of(&mut app, Vec3::new(-2.0, 0.0, 0.0));
        let empty_right_px = screen_pos_of(&mut app, Vec3::new(3.5, 2.5, 0.0));

        // Move onto proxy knob, then click (press + release) to enter click-lock.
        send_pointer(&mut app, start_px, PointerAction::Move { delta: start_px });
        send_pointer(&mut app, start_px, PointerAction::Press(PointerButton::Primary));
        assert!(app.world().resource::<SawCaptureInUpdate>().captures);
        send_pointer(
            &mut app,
            start_px,
            PointerAction::Release(PointerButton::Primary),
        );

        {
            let model = app.world().resource::<DragModel<Switch>>();
            assert!(model.is_dragging());
            assert!(model.is_click_locked());
            assert!(model.captures_pointer());
        }

        // Move cursor over completely empty space (no hovered entity): preview still updates to On!
        send_pointer(
            &mut app,
            empty_right_px,
            PointerAction::Move {
                delta: empty_right_px - start_px,
            },
        );
        assert_eq!(
            app.world()
                .resource::<DragModel<Switch>>()
                .preview_drop_state(),
            Some(&Switch::On)
        );

        // Move onto where knob will land (x = 2.0) and click to drop: must commit AND not re-grab!
        let knob_on_px = screen_pos_of(&mut app, Vec3::new(2.0, 0.0, 0.0));
        send_pointer(
            &mut app,
            knob_on_px,
            PointerAction::Move {
                delta: knob_on_px - empty_right_px,
            },
        );
        send_pointer(
            &mut app,
            knob_on_px,
            PointerAction::Press(PointerButton::Primary),
        );
        // On the drop-press frame, Update systems still see captures_pointer() == true, then Last clears it!
        let saw = app.world().resource::<SawCaptureInUpdate>();
        assert!(saw.captures);
        assert!(!saw.cancelled);
        assert!(!saw.consumed_escape);
        assert!(!app.world().resource::<DragModel<Switch>>().is_dragging());
        assert_eq!(
            *app.world().resource::<DragModel<Switch>>().state(),
            Switch::On
        );

        // Releasing the drop click must NOT start a new click-lock session on the knob underneath!
        send_pointer(
            &mut app,
            knob_on_px,
            PointerAction::Release(PointerButton::Primary),
        );
        assert!(!app.world().resource::<DragModel<Switch>>().is_dragging());
        assert!(!app.world().resource::<DragModel<Switch>>().is_click_locked());

        // Next idle frame: captures_pointer is false in Update.
        app.update();
        assert!(!app.world().resource::<SawCaptureInUpdate>().captures);
        assert_eq!(
            app.world_mut()
                .resource_mut::<DragModel<Switch>>()
                .drain_events(),
            vec![
                DragLifecycleEvent::Started {
                    node: NodeId::from("knob"),
                    before: Switch::Off,
                },
                DragLifecycleEvent::Committed {
                    node: NodeId::from("knob"),
                    before: Switch::Off,
                    after: Switch::On,
                    chained: false,
                },
            ]
        );
    }

    #[test]
    fn escape_cancels_active_drag_and_holds_capture_for_cancel_frame() {
        let mut app = headless_drag_app(true, false);
        let start_px = screen_pos_of(&mut app, Vec3::new(-2.0, 0.0, 0.0));
        let right_px = screen_pos_of(&mut app, Vec3::new(2.0, 0.0, 0.0));

        send_pointer(&mut app, start_px, PointerAction::Move { delta: start_px });
        send_pointer(&mut app, start_px, PointerAction::Press(PointerButton::Primary));
        send_pointer(
            &mut app,
            start_px,
            PointerAction::Release(PointerButton::Primary),
        );
        send_pointer(
            &mut app,
            right_px,
            PointerAction::Move {
                delta: right_px - start_px,
            },
        );
        assert_eq!(
            app.world()
                .resource::<DragModel<Switch>>()
                .preview_drop_state(),
            Some(&Switch::On)
        );

        // Press Escape via KeyboardInput message: drag cancels in PreUpdate, Update sees
        // captures_pointer == true, and state rolls back to Off.
        let window = app
            .world_mut()
            .query_filtered::<Entity, With<PrimaryWindow>>()
            .single(app.world())
            .expect("primary window");
        app.world_mut().write_message(bevy::input::keyboard::KeyboardInput {
            key_code: KeyCode::Escape,
            logical_key: bevy::input::keyboard::Key::Escape,
            state: bevy::input::ButtonState::Pressed,
            text: None,
            repeat: false,
            window,
        });
        app.update();
        let saw = app.world().resource::<SawCaptureInUpdate>();
        assert!(saw.captures);
        assert!(saw.cancelled);
        assert!(saw.consumed_escape);
        assert!(!app.world().resource::<DragModel<Switch>>().is_dragging());
        assert_eq!(
            *app.world().resource::<DragModel<Switch>>().state(),
            Switch::Off
        );

        app.world_mut().write_message(bevy::input::keyboard::KeyboardInput {
            key_code: KeyCode::Escape,
            logical_key: bevy::input::keyboard::Key::Escape,
            state: bevy::input::ButtonState::Released,
            text: None,
            repeat: false,
            window,
        });
        app.update();
        let saw = app.world().resource::<SawCaptureInUpdate>();
        assert!(!saw.captures);
        assert!(!saw.cancelled);
        assert!(!saw.consumed_escape);
        assert!(
            !saw.model_changed,
            "Last clearing capture/escape flags must bypass change detection"
        );
        assert_eq!(
            app.world_mut()
                .resource_mut::<DragModel<Switch>>()
                .drain_events(),
            vec![
                DragLifecycleEvent::Started {
                    node: NodeId::from("knob"),
                    before: Switch::Off,
                },
                DragLifecycleEvent::Cancelled {
                    node: NodeId::from("knob"),
                    before: Switch::Off,
                },
            ]
        );
    }

    #[test]
    fn cancelled_pointer_press_never_leaves_pending_capture_stuck() {
        let mut app = headless_drag_app(false, false);
        let start_px = screen_pos_of(&mut app, Vec3::new(-2.0, 0.0, 0.0));

        send_pointer(&mut app, start_px, PointerAction::Move { delta: start_px });
        send_pointer(&mut app, start_px, PointerAction::Press(PointerButton::Primary));
        assert!(app.world().resource::<SawCaptureInUpdate>().captures);

        // Touch/OS pointer cancel without movement clears pending press cleanly.
        send_pointer(&mut app, start_px, PointerAction::Cancel);
        assert!(app.world().resource::<SawCaptureInUpdate>().captures);

        app.update();
        assert!(!app.world().resource::<SawCaptureInUpdate>().captures);
        assert!(!app.world().resource::<DragModel<Switch>>().captures_pointer());
    }

    #[derive(Resource, Default)]
    struct ExternalButtonClicks(u32);

    #[test]
    fn click_lock_ignores_press_on_non_drag_node_pickable_entity() {
        let mut app = headless_drag_app(true, false);
        app.init_resource::<ExternalButtonClicks>();

        // Spawn a pickable external mesh (not a `DragNode<Switch>`) in front of the scene at (0, 2, 1).
        let mesh = app
            .world_mut()
            .resource_mut::<Assets<Mesh>>()
            .add(Rectangle::new(2.0, 2.0));
        let button_entity = app
            .world_mut()
            .spawn((
                Mesh3d(mesh),
                Transform::from_xyz(0.0, 2.0, 1.0),
                Visibility::Inherited,
                Pickable::default(),
            ))
            .id();
        app.world_mut().entity_mut(button_entity).observe(
            |_press: On<PointerPress>, mut clicks: ResMut<ExternalButtonClicks>| {
                clicks.0 += 1;
            },
        );
        app.update();
        app.update();

        let start_px = screen_pos_of(&mut app, Vec3::new(-2.0, 0.0, 0.0));
        let button_px = screen_pos_of(&mut app, Vec3::new(0.0, 2.0, 1.0));
        let empty_right_px = screen_pos_of(&mut app, Vec3::new(3.5, -2.5, 0.0));

        // Click knob to enter click-lock drag.
        send_pointer(&mut app, start_px, PointerAction::Move { delta: start_px });
        send_pointer(&mut app, start_px, PointerAction::Press(PointerButton::Primary));
        send_pointer(
            &mut app,
            start_px,
            PointerAction::Release(PointerButton::Primary),
        );
        assert!(app.world().resource::<DragModel<Switch>>().is_click_locked());

        // Move onto the external pickable widget and click it: must NOT drop the click-locked drag,
        // and the external widget must still receive its press!
        send_pointer(
            &mut app,
            button_px,
            PointerAction::Move {
                delta: button_px - start_px,
            },
        );
        send_pointer(
            &mut app,
            button_px,
            PointerAction::Press(PointerButton::Primary),
        );
        send_pointer(
            &mut app,
            button_px,
            PointerAction::Release(PointerButton::Primary),
        );
        assert_eq!(app.world().resource::<ExternalButtonClicks>().0, 1);
        assert!(
            app.world().resource::<DragModel<Switch>>().is_click_locked(),
            "clicking external pickable entity must not drop click-locked drag"
        );
        assert_eq!(
            *app.world().resource::<DragModel<Switch>>().state(),
            Switch::Off
        );

        // Moving to empty space and clicking still drops and commits normally.
        send_pointer(
            &mut app,
            empty_right_px,
            PointerAction::Move {
                delta: empty_right_px - button_px,
            },
        );
        send_pointer(
            &mut app,
            empty_right_px,
            PointerAction::Press(PointerButton::Primary),
        );
        assert!(!app.world().resource::<DragModel<Switch>>().is_dragging());
        assert_eq!(
            *app.world().resource::<DragModel<Switch>>().state(),
            Switch::On
        );
    }

    #[test]
    fn pausing_draggable_active_suppresses_observers_and_cancels_in_progress_drag() {
        let mut app = headless_drag_app(true, false);
        let start_px = screen_pos_of(&mut app, Vec3::new(-2.0, 0.0, 0.0));

        // Pause plugin before clicking: pressing on the knob must not capture or start a drag.
        app.world_mut()
            .resource_mut::<DraggableActive<Switch>>()
            .set_active(false);
        app.update();
        send_pointer(&mut app, start_px, PointerAction::Move { delta: start_px });
        send_pointer(&mut app, start_px, PointerAction::Press(PointerButton::Primary));
        send_pointer(
            &mut app,
            start_px,
            PointerAction::Release(PointerButton::Primary),
        );
        assert!(!app.world().resource::<DragModel<Switch>>().is_dragging());
        assert!(!app.world().resource::<DragModel<Switch>>().captures_pointer());

        // Resume plugin, start click-locked drag, then pause mid-drag: drag must cancel cleanly.
        app.world_mut()
            .resource_mut::<DraggableActive<Switch>>()
            .set_active(true);
        app.update();
        send_pointer(&mut app, start_px, PointerAction::Press(PointerButton::Primary));
        send_pointer(
            &mut app,
            start_px,
            PointerAction::Release(PointerButton::Primary),
        );
        assert!(app.world().resource::<DragModel<Switch>>().is_dragging());

        app.world_mut()
            .resource_mut::<DraggableActive<Switch>>()
            .set_active(false);
        app.update();
        assert!(!app.world().resource::<DragModel<Switch>>().is_dragging());
        app.update();
        assert!(!app.world().resource::<DragModel<Switch>>().captures_pointer());
    }
}
