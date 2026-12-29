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

use crate::runtime::config::{
    DraggableActive, PointerHitSlop, ResolvedInputConfig, TouchConfig, is_plugin_active,
};
use crate::runtime::model::DragModel;
use crate::runtime::render::DragNode;
use crate::space::DragSpace;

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
    /// Pointer (mouse or touch) that acquired its press via hit-slop, driven from raw
    /// `PointerInput` events.
    pub(crate) slop_pointer: Option<PointerId>,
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
            slop_pointer: None,
            active_touches: Vec::new(),
            multi_touch_suppressed: false,
            marker: PhantomData,
        }
    }

    fn is_touch_suppressed(&self, pointer: PointerId) -> bool {
        self.multi_touch_suppressed && matches!(pointer, PointerId::Touch(_))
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

/// Classification of exact mesh hits recorded in [`HoverMap`] for a pointer before running
/// hit-slop fallback.
#[derive(Clone, Copy, Debug)]
enum ExactHitBarrier {
    /// An external entity or a draggable `DragNode<S>` was hit directly: exact hit takes strict
    /// precedence, so slop must not intercept.
    BlockAll,
    /// Only non-draggable `DragNode<S>` entities (such as panels or background boards) were hit;
    /// slop may still grab a draggable node strictly in front of `(camera_order, depth)`.
    NonDraggableOccluder { camera_order: isize, depth: f32 },
    /// No blocking mesh hit (empty space / window only).
    None,
}

fn classify_hover_hits<S: Clone + Send + Sync + 'static>(
    pointer_id: PointerId,
    hover_map: Option<&HoverMap>,
    drop_targets: &Query<(), DropTargetFilter<S>>,
    drag_nodes: &Query<&DragNode<S>>,
    cameras: &InputCameras,
    model: &DragModel<S>,
) -> ExactHitBarrier {
    let Some(hits) = hover_map.and_then(|map| map.get(&pointer_id)) else {
        return ExactHitBarrier::None;
    };
    let view = model.interactive_view();
    let mut occluder: Option<(isize, f32)> = None;
    for (entity, hit_data) in hits {
        if drop_targets.get(*entity).is_err() {
            return ExactHitBarrier::BlockAll;
        }
        let Ok(drag_node) = drag_nodes.get(*entity) else {
            continue;
        };
        if view.draggable_ancestor(&drag_node.id).is_some() {
            return ExactHitBarrier::BlockAll;
        }
        let cam_order = cameras
            .get(hit_data.camera)
            .map_or(isize::MIN, |(_, cam, _, _, _)| cam.order);
        let depth = hit_data.depth;
        occluder = match occluder {
            None => Some((cam_order, depth)),
            Some((best_order, best_depth)) => {
                if cam_order > best_order || (cam_order == best_order && depth < best_depth) {
                    Some((cam_order, depth))
                } else {
                    Some((best_order, best_depth))
                }
            }
        };
    }
    match occluder {
        Some((camera_order, depth)) => ExactHitBarrier::NonDraggableOccluder {
            camera_order,
            depth,
        },
        None => ExactHitBarrier::None,
    }
}

/// Attempts to pick a draggable node via mouse or touch hit-slop across active cameras rendering
/// `event.location.target`, ordered highest `camera.order` first (matching Bevy picking).
#[expect(
    clippy::too_many_arguments,
    reason = "cohesive hit-slop raycast helper across active cameras"
)]
fn try_slop_press<S: Clone + Send + Sync + 'static>(
    event: &PointerInput,
    cameras: &InputCameras,
    primary_window: Option<Entity>,
    plane: DragSpace,
    touch_config: TouchConfig,
    pointer_slop: PointerHitSlop,
    barrier: ExactHitBarrier,
    model: &mut DragModel<S>,
) -> bool {
    let default_world_slop = match event.pointer_id {
        PointerId::Touch(_) if touch_config.hit_slop.is_finite() => touch_config.hit_slop.max(0.0),
        _ => 0.0,
    };
    let default_px_slop = pointer_slop.px_for(event.pointer_id, touch_config);
    let any_px_slop = default_px_slop > 0.0
        || model
            .interactive_view()
            .iter()
            .any(|node| node.hit_slop_px.is_some_and(|px| px > 0.0));
    if default_world_slop <= 0.0 && !any_px_slop {
        return false;
    }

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

    for (cam_order, cam_entity) in matching {
        let max_slop_distance = match barrier {
            ExactHitBarrier::BlockAll => return false,
            ExactHitBarrier::NonDraggableOccluder {
                camera_order,
                depth,
            } => {
                if camera_order > cam_order {
                    continue;
                }
                (camera_order == cam_order).then_some(depth)
            }
            ExactHitBarrier::None => None,
        };
        let Ok((_, camera, transform, layers, _)) = cameras.get(cam_entity) else {
            continue;
        };
        let Ok(ray) = camera.viewport_to_world(transform, event.location.position) else {
            continue;
        };
        let unit_px_ray = if any_px_slop {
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
                |node, world_pos| {
                    let node_override = node.hit_slop_px.or_else(|| {
                        view.draggable_ancestor(&node.id)
                            .and_then(|ancestor| ancestor.hit_slop_px)
                    });
                    let node_px = node_override.unwrap_or(default_px_slop);
                    let world_slop = if node_override == Some(0.0) {
                        0.0
                    } else {
                        default_world_slop
                    };
                    let px_world = if node_px > 0.0 {
                        unit_px_ray.map_or(0.0, |adj| {
                            let depth = (world_pos - ray.origin).dot(*ray.direction).max(0.0);
                            (adj.get_point(depth) - ray.get_point(depth)).length() * node_px
                        })
                    } else {
                        0.0
                    };
                    world_slop + px_world
                },
                |node| view.draggable_ancestor(&node.id).is_some(),
                max_slop_distance,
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
                    || matches!(input_state.slop_pointer, Some(PointerId::Touch(_)))
                {
                    model.cancel_drag();
                    model.cancel_pending();
                    input_state.active_pointer = None;
                    input_state.slop_pointer = None;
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

/// Drives a mouse or touch gesture acquired via hit-slop (where exact mesh picking missed).
/// Returns `true` if the event was consumed.
fn drive_slop_pointer_event<S: Clone + Send + Sync + 'static>(
    event: &PointerInput,
    cameras: &InputCameras,
    input_state: &mut DragInputState<S>,
    model: &mut DragModel<S>,
) -> bool {
    if input_state.slop_pointer != Some(event.pointer_id) {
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
            input_state.slop_pointer = None;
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
            input_state.slop_pointer = None;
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

/// Drives click-lock sessions, multi-touch camera handoff, and mouse/touch hit-slop presses from
/// raw [`PointerInput`] messages after `generate_hovermap` and before `pointer_events`.
#[expect(
    clippy::too_many_arguments,
    reason = "Bevy system parameters for click-lock, hover inspection, and pointer hit-slop"
)]
pub(crate) fn drive_click_lock<S: Clone + Send + Sync + 'static>(
    mut events: MessageReader<PointerInput>,
    cameras: InputCameras,
    primary_windows: Query<Entity, With<PrimaryWindow>>,
    drop_targets: Query<(), DropTargetFilter<S>>,
    drag_nodes: Query<&DragNode<S>>,
    hover_map: Option<Res<HoverMap>>,
    input_cfg: ResolvedInputConfig<S>,
    mut input_state: ResMut<DragInputState<S>>,
    mut model: ResMut<DragModel<S>>,
) {
    let plane = input_cfg.drag_plane();
    let touch_cfg = input_cfg.touch_config();
    let pointer_slop = input_cfg.pointer_hit_slop();
    let primary_window = primary_windows.single().ok();
    let hover = hover_map.as_deref();
    for event in events.read() {
        if handle_multi_touch(event, touch_cfg, &mut input_state, &mut model)
            || input_state.suppressed_pointer == Some(event.pointer_id)
            || drive_slop_pointer_event(event, &cameras, &mut input_state, &mut model)
        {
            continue;
        }
        // Hit-slop fallback for mouse and touch pointers when exact mesh picking missed
        // draggable nodes and no external pickable widget or closer occluder took priority.
        if matches!(event.pointer_id, PointerId::Mouse | PointerId::Touch(_))
            && matches!(event.action, PointerAction::Press(PointerButton::Primary))
            && !model.is_dragging()
            && model.pending_node().is_none()
            && input_state.active_pointer.is_none()
        {
            let barrier = classify_hover_hits(
                event.pointer_id,
                hover,
                &drop_targets,
                &drag_nodes,
                &cameras,
                &model,
            );
            if !matches!(barrier, ExactHitBarrier::BlockAll)
                && try_slop_press(
                    event,
                    &cameras,
                    primary_window,
                    plane.space(),
                    touch_cfg,
                    pointer_slop,
                    barrier,
                    &mut model,
                )
            {
                input_state.active_pointer = Some(event.pointer_id);
                input_state.slop_pointer = Some(event.pointer_id);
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
/// release, finish or drive active drags whose picked child entity retired mid-drag, clean up
/// pending presses released off-entity, and handle `Escape` cancellation.
pub(crate) fn finish_pointer_input<S: Clone + Send + Sync + 'static>(
    mut events: MessageReader<PointerInput>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut input_state: ResMut<DragInputState<S>>,
    mut model: ResMut<DragModel<S>>,
) {
    let missed_move = !model.has_frame_capture();
    for event in events.read() {
        if input_state.suppressed_pointer == Some(event.pointer_id)
            && matches!(
                event.action,
                PointerAction::Release(PointerButton::Primary) | PointerAction::Cancel
            )
        {
            input_state.suppressed_pointer = None;
        }
        if input_state.active_pointer == Some(event.pointer_id) && !model.is_click_locked() {
            match event.action {
                PointerAction::Move { .. } if missed_move && model.is_dragging() => {
                    if let Some(camera) = model.drag_camera()
                        && let Some(ray) = pointer_ray(&cameras, camera, event.location.position)
                    {
                        model.drive(ray);
                    }
                }
                PointerAction::Release(PointerButton::Primary) => {
                    if model.is_dragging() {
                        model.drop_drag();
                    } else {
                        model.cancel_pending();
                    }
                    input_state.active_pointer = None;
                }
                PointerAction::Cancel => {
                    if model.is_dragging() {
                        model.cancel_drag();
                    } else {
                        model.cancel_pending();
                    }
                    input_state.active_pointer = None;
                }
                _ => {}
            }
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
        input_state.slop_pointer = None;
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
    if input_state.slop_pointer.is_some() {
        input_state.slop_pointer = None;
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
    input_cfg: ResolvedInputConfig<S>,
    mut input_state: ResMut<DragInputState<S>>,
    mut model: ResMut<DragModel<S>>,
) {
    if !is_plugin_active(active) {
        return;
    }
    if press.button != PointerButton::Primary {
        return;
    }
    if input_state.is_touch_suppressed(press.pointer.id)
        || input_state.slop_pointer == Some(press.pointer.id)
    {
        return;
    }
    let plane = input_cfg.drag_plane();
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
    if input_state.is_touch_suppressed(click.pointer.id)
        || input_state.slop_pointer == Some(click.pointer.id)
    {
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
    if !is_plugin_active(active)
        || input_state.is_touch_suppressed(start.pointer.id)
        || input_state.slop_pointer == Some(start.pointer.id)
    {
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
    if !is_plugin_active(active)
        || input_state.is_touch_suppressed(drag.pointer.id)
        || input_state.slop_pointer == Some(drag.pointer.id)
    {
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
    if !is_plugin_active(active)
        || input_state.is_touch_suppressed(end.pointer.id)
        || input_state.slop_pointer == Some(end.pointer.id)
    {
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
                DragLifecycleEvent::started(NodeId::from("knob"), Switch::Off),
                DragLifecycleEvent::committed(
                    NodeId::from("knob"),
                    Switch::Off,
                    Switch::On,
                    false,
                ),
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
                DragLifecycleEvent::started(NodeId::from("knob"), Switch::Off),
                DragLifecycleEvent::cancelled(NodeId::from("knob"), Switch::Off),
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
            vec![DragLifecycleEvent::cancelled(
                NodeId::from("knob"),
                Switch::Off,
            )]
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

    fn headless_custom_app<S: Clone + Send + Sync + 'static>(
        plugin: DraggablePlugin<S>,
    ) -> App {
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
        .add_plugins(plugin.with_transition_duration(0.0));

        app.world_mut()
            .spawn((Camera3d::default(), Transform::from_xyz(0.0, 0.0, 10.0)));
        app.finish();
        app.cleanup();
        for _ in 0..4 {
            app.update();
        }
        app
    }

    #[test]
    fn per_node_hit_slop_px_lets_mouse_grab_thin_handle_without_inflating_neighbors() {
        #[derive(Clone, Copy, PartialEq, Debug)]
        struct Handles {
            thin_on: bool,
            neighbor_on: bool,
        }

        let initial = Handles {
            thin_on: false,
            neighbor_on: false,
        };
        let mut app = headless_custom_app(DraggablePlugin::new(initial, |state: &Handles| {
            let thin_x = if state.thin_on { 0.0 } else { -2.5 };
            let neighbor_x = if state.neighbor_on { 4.0 } else { 2.5 };
            let thin_toggled = Handles {
                thin_on: !state.thin_on,
                ..*state
            };
            let neighbor_toggled = Handles {
                neighbor_on: !state.neighbor_on,
                ..*state
            };
            let current = *state;
            View::new()
                .with(
                    ViewNode::rectangle("thin-divider", Vec2::new(0.03, 2.0))
                        .at_xy(Vec2::new(thin_x, 0.0))
                        .with_hit_slop_px(24.0)
                        .draggable(move || between([current, thin_toggled])),
                )
                .with(
                    ViewNode::rectangle("neighbor-divider", Vec2::new(0.03, 2.0))
                        .at_xy(Vec2::new(neighbor_x, 0.0))
                        .draggable(move || between([current, neighbor_toggled])),
                )
        }));

        // 12px off the neighbor (no hit_slop_px, global mouse_px == 0) must NOT grab.
        let neighbor_center = screen_pos_of(&mut app, Vec3::new(2.5, 0.0, 0.0));
        let neighbor_miss = neighbor_center + Vec2::new(12.0, 0.0);
        let neighbor_target = screen_pos_of(&mut app, Vec3::new(4.0, 0.0, 0.0));
        send_pointer(
            &mut app,
            neighbor_miss,
            PointerAction::Move {
                delta: neighbor_miss,
            },
        );
        send_pointer(
            &mut app,
            neighbor_miss,
            PointerAction::Press(PointerButton::Primary),
        );
        send_pointer(
            &mut app,
            neighbor_target,
            PointerAction::Move {
                delta: neighbor_target - neighbor_miss,
            },
        );
        send_pointer(
            &mut app,
            neighbor_target,
            PointerAction::Release(PointerButton::Primary),
        );
        assert!(
            !app.world().resource::<DragModel<Handles>>().state().neighbor_on,
            "neighbor without hit_slop_px must stay pixel-exact for mouse"
        );

        // 12px off the thin divider (hit_slop_px == 24) grabs and commits with PointerId::Mouse.
        let thin_center = screen_pos_of(&mut app, Vec3::new(-2.5, 0.0, 0.0));
        let thin_near_miss = thin_center + Vec2::new(12.0, 0.0);
        let thin_target = screen_pos_of(&mut app, Vec3::new(0.0, 0.0, 0.0));
        send_pointer(
            &mut app,
            thin_near_miss,
            PointerAction::Move {
                delta: thin_near_miss - neighbor_target,
            },
        );
        send_pointer(
            &mut app,
            thin_near_miss,
            PointerAction::Press(PointerButton::Primary),
        );
        assert!(
            app.world().resource::<DragModel<Handles>>().captures_pointer(),
            "mouse press within per-node hit_slop_px must capture"
        );
        send_pointer(
            &mut app,
            thin_target,
            PointerAction::Move {
                delta: thin_target - thin_near_miss,
            },
        );
        assert!(app.world().resource::<DragModel<Handles>>().is_dragging());
        send_pointer(
            &mut app,
            thin_target,
            PointerAction::Release(PointerButton::Primary),
        );
        assert!(app.world().resource::<DragModel<Handles>>().state().thin_on);
    }

    #[test]
    fn pointer_hit_slop_mouse_global_opt_out_and_escape_cancel() {
        #[derive(Clone, Copy, PartialEq, Debug)]
        struct Pair {
            a_on: bool,
            b_on: bool,
        }

        let initial = Pair {
            a_on: false,
            b_on: false,
        };
        let mut app = headless_custom_app(
            DraggablePlugin::new(initial, |state: &Pair| {
                let ax = if state.a_on { 0.0 } else { -2.5 };
                let bx = if state.b_on { 4.0 } else { 2.5 };
                let cur = *state;
                let next_a = Pair {
                    a_on: !state.a_on,
                    ..cur
                };
                let next_b = Pair {
                    b_on: !state.b_on,
                    ..cur
                };
                View::new()
                    .with(
                        ViewNode::rectangle("node-a", Vec2::new(0.04, 1.5))
                            .at_xy(Vec2::new(ax, 0.0))
                            .draggable(move || between([cur, next_a])),
                    )
                    .with(
                        ViewNode::rectangle("node-b", Vec2::new(0.04, 1.5))
                            .at_xy(Vec2::new(bx, 0.0))
                            .with_hit_slop_px(0.0)
                            .draggable(move || between([cur, next_b])),
                    )
            })
            .with_pointer_hit_slop(PointerHitSlop::new().with_mouse_px(28.0)),
        );

        // Node B opted out with hit_slop_px(0.0): clicking 14px away does NOT grab it.
        let b_miss = screen_pos_of(&mut app, Vec3::new(2.5, 0.0, 0.0)) + Vec2::new(14.0, 0.0);
        let b_target = screen_pos_of(&mut app, Vec3::new(4.0, 0.0, 0.0));
        send_pointer(&mut app, b_miss, PointerAction::Move { delta: b_miss });
        send_pointer(&mut app, b_miss, PointerAction::Press(PointerButton::Primary));
        send_pointer(
            &mut app,
            b_target,
            PointerAction::Move {
                delta: b_target - b_miss,
            },
        );
        send_pointer(
            &mut app,
            b_target,
            PointerAction::Release(PointerButton::Primary),
        );
        assert!(!app.world().resource::<DragModel<Pair>>().state().b_on);

        // Node A inherits global mouse_px(28.0): start slop drag, cancel via Escape, then drag again.
        let a_miss = screen_pos_of(&mut app, Vec3::new(-2.5, 0.0, 0.0)) + Vec2::new(14.0, 0.0);
        let a_target = screen_pos_of(&mut app, Vec3::new(0.0, 0.0, 0.0));
        send_pointer(
            &mut app,
            a_miss,
            PointerAction::Move {
                delta: a_miss - b_target,
            },
        );
        send_pointer(&mut app, a_miss, PointerAction::Press(PointerButton::Primary));
        send_pointer(
            &mut app,
            a_target,
            PointerAction::Move {
                delta: a_target - a_miss,
            },
        );
        assert!(app.world().resource::<DragModel<Pair>>().is_dragging());

        let window = app
            .world_mut()
            .query_filtered::<Entity, With<PrimaryWindow>>()
            .single(app.world())
            .expect("primary window");
        app.world_mut()
            .write_message(bevy::input::keyboard::KeyboardInput {
                key_code: KeyCode::Escape,
                logical_key: bevy::input::keyboard::Key::Escape,
                state: bevy::input::ButtonState::Pressed,
                text: None,
                repeat: false,
                window,
            });
        app.update();
        assert!(!app.world().resource::<DragModel<Pair>>().is_dragging());
        assert!(!app.world().resource::<DragModel<Pair>>().state().a_on);
        app.world_mut()
            .write_message(bevy::input::keyboard::KeyboardInput {
                key_code: KeyCode::Escape,
                logical_key: bevy::input::keyboard::Key::Escape,
                state: bevy::input::ButtonState::Released,
                text: None,
                repeat: false,
                window,
            });
        app.update();
        send_pointer(
            &mut app,
            a_target,
            PointerAction::Release(PointerButton::Primary),
        );

        // Clean follow-up slop drag succeeds and commits after Escape cleared slop_pointer.
        send_pointer(
            &mut app,
            a_miss,
            PointerAction::Move {
                delta: a_miss - a_target,
            },
        );
        send_pointer(&mut app, a_miss, PointerAction::Press(PointerButton::Primary));
        send_pointer(
            &mut app,
            a_target,
            PointerAction::Move {
                delta: a_target - a_miss,
            },
        );
        send_pointer(
            &mut app,
            a_target,
            PointerAction::Release(PointerButton::Primary),
        );
        assert!(app.world().resource::<DragModel<Pair>>().state().a_on);
    }

    #[test]
    fn exact_mesh_hits_beat_slop_on_overlapping_front_and_occluding_nodes() {
        #[derive(Clone, Copy, PartialEq, Debug)]
        struct Scene {
            front_moved: bool,
            thin_moved: bool,
            occluded_moved: bool,
        }

        let initial = Scene {
            front_moved: false,
            thin_moved: false,
            occluded_moved: false,
        };
        let mut app = headless_custom_app(DraggablePlugin::new(initial, |state: &Scene| {
            let cur = *state;
            let move_front = Scene {
                front_moved: true,
                ..cur
            };
            let move_thin = Scene {
                thin_moved: true,
                ..cur
            };
            let move_occluded = Scene {
                occluded_moved: true,
                ..cur
            };
            View::new()
                // Non-draggable background board behind everything (z = -1.0).
                .with(
                    ViewNode::rectangle("bg-board", Vec2::new(14.0, 8.0))
                        .at(Vec3::new(0.0, 0.0, -1.0)),
                )
                // Thin handle sitting in front of bg-board at x = -3.0, z = 0.0.
                .with(
                    ViewNode::rectangle("thin-over-bg", Vec2::new(0.04, 2.0))
                        .at(Vec3::new(if state.thin_moved { -1.5 } else { -3.0 }, 0.0, 0.0))
                        .with_hit_slop_px(30.0)
                        .draggable(move || between([cur, move_thin])),
                )
                // Overlapping front draggable node at x = 0.25, z = 0.5 directly adjacent to thin handle.
                .with(
                    ViewNode::rectangle("front-draggable", Vec2::new(1.2, 2.0))
                        .at(Vec3::new(if state.front_moved { 1.5 } else { 0.25 }, 0.0, 0.5))
                        .draggable(move || between([cur, move_front])),
                )
                // Thin handle behind front-draggable/occluder on the right at x = 3.0, z = 0.0.
                .with(
                    ViewNode::rectangle("occluded-thin", Vec2::new(0.04, 2.0))
                        .at(Vec3::new(if state.occluded_moved { 4.2 } else { 3.0 }, 0.0, 0.0))
                        .with_hit_slop_px(30.0)
                        .draggable(move || between([cur, move_occluded])),
                )
                // Closer non-draggable occluder panel sitting in front of occluded-thin at z = 1.0.
                .with(
                    ViewNode::rectangle("front-occluder", Vec2::new(1.2, 2.5))
                        .at(Vec3::new(3.0, 0.0, 1.0)),
                )
        }));

        // 1) Clicking 12px off thin-over-bg (directly over the farther non-draggable bg-board)
        // grabs thin-over-bg via slop because bg-board is behind it and not draggable.
        let thin_miss = screen_pos_of(&mut app, Vec3::new(-3.0, 0.0, 0.0)) + Vec2::new(12.0, 0.0);
        let thin_dest = screen_pos_of(&mut app, Vec3::new(-1.5, 0.0, 0.0));
        send_pointer(&mut app, thin_miss, PointerAction::Move { delta: thin_miss });
        send_pointer(&mut app, thin_miss, PointerAction::Press(PointerButton::Primary));
        send_pointer(
            &mut app,
            thin_dest,
            PointerAction::Move {
                delta: thin_dest - thin_miss,
            },
        );
        send_pointer(
            &mut app,
            thin_dest,
            PointerAction::Release(PointerButton::Primary),
        );
        assert!(app.world().resource::<DragModel<Scene>>().state().thin_moved);

        // 2) Clicking directly on front-draggable (exact hit) drags front-draggable, never slop.
        let front_px = screen_pos_of(&mut app, Vec3::new(0.25, 0.0, 0.5));
        let front_dest = screen_pos_of(&mut app, Vec3::new(1.5, 0.0, 0.5));
        send_pointer(
            &mut app,
            front_px,
            PointerAction::Move {
                delta: front_px - thin_dest,
            },
        );
        send_pointer(&mut app, front_px, PointerAction::Press(PointerButton::Primary));
        send_pointer(
            &mut app,
            front_dest,
            PointerAction::Move {
                delta: front_dest - front_px,
            },
        );
        send_pointer(
            &mut app,
            front_dest,
            PointerAction::Release(PointerButton::Primary),
        );
        assert!(app.world().resource::<DragModel<Scene>>().state().front_moved);

        // 3) Clicking on the closer front-occluder (z = 1.0) within 12px of occluded-thin (z = 0.0)
        // is blocked by the closer exact hit.
        let occ_px = screen_pos_of(&mut app, Vec3::new(3.0, 0.0, 1.0)) + Vec2::new(10.0, 0.0);
        let occ_dest = screen_pos_of(&mut app, Vec3::new(4.2, 0.0, 0.0));
        send_pointer(
            &mut app,
            occ_px,
            PointerAction::Move {
                delta: occ_px - front_dest,
            },
        );
        send_pointer(&mut app, occ_px, PointerAction::Press(PointerButton::Primary));
        send_pointer(
            &mut app,
            occ_dest,
            PointerAction::Move {
                delta: occ_dest - occ_px,
            },
        );
        send_pointer(
            &mut app,
            occ_dest,
            PointerAction::Release(PointerButton::Primary),
        );
        assert!(
            !app.world().resource::<DragModel<Scene>>().state().occluded_moved,
            "closer exact mesh hit must block slop hit on a node behind it"
        );
    }

    #[test]
    fn retiring_picked_child_mid_drag_keeps_driving_and_commits_on_release() {
        use crate::ops::{closest, drop_target, state};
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
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(16)))
        .add_plugins(
            DraggablePlugin::new(Switch::Off, |s| {
                let mut v = View::new().with(ViewNode::rectangle("target", Vec2::splat(2.0)).at_xy(Vec2::new(3.0, 0.0)));
                if *s == Switch::Off {
                    v.push(ViewNode::group("group").flat().at_xy(Vec2::new(-2.0, 0.0)).draggable(|| {
                        closest([drop_target("target", Switch::On), state(Switch::Off)]).with_floating()
                    }));
                    v.push(ViewNode::rectangle("child-box", Vec2::splat(1.8)).flat().with_parent("group"));
                }
                v
            })
            .with_rendering(crate::Rendering::Flat)
            .with_transition_duration(0.05),
        )
        .add_systems(Startup, |mut commands: Commands| {
            commands.spawn((Camera2d, Projection::Orthographic(OrthographicProjection {
                scaling_mode: bevy::camera::ScalingMode::FixedVertical { viewport_height: 10.0 },
                ..OrthographicProjection::default_2d()
            })));
        });
        app.finish();
        app.cleanup();
        for _ in 0..4 {
            app.update();
        }
        let from = screen_pos_of(&mut app, Vec3::new(-2.0, 0.0, 0.0));
        let over = screen_pos_of(&mut app, Vec3::new(3.0, 0.0, 0.0));
        send_pointer(&mut app, from + Vec2::X, PointerAction::Move { delta: Vec2::X });
        send_pointer(&mut app, from, PointerAction::Move { delta: -Vec2::X });
        send_pointer(&mut app, from, PointerAction::Press(PointerButton::Primary));
        send_pointer(&mut app, over, PointerAction::Move { delta: over - from });
        for _ in 0..8 {
            app.update();
        }
        assert!(app.world().resource::<crate::NodeEntities<Switch>>().get("child-box").is_none());
        send_pointer(&mut app, from, PointerAction::Move { delta: from - over });
        assert_eq!(app.world().resource::<DragModel<Switch>>().preview_drop_state(), Some(&Switch::Off));
        send_pointer(&mut app, over, PointerAction::Move { delta: over - from });
        for _ in 0..8 {
            app.update();
        }
        send_pointer(&mut app, over, PointerAction::Release(PointerButton::Primary));
        assert!(!app.world().resource::<DragModel<Switch>>().is_dragging());
        assert_eq!(*app.world().resource::<DragModel<Switch>>().state(), Switch::On);
    }
}
