//! Turns picking events into drags.

use std::marker::PhantomData;

use bevy::camera::RenderTarget;
use bevy::camera::visibility::RenderLayers;
use bevy::picking::events::{
    PointerClick, PointerDrag, PointerDragEnd, PointerDragStart, PointerPress,
};
use bevy::picking::hover::HoverMap;
use bevy::picking::pointer::{PointerAction, PointerButton, PointerId, PointerInput};
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::runtime::model::DragModel;
use crate::runtime::render::DragNode;
use crate::space::DragSpace;

/// Controls whether a [`DraggablePlugin<S>`](crate::DraggablePlugin)'s picking observers and
/// update systems are active.
///
/// Insert or mutate this resource (`active.set_active(false)`) to pause one draggable interface
/// while another mode or screen is active without depending on `bevy_state`. Deactivating mid-drag
/// cleanly cancels any pending press or active drag session.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DraggableActive<S: 'static> {
    active: bool,
    marker: PhantomData<fn() -> S>,
}

impl<S: 'static> Default for DraggableActive<S> {
    fn default() -> Self {
        Self::new(true)
    }
}

impl<S: 'static> DraggableActive<S> {
    /// Creates an activation resource with the given initial state.
    #[must_use]
    pub fn new(active: bool) -> Self {
        Self {
            active,
            marker: PhantomData,
        }
    }

    /// Whether [`DraggablePlugin<S>`](crate::DraggablePlugin) is currently active.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Enables or pauses [`DraggablePlugin<S>`](crate::DraggablePlugin).
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }
}

pub(crate) fn is_plugin_active<S: 'static>(active: Option<Res<DraggableActive<S>>>) -> bool {
    active.is_none_or(|a| a.is_active())
}

pub(crate) fn is_plugin_inactive<S: 'static>(active: Option<Res<DraggableActive<S>>>) -> bool {
    active.is_some_and(|a| !a.is_active())
}

/// Touch and mobile ergonomics configuration for [`DraggablePlugin`](crate::DraggablePlugin).
///
/// Configures hit-slop inflation for `PointerId::Touch(_)` pointers (without altering mouse
/// picking precision) and automatic cancellation when a second touch pointer lands so multi-touch
/// camera pan/pinch gestures can take over cleanly.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct TouchConfig {
    /// Extra world-space hit radius (in world units) added around draggable nodes for touch
    /// pointers when exact mesh picking misses. Default is `0.0` (disabled).
    pub hit_slop: f32,
    /// Extra screen-space hit radius (in logical viewport pixels) converted at each camera and
    /// node depth for touch pointers when exact mesh picking misses. Default is `0.0` (disabled).
    pub hit_slop_px: f32,
    /// When `true` (default), pressing a second touch pointer while a touch press or drag is
    /// active cancels the drag (restoring the pre-drag state) and suppresses touch grabs until
    /// all touch pointers lift, allowing multi-touch camera controllers to take over cleanly.
    pub cancel_on_multi_touch: bool,
}

impl Default for TouchConfig {
    fn default() -> Self {
        Self {
            hit_slop: 0.0,
            hit_slop_px: 0.0,
            cancel_on_multi_touch: true,
        }
    }
}

impl TouchConfig {
    /// Creates a default touch configuration (`hit_slop: 0.0`, `hit_slop_px: 0.0`,
    /// `cancel_on_multi_touch: true`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the world-space touch hit-slop radius (clamped to `>= 0.0`).
    #[must_use]
    pub fn with_hit_slop(mut self, world_units: f32) -> Self {
        self.hit_slop = if world_units.is_finite() {
            world_units.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Sets the screen-space touch hit-slop radius in logical pixels (clamped to `>= 0.0`).
    #[must_use]
    pub fn with_hit_slop_px(mut self, logical_px: f32) -> Self {
        self.hit_slop_px = if logical_px.is_finite() {
            logical_px.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Sets whether a second touch pointer cancels an active touch drag for camera pan/pinch
    /// handoff.
    #[must_use]
    pub fn with_cancel_on_multi_touch(mut self, enabled: bool) -> Self {
        self.cancel_on_multi_touch = enabled;
        self
    }

    fn has_slop(self) -> bool {
        (self.hit_slop.is_finite() && self.hit_slop > 0.0)
            || (self.hit_slop_px.is_finite() && self.hit_slop_px > 0.0)
    }
}

/// Per-model input state for click-lock pointer tracking, touch handoff/slop driving,
/// drop-click suppression, and `Escape` cancellation.
#[derive(Resource)]
pub(crate) struct DragInputState<S: 'static> {
    pub(crate) escape_cancel: bool,
    /// Pointer whose press committed a click-locked drag; `on_press` and `on_click` ignore it
    /// until its matching `Release(Primary)`.
    pub(crate) suppressed_pointer: Option<PointerId>,
    /// Pointer that owns the current pending press or active drag, if any.
    pub(crate) active_pointer: Option<PointerId>,
    /// Touch pointer that acquired its press via hit-slop (so raw `PointerInput` drives it).
    pub(crate) slop_touch_pointer: Option<PointerId>,
    /// Currently pressed touch pointer IDs for multi-touch handoff detection.
    pub(crate) active_touches: Vec<u64>,
    /// True once >= 2 touches were active simultaneously under `cancel_on_multi_touch`, cleared
    /// only after all touches lift.
    pub(crate) multi_touch_suppressed: bool,
    marker: PhantomData<fn() -> S>,
}

impl<S: 'static> DragInputState<S> {
    pub(crate) fn new(escape_cancel: bool) -> Self {
        Self {
            escape_cancel,
            suppressed_pointer: None,
            active_pointer: None,
            slop_touch_pointer: None,
            active_touches: Vec::new(),
            multi_touch_suppressed: false,
            marker: PhantomData,
        }
    }

    fn is_touch_suppressed(&self, pointer: PointerId) -> bool {
        self.multi_touch_suppressed && matches!(pointer, PointerId::Touch(_))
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

/// Camera query used for ray generation, layer filtering, and target matching during raw
/// pointer input (click-lock and touch hit-slop).
type InputCameras<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Camera,
        &'static GlobalTransform,
        Option<&'static RenderLayers>,
        Option<&'static RenderTarget>,
    ),
>;

/// Attempts to pick a draggable node via touch hit-slop across active cameras rendering
/// `event.location.target`, ordered highest `camera.order` first (matching Bevy picking).
fn try_touch_slop_press<S: Clone + Send + Sync + 'static>(
    event: &PointerInput,
    cameras: &InputCameras,
    primary_window: Option<Entity>,
    plane: DragSpace,
    touch_config: TouchConfig,
    model: &mut DragModel<S>,
) -> bool {
    let mut matching: Vec<(isize, Entity)> = cameras
        .iter()
        .filter(|(_, camera, _, _, target)| {
            camera.is_active
                && target
                    .cloned()
                    .unwrap_or_default()
                    .normalize(primary_window)
                    .as_ref()
                    == Some(&event.location.target)
        })
        .map(|(entity, camera, _, _, _)| (camera.order, entity))
        .collect();
    // Highest order renders on top and takes picking priority.
    matching.sort_by_key(|a| std::cmp::Reverse(a.0));

    let world_slop = if touch_config.hit_slop.is_finite() {
        touch_config.hit_slop.max(0.0)
    } else {
        0.0
    };
    let px_slop = if touch_config.hit_slop_px.is_finite() {
        touch_config.hit_slop_px.max(0.0)
    } else {
        0.0
    };

    for (_, cam_entity) in matching {
        let Ok((_, camera, transform, layers, _)) = cameras.get(cam_entity) else {
            continue;
        };
        let Ok(ray) = camera.viewport_to_world(transform, event.location.position) else {
            continue;
        };
        let unit_px_ray = if px_slop > 0.0 {
            camera
                .viewport_to_world(transform, event.location.position + Vec2::X)
                .or_else(|_| camera.viewport_to_world(transform, event.location.position - Vec2::X))
                .ok()
        } else {
            None
        };
        let layers = layers.cloned().unwrap_or_default();
        let visible = |layer| layers.intersects(&RenderLayers::layer(layer));
        let hit = {
            let view = model.interactive_view();
            view.hit_test_in_with_slop(
                ray,
                visible,
                |world_pos| {
                    let px_world = unit_px_ray.map_or(0.0, |adj| {
                        let depth = (world_pos - ray.origin).dot(*ray.direction).max(0.0);
                        (adj.get_point(depth) - ray.get_point(depth)).length() * px_slop
                    });
                    world_slop + px_world
                },
                |node| view.draggable_ancestor(&node.id).is_some(),
            )
        };
        let Some(hit) = hit else {
            continue;
        };
        if model.press(
            &hit.id,
            cam_entity,
            ray,
            transform.forward(),
            plane.clone(),
            visible,
        ) {
            return true;
        }
    }
    false
}

/// Tracks active touch fingers and cancels any touch drag on multi-touch handoff.
/// Returns `true` when the event is suppressed and should not be processed further.
fn handle_multi_touch<S: Clone + Send + Sync + 'static>(
    event: &PointerInput,
    touch_cfg: TouchConfig,
    input_state: &mut DragInputState<S>,
    model: &mut DragModel<S>,
) -> bool {
    let PointerId::Touch(finger_id) = event.pointer_id else {
        return false;
    };
    match event.action {
        PointerAction::Press(_) => {
            if !input_state.active_touches.contains(&finger_id) {
                input_state.active_touches.push(finger_id);
            }
            if touch_cfg.cancel_on_multi_touch && input_state.active_touches.len() >= 2 {
                input_state.multi_touch_suppressed = true;
                if matches!(input_state.active_pointer, Some(PointerId::Touch(_)))
                    || input_state.slop_touch_pointer.is_some()
                {
                    model.cancel_drag();
                    model.cancel_pending();
                    input_state.active_pointer = None;
                    input_state.slop_touch_pointer = None;
                }
                return true;
            }
            false
        }
        PointerAction::Release(_) | PointerAction::Cancel => {
            input_state.active_touches.retain(|id| *id != finger_id);
            if input_state.multi_touch_suppressed {
                if input_state.active_touches.is_empty() {
                    input_state.multi_touch_suppressed = false;
                }
                return true;
            }
            false
        }
        PointerAction::Move { .. } | PointerAction::Scroll { .. } => {
            input_state.multi_touch_suppressed
        }
    }
}

/// Drives a touch gesture acquired via hit-slop (where mesh picking missed the entity).
/// Returns `true` if the event was consumed.
fn drive_slop_touch_event<S: Clone + Send + Sync + 'static>(
    event: &PointerInput,
    cameras: &InputCameras,
    input_state: &mut DragInputState<S>,
    model: &mut DragModel<S>,
) -> bool {
    if input_state.slop_touch_pointer != Some(event.pointer_id) {
        return false;
    }
    match event.action {
        PointerAction::Move { .. } if !model.is_click_locked() => {
            if model.pending_node().is_some() {
                let _ = model.start_drag();
            }
            if let Some(camera) = model.drag_camera()
                && let Ok((_, cam, transform, _, _)) = cameras.get(camera)
                && let Ok(ray) = cam.viewport_to_world(transform, event.location.position)
            {
                model.drive(ray);
            }
            true
        }
        PointerAction::Release(PointerButton::Primary) => {
            input_state.slop_touch_pointer = None;
            if model.is_dragging() && !model.is_click_locked() {
                model.drop_drag();
                input_state.active_pointer = None;
            } else if let Some(camera) = model.pending_camera()
                && let Ok((_, cam, transform, _, _)) = cameras.get(camera)
                && let Ok(ray) = cam.viewport_to_world(transform, event.location.position)
                && model.tap(ray)
                && !model.is_click_locked()
            {
                input_state.active_pointer = None;
            }
            true
        }
        PointerAction::Cancel => {
            input_state.slop_touch_pointer = None;
            model.cancel_drag();
            model.cancel_pending();
            input_state.active_pointer = None;
            true
        }
        _ => false,
    }
}

/// Drives an active click-locked gesture for `event`.
fn drive_click_locked_event<S: Clone + Send + Sync + 'static>(
    event: &PointerInput,
    cameras: &InputCameras,
    drop_targets: &Query<(), DropTargetFilter<S>>,
    hover_map: Option<&HoverMap>,
    input_state: &mut DragInputState<S>,
    model: &mut DragModel<S>,
) {
    match event.action {
        PointerAction::Move { .. } => {
            if let Some(camera) = model.drag_camera()
                && let Ok((_, cam, transform, _, _)) = cameras.get(camera)
                && let Ok(ray) = cam.viewport_to_world(transform, event.location.position)
            {
                model.drive(ray);
            }
        }
        PointerAction::Press(PointerButton::Primary) => {
            // Clicking an external pickable target (neither a `DragNode<S>` nor the background
            // `Window` hit emitted over empty space) must not drop through onto the scene behind
            // it; clicking empty space or any `DragNode<S>` drops normally.
            let hit_external = hover_map
                .and_then(|map| map.get(&event.pointer_id))
                .is_some_and(|hits| hits.keys().any(|entity| drop_targets.get(*entity).is_err()));
            if hit_external {
                return;
            }
            if let Some(camera) = model.drag_camera()
                && let Ok((_, cam, transform, _, _)) = cameras.get(camera)
                && let Ok(ray) = cam.viewport_to_world(transform, event.location.position)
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

/// Drives click-lock sessions, multi-touch camera handoff, and touch hit-slop presses from raw
/// [`PointerInput`] messages after `generate_hovermap` and before `pointer_events`.
#[expect(
    clippy::too_many_arguments,
    reason = "Bevy system parameters for click-lock, hover inspection, and touch hit-slop"
)]
pub(crate) fn drive_click_lock<S: Clone + Send + Sync + 'static>(
    mut events: MessageReader<PointerInput>,
    cameras: InputCameras,
    primary_windows: Query<Entity, With<PrimaryWindow>>,
    drop_targets: Query<(), DropTargetFilter<S>>,
    drag_nodes: Query<(), With<DragNode<S>>>,
    hover_map: Option<Res<HoverMap>>,
    plane: Res<DragPlane>,
    touch_config: Option<Res<TouchConfig>>,
    mut input_state: ResMut<DragInputState<S>>,
    mut model: ResMut<DragModel<S>>,
) {
    let touch_cfg = touch_config.map_or_else(TouchConfig::default, |cfg| *cfg);
    let primary_window = primary_windows.single().ok();
    let hover = hover_map.as_deref();
    for event in events.read() {
        if handle_multi_touch(event, touch_cfg, &mut input_state, &mut model)
            || input_state.suppressed_pointer == Some(event.pointer_id)
            || drive_slop_touch_event(event, &cameras, &mut input_state, &mut model)
        {
            continue;
        }
        // Touch hit-slop fallback: when a single touch presses without hitting any `DragNode<S>`
        // or external pickable widget, test draggable nodes with inflated touch bounds.
        if matches!(event.pointer_id, PointerId::Touch(_))
            && matches!(event.action, PointerAction::Press(PointerButton::Primary))
            && !model.is_dragging()
            && model.pending_node().is_none()
            && touch_cfg.has_slop()
        {
            let pointer_hits = hover.and_then(|map| map.get(&event.pointer_id));
            let hit_drag_node = pointer_hits
                .is_some_and(|hits| hits.keys().any(|entity| drag_nodes.get(*entity).is_ok()));
            let hit_external = pointer_hits
                .is_some_and(|hits| hits.keys().any(|entity| drop_targets.get(*entity).is_err()));
            if !hit_drag_node
                && !hit_external
                && try_touch_slop_press(
                    event,
                    &cameras,
                    primary_window,
                    plane.space(),
                    touch_cfg,
                    &mut model,
                )
            {
                input_state.active_pointer = Some(event.pointer_id);
                input_state.slop_touch_pointer = Some(event.pointer_id);
                continue;
            }
        }
        if !model.is_click_locked()
            || input_state
                .active_pointer
                .is_some_and(|active| active != event.pointer_id)
        {
            continue;
        }
        drive_click_locked_event(
            event,
            &cameras,
            &drop_targets,
            hover,
            &mut input_state,
            &mut model,
        );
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
    if input_state.slop_touch_pointer.is_some() {
        input_state.slop_touch_pointer = None;
    }
    if !input_state.active_touches.is_empty() {
        input_state.active_touches.clear();
    }
    input_state.multi_touch_suppressed = false;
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
    if input_state.is_touch_suppressed(press.pointer.id) {
        return;
    }
    if input_state.suppressed_pointer == Some(press.pointer.id) {
        press.propagate(false);
        return;
    }
    if input_state
        .active_pointer
        .is_some_and(|active| active != press.pointer.id)
    {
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
    if input_state.is_touch_suppressed(click.pointer.id) {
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
    input_state: Res<DragInputState<S>>,
    mut model: ResMut<DragModel<S>>,
) {
    if !is_plugin_active(active) || input_state.is_touch_suppressed(start.pointer.id) {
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
    input_state: Res<DragInputState<S>>,
    mut model: ResMut<DragModel<S>>,
) {
    if !is_plugin_active(active) || input_state.is_touch_suppressed(drag.pointer.id) {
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
    if !is_plugin_active(active) || input_state.is_touch_suppressed(end.pointer.id) {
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
    use crate::runtime::model::DragLifecycleEvent;
    use crate::ops::between;
    use crate::core::{NodeId, View, ViewNode};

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
        send_pointer_as(app, PointerId::Mouse, pos, action);
    }

    fn send_pointer_as(app: &mut App, pointer_id: PointerId, pos: Vec2, action: PointerAction) {
        let window = app
            .world_mut()
            .query_filtered::<Entity, With<PrimaryWindow>>()
            .single(app.world())
            .expect("primary window");
        let target = RenderTarget::Window(WindowRef::Entity(window))
            .normalize(Some(window))
            .expect("normalized window target");
        app.world_mut().write_message(PointerInput::new(
            pointer_id,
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

    #[test]
    fn touch_hit_slop_grabs_near_miss_without_affecting_mouse_precision() {
        let mut app = headless_drag_app(false, false);
        app.world_mut()
            .insert_resource(TouchConfig::new().with_hit_slop(0.6));
        app.world_mut().spawn(PointerId::Touch(1));
        app.update();

        // Knob is a diameter-2 circle (radius 1.0) centered at (-2.0, 0.0, 0.0).
        // World point (-2.0, 1.35, 0.0) misses the mesh by 0.35 units (within hit_slop 0.6).
        let near_miss_px = screen_pos_of(&mut app, Vec3::new(-2.0, 1.35, 0.0));
        let target_px = screen_pos_of(&mut app, Vec3::new(2.0, 0.0, 0.0));

        // Mouse at the exact same pixel must NOT grab the knob (mouse precision preserved).
        send_pointer(
            &mut app,
            near_miss_px,
            PointerAction::Move {
                delta: near_miss_px,
            },
        );
        send_pointer(
            &mut app,
            near_miss_px,
            PointerAction::Press(PointerButton::Primary),
        );
        send_pointer(
            &mut app,
            target_px,
            PointerAction::Move {
                delta: target_px - near_miss_px,
            },
        );
        send_pointer(
            &mut app,
            target_px,
            PointerAction::Release(PointerButton::Primary),
        );
        assert_eq!(
            *app.world().resource::<DragModel<Switch>>().state(),
            Switch::Off,
            "mouse must not trigger touch hit-slop"
        );

        // Touch at the same near-miss pixel grabs via hit-slop, drags, and commits `Switch::On`.
        let touch = PointerId::Touch(1);
        send_pointer_as(
            &mut app,
            touch,
            near_miss_px,
            PointerAction::Press(PointerButton::Primary),
        );
        assert!(app.world().resource::<DragModel<Switch>>().captures_pointer());
        send_pointer_as(
            &mut app,
            touch,
            target_px,
            PointerAction::Move {
                delta: target_px - near_miss_px,
            },
        );
        assert!(app.world().resource::<DragModel<Switch>>().is_dragging());
        assert_eq!(
            app.world()
                .resource::<DragModel<Switch>>()
                .preview_drop_state(),
            Some(&Switch::On)
        );
        send_pointer_as(
            &mut app,
            touch,
            target_px,
            PointerAction::Release(PointerButton::Primary),
        );
        assert!(!app.world().resource::<DragModel<Switch>>().is_dragging());
        assert_eq!(
            *app.world().resource::<DragModel<Switch>>().state(),
            Switch::On
        );

        // Pixel-based slop (`hit_slop_px`) also works on the return drag (`On` -> `Off`).
        app.world_mut()
            .insert_resource(TouchConfig::new().with_hit_slop_px(40.0));
        app.update();
        let on_center = screen_pos_of(&mut app, Vec3::new(2.0, 0.0, 0.0));
        let on_edge = screen_pos_of(&mut app, Vec3::new(2.0, 1.0, 0.0));
        let edge_offset_dir = (on_edge - on_center).normalize();
        let px_near_miss = on_edge + edge_offset_dir * 18.0;
        let left_px = screen_pos_of(&mut app, Vec3::new(-2.0, 0.0, 0.0));

        send_pointer_as(
            &mut app,
            touch,
            px_near_miss,
            PointerAction::Press(PointerButton::Primary),
        );
        send_pointer_as(
            &mut app,
            touch,
            left_px,
            PointerAction::Move {
                delta: left_px - px_near_miss,
            },
        );
        send_pointer_as(
            &mut app,
            touch,
            left_px,
            PointerAction::Release(PointerButton::Primary),
        );
        assert_eq!(
            *app.world().resource::<DragModel<Switch>>().state(),
            Switch::Off
        );
    }

    #[test]
    fn second_touch_pointer_cancels_active_touch_drag_and_restores_start_state() {
        let mut app = headless_drag_app(false, false);
        app.world_mut()
            .insert_resource(TouchConfig::new().with_hit_slop(0.5));
        app.world_mut().spawn(PointerId::Touch(1));
        app.world_mut().spawn(PointerId::Touch(2));
        app.world_mut().spawn(PointerId::Touch(3));
        app.update();

        let start_px = screen_pos_of(&mut app, Vec3::new(-2.0, 0.0, 0.0));
        let target_px = screen_pos_of(&mut app, Vec3::new(2.0, 0.0, 0.0));
        let pinch_px = screen_pos_of(&mut app, Vec3::new(0.0, 2.0, 0.0));

        // Finger 1 starts dragging toward `On`.
        let t1 = PointerId::Touch(1);
        let t2 = PointerId::Touch(2);
        send_pointer_as(&mut app, t1, start_px, PointerAction::Move { delta: start_px });
        send_pointer_as(
            &mut app,
            t1,
            start_px,
            PointerAction::Press(PointerButton::Primary),
        );
        send_pointer_as(
            &mut app,
            t1,
            target_px,
            PointerAction::Move {
                delta: target_px - start_px,
            },
        );
        assert!(app.world().resource::<DragModel<Switch>>().is_dragging());
        assert_eq!(
            app.world()
                .resource::<DragModel<Switch>>()
                .preview_drop_state(),
            Some(&Switch::On)
        );
        let _ = app
            .world_mut()
            .resource_mut::<DragModel<Switch>>()
            .drain_events();

        // Finger 2 lands for a camera pinch/pan: active drag cancels and rolls back cleanly.
        send_pointer_as(
            &mut app,
            t2,
            pinch_px,
            PointerAction::Press(PointerButton::Primary),
        );
        assert!(!app.world().resource::<DragModel<Switch>>().is_dragging());
        assert_eq!(
            *app.world().resource::<DragModel<Switch>>().state(),
            Switch::Off
        );
        assert!(app.world().resource::<SawCaptureInUpdate>().cancelled);
        assert_eq!(
            app.world_mut()
                .resource_mut::<DragModel<Switch>>()
                .drain_events(),
            vec![DragLifecycleEvent::Cancelled {
                node: NodeId::from("knob"),
                before: Switch::Off,
            }]
        );

        // Moving or releasing either finger while multi-touch is active never mutates state.
        send_pointer_as(
            &mut app,
            t1,
            target_px,
            PointerAction::Move {
                delta: Vec2::new(10.0, 0.0),
            },
        );
        send_pointer_as(
            &mut app,
            t1,
            target_px,
            PointerAction::Release(PointerButton::Primary),
        );
        send_pointer_as(
            &mut app,
            t2,
            pinch_px,
            PointerAction::Release(PointerButton::Primary),
        );
        assert_eq!(
            *app.world().resource::<DragModel<Switch>>().state(),
            Switch::Off
        );

        // Once all touches lift, a new single-finger touch drags and commits normally.
        let t3 = PointerId::Touch(3);
        send_pointer_as(&mut app, t3, start_px, PointerAction::Move { delta: start_px });
        send_pointer_as(
            &mut app,
            t3,
            start_px,
            PointerAction::Press(PointerButton::Primary),
        );
        send_pointer_as(
            &mut app,
            t3,
            target_px,
            PointerAction::Move {
                delta: target_px - start_px,
            },
        );
        send_pointer_as(
            &mut app,
            t3,
            target_px,
            PointerAction::Release(PointerButton::Primary),
        );
        assert_eq!(
            *app.world().resource::<DragModel<Switch>>().state(),
            Switch::On
        );
    }

    #[test]
    fn disabling_cancel_on_multi_touch_keeps_primary_touch_drag_alive() {
        let mut app = headless_drag_app(false, false);
        app.world_mut().insert_resource(
            TouchConfig::new()
                .with_hit_slop(0.5)
                .with_cancel_on_multi_touch(false),
        );
        app.world_mut().spawn(PointerId::Touch(1));
        app.world_mut().spawn(PointerId::Touch(2));
        app.update();

        let start_px = screen_pos_of(&mut app, Vec3::new(-2.0, 0.0, 0.0));
        let target_px = screen_pos_of(&mut app, Vec3::new(2.0, 0.0, 0.0));
        let other_px = screen_pos_of(&mut app, Vec3::new(0.0, 2.0, 0.0));

        let t1 = PointerId::Touch(1);
        let t2 = PointerId::Touch(2);
        send_pointer_as(&mut app, t1, start_px, PointerAction::Move { delta: start_px });
        send_pointer_as(
            &mut app,
            t1,
            start_px,
            PointerAction::Press(PointerButton::Primary),
        );
        send_pointer_as(
            &mut app,
            t1,
            target_px,
            PointerAction::Move {
                delta: target_px - start_px,
            },
        );
        // Finger 2 lands, but cancel_on_multi_touch is disabled: finger 1 continues uninterrupted.
        send_pointer_as(
            &mut app,
            t2,
            other_px,
            PointerAction::Press(PointerButton::Primary),
        );
        assert!(app.world().resource::<DragModel<Switch>>().is_dragging());
        send_pointer_as(
            &mut app,
            t1,
            target_px,
            PointerAction::Release(PointerButton::Primary),
        );
        assert_eq!(
            *app.world().resource::<DragModel<Switch>>().state(),
            Switch::On
        );
    }
}
