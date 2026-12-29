//! The interface state together with the view that is currently shown.

use bevy::ecs::entity::Entity;
use bevy::ecs::resource::Resource;
use bevy::math::{Dir3, Vec3};
use bevy::prelude::Ray3d;

use crate::core::{DragBehavior, DragContext, EvalPass, Frame, NodeId, View, ViewFn};
use crate::space::{DragSpace, Pointer};
use crate::anim::transition::{DEFAULT_DURATION, Transition, pinned};

/// The default maximum number of chains per drag.
const DEFAULT_MAX_CHAINS: usize = 16;

/// A lifecycle event emitted by [`DragModel`] when a drag starts, commits, or is cancelled.
///
/// Event kinds strictly alternate `Started` -> (`Committed` | `Cancelled`). For chained drags,
/// `before` and `node` always reflect the state and node at the start of the gesture so
/// single-step undo/redo stays atomic.
#[derive(Clone, Debug, PartialEq)]
pub struct DragLifecycleEvent<S> {
    /// The draggable node that initiated the gesture.
    pub node: NodeId,
    /// The model state when the gesture began.
    pub before: S,
    /// What happened to the gesture.
    pub kind: DragLifecycleKind<S>,
}

/// The transition carried by a [`DragLifecycleEvent`].
#[derive(Clone, Debug, PartialEq)]
pub enum DragLifecycleKind<S> {
    /// A drag gesture began on `node` from state `before`.
    Started,
    /// A drag gesture finished and committed `after`.
    Committed {
        /// The final state committed by the gesture.
        after: S,
        /// Whether the drag chained into another drag at least once before committing.
        chained: bool,
    },
    /// A drag gesture was aborted via [`DragModel::cancel_drag`] or [`DragModel::set_state`].
    Cancelled,
}

impl<S> DragLifecycleEvent<S> {
    /// Creates a [`DragLifecycleKind::Started`] event.
    #[must_use]
    pub fn started(node: NodeId, before: S) -> Self {
        Self {
            node,
            before,
            kind: DragLifecycleKind::Started,
        }
    }

    /// Creates a [`DragLifecycleKind::Committed`] event.
    #[must_use]
    pub fn committed(node: NodeId, before: S, after: S, chained: bool) -> Self {
        Self {
            node,
            before,
            kind: DragLifecycleKind::Committed { after, chained },
        }
    }

    /// Creates a [`DragLifecycleKind::Cancelled`] event.
    #[must_use]
    pub fn cancelled(node: NodeId, before: S) -> Self {
        Self {
            node,
            before,
            kind: DragLifecycleKind::Cancelled,
        }
    }
}

/// Parameters for starting a drag session, captured either from a pointer press or headless API.
struct PendingDrag {
    node: NodeId,
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    camera: Option<Entity>,
    /// The space of the drag, with a camera-facing space already fixed to a plane.
    space: DragSpace,
    /// Where the press landed in the space.
    point: Vec3,
    /// Whether releasing without moving promotes this press into a click-locked drag.
    click_lock: bool,
}

impl PendingDrag {
    fn headless(node: NodeId, space: DragSpace, point: Vec3) -> Self {
        Self {
            node,
            camera: None,
            space,
            point,
            click_lock: false,
        }
    }
}

/// A drag in progress.
struct Session<S> {
    node: NodeId,
    /// The draggable node that initiated the gesture (preserved across chains).
    start_node: NodeId,
    /// The model state when the gesture began (preserved across chains).
    gesture_start_state: S,
    /// Whether `follow_chains` followed at least one chain during this session.
    chained: bool,
    /// Whether this session stays active without holding the pointer button until the next click.
    click_locked: bool,
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    camera: Option<Entity>,
    behavior: DragBehavior<S>,
    space: DragSpace,
    grab_offset: Vec3,
    /// Most recent pointer sample delivered to `drive_pointer`, if any.
    last_pointer: Option<Pointer>,
    drop_state: S,
    /// How long the animation after a drop takes; `None` uses the model's default.
    drop_transition: Option<f32>,
    /// The branch of the last frame.
    branch: Option<u64>,
    /// Full view rendered for the active branch's `drop_state` (preserving `with_scene`
    /// factories that cloned preview frames from `ops::state` omit).
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    settled: View<S>,
    /// A running blend after the branch changed; its target is the latest frame's view.
    blend: Option<Transition<S>>,
}

/// Monotonic per-frame pointer and cancellation state cleared at the end of the frame in `Last`.
///
/// States advance only upward (`Idle < Pointer < Cancelled < EscapeCancelled`), so invalid
/// combinations (such as `cancelled` without `pointer`, or `escape` without `cancelled`) cannot
/// be represented.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FrameCapture {
    #[default]
    Idle,
    Pointer,
    Cancelled,
    EscapeCancelled,
}

impl FrameCapture {
    fn mark_pointer(&mut self) {
        if matches!(self, Self::Idle) {
            *self = Self::Pointer;
        }
    }

    fn mark_cancelled(&mut self) {
        if matches!(self, Self::Idle | Self::Pointer) {
            *self = Self::Cancelled;
        }
    }

    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    fn mark_escape_cancelled(&mut self) {
        *self = Self::EscapeCancelled;
    }

    fn pointer(self) -> bool {
        !matches!(self, Self::Idle)
    }

    fn cancelled(self) -> bool {
        matches!(self, Self::Cancelled | Self::EscapeCancelled)
    }

    fn escape(self) -> bool {
        matches!(self, Self::EscapeCancelled)
    }

    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    fn any(self) -> bool {
        !matches!(self, Self::Idle)
    }

    fn clear(&mut self) {
        *self = Self::Idle;
    }
}

/// The state of a draggable interface, the view that is currently shown, and the drag in
/// progress, if any.
///
/// `DraggablePlugin` inserts it as a resource. Read the state with
/// [`state`](Self::state); change it from game logic with [`set_state`](Self::set_state) or
/// update orthogonal background fields with [`patch_state`](Self::patch_state).
#[derive(Resource)]
pub struct DragModel<S: Send + Sync + 'static> {
    state: S,
    view_fn: ViewFn<S>,
    shown: View<S>,
    pending: Option<PendingDrag>,
    session: Option<Session<S>>,
    transition: Option<Transition<S>>,
    transition_duration: f32,
    /// How many times one pointer position may chain into a new drag before the engine stops.
    max_chains: usize,
    /// Default click-lock setting for nodes whose `click_lock` is `None`.
    click_lock: bool,
    /// Per-frame pointer/cancel/escape flags; cleared in `Last`.
    frame_capture: FrameCapture,
    events: Vec<DragLifecycleEvent<S>>,
}

/// Construction options passed from `DraggablePlugin` to [`DragModel`].
#[cfg_attr(not(feature = "pbr"), allow(dead_code))]
pub(crate) struct DragModelConfig {
    pub(crate) click_lock: bool,
    pub(crate) transition_duration: Option<f32>,
    pub(crate) max_chains: Option<usize>,
}

impl<S: Clone + Send + Sync + 'static> DragModel<S> {
    /// Creates a model that shows `state` rendered with `view_fn`.
    pub fn new(state: S, view_fn: impl Fn(&S) -> View<S> + Clone + Send + Sync + 'static) -> Self {
        Self::with_view_fn(state, ViewFn::new(view_fn))
    }

    /// Creates a model that shows `state` rendered with a pass-aware `view_fn`.
    pub fn new_with_pass(
        state: S,
        view_fn: impl Fn(&S, EvalPass) -> View<S> + Clone + Send + Sync + 'static,
    ) -> Self {
        Self::with_view_fn(state, ViewFn::with_pass(view_fn))
    }

    /// Creates a model that shows `state` rendered with a pre-built [`ViewFn`].
    pub fn with_view_fn(state: S, view_fn: ViewFn<S>) -> Self {
        Self::from_view_fn_with_config(
            state,
            view_fn,
            DragModelConfig {
                click_lock: false,
                transition_duration: None,
                max_chains: None,
            },
        )
    }

    pub(crate) fn from_view_fn_with_config(
        state: S,
        view_fn: ViewFn<S>,
        config: DragModelConfig,
    ) -> Self {
        let shown = view_fn.call_in(&state, EvalPass::Settled);
        Self {
            state,
            view_fn,
            shown,
            pending: None,
            session: None,
            transition: None,
            transition_duration: config
                .transition_duration
                .map_or(DEFAULT_DURATION, |seconds| seconds.max(0.0)),
            max_chains: config
                .max_chains
                .map_or(DEFAULT_MAX_CHAINS, |max| max.max(1)),
            click_lock: config.click_lock,
            frame_capture: FrameCapture::default(),
            events: Vec::new(),
        }
    }

    /// Sets how many times one pointer position may chain into a new drag before the engine stops.
    /// The default is 16, which covers deeply nested chaining without looping indefinitely.
    pub fn set_max_chains(&mut self, max: usize) {
        self.max_chains = max.max(1);
    }

    /// Enables or disables optional-hold (click-lock) dragging by default for nodes that do not
    /// override it via [`ViewNode::with_click_lock`](crate::ViewNode::with_click_lock).
    pub fn set_click_lock(&mut self, enabled: bool) {
        self.click_lock = enabled;
    }

    /// Whether optional-hold (click-lock) dragging is enabled by default on this model.
    #[must_use]
    pub fn click_lock(&self) -> bool {
        self.click_lock
    }

    /// The current state. While a drag is in progress this is the state the drag started from.
    pub fn state(&self) -> &S {
        &self.state
    }

    /// Replaces the state, cancelling any drag in progress.
    pub fn set_state(&mut self, state: S) {
        let had_pending = self.pending.take().is_some();
        let had_session = if let Some(session) = self.session.take() {
            self.events.push(DragLifecycleEvent::cancelled(
                session.start_node,
                session.gesture_start_state,
            ));
            true
        } else {
            false
        };
        if had_pending || had_session {
            self.frame_capture.mark_pointer();
        }
        self.transition = None;
        self.shown = self.view_fn.call_in(&state, EvalPass::Settled);
        self.state = state;
    }

    /// Applies an orthogonal background state update without cancelling an active press, drag, or
    /// drop transition, and without emitting [`DragLifecycleKind::Cancelled`].
    ///
    /// When a drag is in progress, `patch` is applied to [`state`](Self::state), the gesture's
    /// recorded `before` state, and `drop_state`, and the active drag spec is recompiled and
    /// re-evaluated at the latest pointer position so subsequent pointer moves and commits
    /// preserve the patched fields.
    pub fn patch_state(&mut self, mut patch: impl FnMut(&mut S)) {
        patch(&mut self.state);
        if let Some(session) = self.session.as_mut() {
            patch(&mut session.gesture_start_state);
            patch(&mut session.drop_state);
            let base = self
                .view_fn
                .call_in(&self.state, EvalPass::InteractiveDrag);
            let recompiled = if let Some(spec) =
                base.get(&session.node).and_then(|n| n.drag_spec(&self.state))
            {
                let context = DragContext::with_view_fn(
                    self.view_fn.clone(),
                    session.node.clone(),
                    self.state.clone(),
                )
                .with_grab_offset(session.grab_offset)
                .with_space(session.space.clone());
                session.behavior = spec.compile(&context);
                true
            } else {
                false
            };
            if let Some(pointer) = session.last_pointer {
                let mut frame =
                    (session.behavior)(pointer.moved_to(pointer.point - session.grab_offset));
                frame.upgrade_interactive(&self.view_fn);
                let mut preview_state = frame.take_preview_state();
                if !recompiled {
                    patch(&mut frame.drop_state);
                    if let Some(preview_state) = preview_state.as_mut() {
                        patch(preview_state);
                    }
                }
                session.drop_state = frame.drop_state;
                session.drop_transition = frame.drop_transition;
                session.branch = Some(frame.branch);
                let scene_state = preview_state.as_ref().unwrap_or(&session.drop_state);
                session.settled = self
                    .view_fn
                    .call_in(scene_state, EvalPass::InteractiveDrag);
                if let Some(blend) = session.blend.as_mut() {
                    self.shown = blend.retarget_pinned(frame.view, &session.node);
                } else {
                    self.shown = frame.view;
                }
            } else {
                session.settled = self
                    .view_fn
                    .call_in(&session.drop_state, EvalPass::InteractiveDrag);
                if let Some(blend) = session.blend.as_mut() {
                    self.shown = blend.retarget_pinned(base, &session.node);
                } else {
                    self.shown = base;
                }
            }
            return;
        }
        let target = self.view_fn.call_in(&self.state, EvalPass::Settled);
        if let Some(transition) = self.transition.as_mut() {
            self.shown = transition.retarget_view(target);
        } else {
            self.shown = target;
        }
    }

    /// Replaces the state (cancelling any active drag) and discards the resulting cancellation
    /// event so history undo/redo/checkpoint operations do not emit stale lifecycle noise.
    pub(crate) fn replace_state_silently(&mut self, state: S) {
        self.set_state(state);
        self.events.clear();
    }

    /// Drains all queued lifecycle events and passes each one to `visit` in emission order.
    pub(crate) fn for_each_event(&mut self, mut visit: impl FnMut(&DragLifecycleEvent<S>)) {
        for event in std::mem::take(&mut self.events) {
            visit(&event);
        }
    }

    /// Read-only view of queued [`DragLifecycleEvent`]s in emission order without draining them.
    #[must_use]
    pub fn events(&self) -> &[DragLifecycleEvent<S>] {
        &self.events
    }

    /// Returns and clears all queued [`DragLifecycleEvent`]s in emission order.
    pub fn drain_events(&mut self) -> Vec<DragLifecycleEvent<S>> {
        std::mem::take(&mut self.events)
    }

    /// The state the active drag would commit if dropped right now, or `None` when idle.
    #[must_use]
    pub fn preview_drop_state(&self) -> Option<&S> {
        self.session.as_ref().map(|session| &session.drop_state)
    }

    /// The view that should be on screen right now.
    pub fn view(&self) -> &View<S> {
        &self.shown
    }

    /// The view used for interactive hit-testing: the drop-transition target when transitioning,
    /// otherwise the shown view.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn interactive_view(&self) -> &View<S> {
        Transition::resolve_target(self.transition.as_ref(), &self.shown)
    }

    /// The view that the one on screen settles on: the target of the drop animation that is
    /// running, the full view of the active drag branch's drop state, or the view on screen when
    /// idle. The scenes of the nodes are read from it, since blended or cloned preview views carry
    /// none.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn settled_view(&self) -> &View<S> {
        if let Some(transition) = self.transition.as_ref() {
            Transition::resolve_target(Some(transition), &self.shown)
        } else if let Some(session) = self.session.as_ref() {
            &session.settled
        } else {
            &self.shown
        }
    }

    /// Sets how long the animation after a drop takes. Zero snaps instantly.
    pub fn set_transition_duration(&mut self, seconds: f32) {
        self.transition_duration = seconds.max(0.0);
    }

    /// Whether the view is animating, either towards the state a drag was dropped on or between
    /// branches of the drag in progress.
    pub fn is_transitioning(&self) -> bool {
        self.transition.is_some()
            || self
                .session
                .as_ref()
                .is_some_and(|session| session.blend.is_some())
    }

    /// Advances the drop animation by `seconds`.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn advance_transition(&mut self, seconds: f32) {
        if let Some(session) = self.session.as_mut()
            && let Some(blend) = session.blend.as_mut()
        {
            let (shown, finished) = blend.step_pinned(seconds, &session.node);
            self.shown = shown;
            if finished {
                session.blend = None;
            }
            return;
        }
        let Some(transition) = self.transition.as_mut() else {
            return;
        };
        let (shown, finished) = transition.step_view(seconds, || {
            self.view_fn.call_in(&self.state, EvalPass::Settled)
        });
        self.shown = shown;
        if finished {
            self.transition = None;
        }
    }

    /// Whether a drag is in progress.
    pub fn is_dragging(&self) -> bool {
        self.session.is_some()
    }

    /// Whether an active drag is locked without holding the pointer button (click-to-grab →
    /// move → click-to-drop).
    #[must_use]
    pub fn is_click_locked(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.click_locked)
    }

    /// Whether the drag system currently owns the pointer: during a pending press, throughout an
    /// active held or click-locked drag, and on the frame a press or drag finishes or cancels.
    ///
    /// Camera controllers running alongside `DraggablePlugin` should check this so camera motion
    /// never drifts during a drag or on its release frame.
    #[must_use]
    pub fn captures_pointer(&self) -> bool {
        self.pending.is_some() || self.session.is_some() || self.frame_capture.pointer()
    }

    /// Whether an active drag was cancelled on the current frame (either programmatically via
    /// [`cancel_drag`](Self::cancel_drag) or via `Escape`). Cleared in `Last` without waking
    /// change detection.
    #[must_use]
    pub fn cancelled_this_frame(&self) -> bool {
        self.frame_capture.cancelled()
    }

    /// Whether `KeyCode::Escape` was consumed to cancel an active drag on the current frame.
    ///
    /// Layered `Escape` handlers in `Update` (e.g., cancel drag → close overlay → clear selection)
    /// should check this flag and skip handling `Escape` when it returns `true`. Cleared in `Last`
    /// without waking `DragModel` change detection.
    #[must_use]
    pub fn consumed_escape(&self) -> bool {
        self.frame_capture.escape()
    }

    /// Clears the per-frame release/cancel flags backing [`captures_pointer`](Self::captures_pointer),
    /// [`cancelled_this_frame`](Self::cancelled_this_frame), and
    /// [`consumed_escape`](Self::consumed_escape).
    ///
    /// `DraggablePlugin` calls this automatically in `Last` each frame; standalone headless tests
    /// can call it directly to advance past the release/cancel frame.
    pub fn clear_pointer_capture(&mut self) {
        self.frame_capture.clear();
    }

    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn has_frame_capture(&self) -> bool {
        self.frame_capture.any()
    }

    /// The [`DragSpace`] of the active drag session, or `None` when idle.
    #[must_use]
    pub fn active_space(&self) -> Option<DragSpace> {
        self.session.as_ref().map(|session| session.space.clone())
    }

    /// Updates the [`DragSpace`] of the active drag mid-session (for example, locking a planar
    /// drag onto an axis when a modifier key is held and releasing back to the plane).
    ///
    /// Re-projects `grab_offset` so the dragged target stays continuous at the current pointer
    /// without jumping or dropping the session, and re-evaluates `last_pointer` if present.
    ///
    /// Returns `false` without mutating state when idle, when `space` is [`DragSpace::Screen`]
    /// (which must be fixed to a plane first), or when the projected point is non-finite.
    pub fn set_active_space(&mut self, space: DragSpace) -> bool {
        if matches!(space, DragSpace::Screen) || !space.origin().is_finite() {
            return false;
        }
        let Some(session) = self.session.as_ref() else {
            return false;
        };
        let last_pointer = session.last_pointer;
        let old_grab_offset = session.grab_offset;
        let node = session.node.clone();

        if let Some(last) = last_pointer {
            let old_target = last.point - old_grab_offset;
            let new_point = space
                .resolve(last.ray)
                .unwrap_or_else(|| space.project_point(last.point));
            if !new_point.is_finite() {
                return false;
            }
            let new_grab_offset = new_point - old_target;
            if !new_grab_offset.is_finite() {
                return false;
            }
            let session = self.session.as_mut().expect("session checked above");
            session.space = space;
            session.grab_offset = new_grab_offset;
            self.drive_pointer(Pointer {
                ray: last.ray,
                point: new_point,
            });
            return true;
        }

        let anchor = self.shown.world_position(&node).or_else(|| {
            self.view_fn
                .call_in(&self.state, EvalPass::Probe)
                .world_position(&node)
        });
        let new_grab_offset = if let Some(anchor) = anchor {
            let old_point = anchor + old_grab_offset;
            let projected = space.project_point(old_point);
            if !projected.is_finite() {
                return false;
            }
            projected - anchor
        } else {
            old_grab_offset
        };
        if !new_grab_offset.is_finite() {
            return false;
        }
        let session = self.session.as_mut().expect("session checked above");
        session.space = space;
        session.grab_offset = new_grab_offset;
        true
    }

    /// The id of the node being dragged.
    pub fn dragged_node(&self) -> Option<&str> {
        self.session.as_ref().map(|session| session.node.as_ref())
    }

    /// Remembers a press so that a following drag can start. Returns whether a node can be
    /// dragged.
    ///
    /// The node is `hint`, the node the picking backend reported, or the nearest node that `ray`
    /// hits (see [`View::hit_test_in`]) when the view has no node `hint`. Only nodes whose render
    /// layer `visible` accepts can be hit, which keeps a HUD camera and a scene camera from
    /// picking each other's nodes. A node that is not draggable gives way to its nearest
    /// draggable ancestor. The drag happens in the space of that node, or in `default_space` when
    /// it has none; a camera-facing space is fixed to the plane through the node that faces
    /// against `camera_forward`.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn press(
        &mut self,
        hint: &str,
        camera: Entity,
        ray: Ray3d,
        camera_forward: Dir3,
        default_space: DragSpace,
        visible: impl Fn(usize) -> bool,
    ) -> bool {
        let interactive = Transition::resolve_target(self.transition.as_ref(), &self.shown);
        let picked = if interactive.get(hint).is_some() {
            interactive.draggable_ancestor(hint)
        } else {
            interactive
                .hit_test_in(ray, visible)
                .and_then(|hit| interactive.draggable_ancestor(&hit.id))
        }
        .filter(|_| self.session.is_none());
        self.pending = picked.map(|node| {
            let home = interactive.world_position(&node.id).unwrap_or(Vec3::ZERO);
            let space = node
                .drag_space
                .clone()
                .unwrap_or_else(|| default_space.clone())
                .fixed(camera_forward, home);
            let point = space
                .resolve(ray)
                .unwrap_or_else(|| space.project_point(home));
            PendingDrag {
                node: node.id.clone(),
                camera: Some(camera),
                space,
                point,
                click_lock: node.click_lock.unwrap_or(self.click_lock),
            }
        });
        self.pending.is_some()
    }

    /// Clears any leftover pending press (for example when released off-entity or cancelled) and
    /// marks the pointer as captured for the release frame.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn cancel_pending(&mut self) -> bool {
        if self.pending.take().is_some() {
            self.frame_capture.mark_pointer();
            true
        } else {
            false
        }
    }

    /// The node of the pending press.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn pending_node(&self) -> Option<&str> {
        self.pending.as_ref().map(|pending| pending.node.as_ref())
    }

    /// The camera of the pending press.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn pending_camera(&self) -> Option<Entity> {
        self.pending.as_ref().and_then(|pending| pending.camera)
    }

    /// Compiles the drag spec for `start` and begins a session.
    /// Emits [`DragLifecycleKind::Started`] on success.
    fn begin_session(&mut self, start: PendingDrag) -> bool {
        if self.session.is_some() {
            return false;
        }
        let base = self
            .view_fn
            .call_in(&self.state, EvalPass::InteractiveDrag);
        let Some(spec) = base.get(&start.node).and_then(|n| n.drag_spec(&self.state)) else {
            return false;
        };
        let grab_offset = self
            .shown
            .world_position(&start.node)
            .or_else(|| base.world_position(&start.node))
            .map_or(Vec3::ZERO, |anchor| {
                start.point - start.space.project_point(anchor)
            });
        let context = DragContext::with_view_fn(
            self.view_fn.clone(),
            start.node.clone(),
            self.state.clone(),
        )
        .with_grab_offset(grab_offset)
        .with_space(start.space.clone());
        let behavior = spec.compile(&context);
        let before = self.state.clone();
        let settled = if self.transition.take().is_some() {
            self.shown = pinned(base, &self.shown, &start.node);
            self.view_fn
                .call_in(&self.state, EvalPass::InteractiveDrag)
        } else {
            base
        };
        self.events
            .push(DragLifecycleEvent::started(start.node.clone(), before.clone()));
        self.session = Some(Session {
            node: start.node.clone(),
            start_node: start.node,
            gesture_start_state: before.clone(),
            chained: false,
            click_locked: start.click_lock,
            camera: start.camera,
            behavior,
            space: start.space,
            grab_offset,
            last_pointer: None,
            drop_state: before,
            drop_transition: None,
            branch: None,
            settled,
            blend: None,
        });
        true
    }

    /// Turns the pending press into a drag. Returns the camera the pointer is projected through.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn start_drag(&mut self) -> Option<Entity> {
        let mut pending = self.pending.take()?;
        let camera = pending.camera;
        pending.click_lock = false;
        if self.begin_session(pending) {
            camera
        } else {
            self.frame_capture.mark_pointer();
            None
        }
    }

    /// Starts a headless drag on `node` (or its nearest draggable ancestor) at `space_point`,
    /// using the node's own [`DragSpace`] or [`DragSpace::default`].
    ///
    /// Returns `false` without mutating state if a drag is already in progress, `space_point`
    /// is non-finite, or `node` has no draggable ancestor with an active spec.
    pub fn begin_drag(&mut self, node: &str, space_point: Vec3) -> bool {
        self.begin_drag_in(node, space_point, DragSpace::default())
    }

    /// Starts a headless drag on `node` (or its nearest draggable ancestor) at `space_point`,
    /// falling back to `default_space` when the node does not specify a [`DragSpace`].
    ///
    /// A [`DragSpace::Screen`] space is fixed to the plane through the node facing `+Z`
    /// (`camera_forward = Dir3::NEG_Z`). Returns `false` without mutating state if a drag is
    /// already in progress, `space_point` is non-finite, or `node` has no draggable ancestor
    /// with an active spec.
    pub fn begin_drag_in(
        &mut self,
        node: &str,
        space_point: Vec3,
        default_space: DragSpace,
    ) -> bool {
        if self.session.is_some() || !space_point.is_finite() {
            return false;
        }
        let interactive = Transition::resolve_target(self.transition.as_ref(), &self.shown);
        let Some(picked) = interactive.draggable_ancestor(node) else {
            return false;
        };
        let picked_id = picked.id.clone();
        let home = interactive.world_position(&picked_id).unwrap_or(Vec3::ZERO);
        let space = picked
            .drag_space
            .clone()
            .unwrap_or(default_space)
            .fixed(Dir3::NEG_Z, home);
        let point = space.project_point(space_point);
        if !point.is_finite() {
            return false;
        }
        if self.begin_session(PendingDrag::headless(picked_id, space, point)) {
            self.pending = None;
            true
        } else {
            false
        }
    }

    /// The camera of the drag in progress, if it was started by pointer picking.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn drag_camera(&self) -> Option<Entity> {
        self.session.as_ref().and_then(|session| session.camera)
    }

    /// Updates the preview for a new pointer ray. A ray that does not reach the space of the
    /// drag keeps the last frame.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn drive(&mut self, ray: Ray3d) {
        let Some(point) = self
            .session
            .as_ref()
            .and_then(|session| session.space.resolve(ray))
        else {
            return;
        };
        self.frame_capture.mark_pointer();
        self.drive_pointer(Pointer { ray, point });
    }

    /// Updates the active drag preview to `space_point` (projected into the drag's [`DragSpace`]).
    ///
    /// Returns `false` without mutating state if no drag is in progress or `space_point` is
    /// non-finite.
    pub fn update_drag(&mut self, space_point: Vec3) -> bool {
        if !space_point.is_finite() {
            return false;
        }
        let Some(point) = self
            .session
            .as_ref()
            .map(|session| session.space.project_point(space_point))
        else {
            return false;
        };
        if !point.is_finite() {
            return false;
        }
        self.drive_pointer(Pointer::at(point));
        true
    }

    /// Evaluates the active drag behavior at `pointer`, follows any requested chains, and updates
    /// the preview view and branch blend.
    fn drive_pointer(&mut self, pointer: Pointer) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        session.last_pointer = Some(pointer);
        let first = (session.behavior)(pointer.moved_to(pointer.point - session.grab_offset));
        let Chained {
            mut frame,
            followed,
            transition: chain_transition,
        } = follow_chains(
            &self.view_fn,
            session,
            &mut self.state,
            pointer,
            first,
            self.max_chains,
        );
        frame.upgrade_interactive(&self.view_fn);
        let preview_state = frame.take_preview_state();
        session.chained |= followed;
        session.drop_state = frame.drop_state;
        session.drop_transition = frame.drop_transition;
        let first_frame = session.branch.is_none();
        let switched = followed || session.branch.is_some_and(|branch| branch != frame.branch);
        session.branch = Some(frame.branch);
        if first_frame || switched {
            let scene_state = preview_state.as_ref().unwrap_or(&session.drop_state);
            session.settled = self
                .view_fn
                .call_in(scene_state, EvalPass::InteractiveDrag);
        }
        if switched {
            let duration = chain_transition
                .or(frame.branch_transition)
                .unwrap_or(self.transition_duration);
            session.blend = (duration > 0.0)
                .then(|| Transition::new(self.shown.clone(), frame.view.clone(), duration));
            self.shown = match session.blend.as_ref() {
                Some(blend) => blend.current_pinned(&session.node),
                None => frame.view,
            };
        } else if let Some(blend) = session.blend.as_mut() {
            self.shown = blend.retarget_pinned(frame.view, &session.node);
        } else {
            self.shown = frame.view;
        }
    }

    /// Completes a press that was released without moving, a click: in standard mode the node is
    /// dragged and dropped on the spot; in click-lock mode the press promotes into a click-locked
    /// drag session that follows subsequent pointer moves until the next click.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn tap(&mut self, ray: Ray3d) -> bool {
        let Some(pending) = self.pending.take() else {
            return false;
        };
        let click_lock = pending.click_lock;
        if !self.begin_session(pending) {
            self.frame_capture.mark_pointer();
            return false;
        }
        self.drive(ray);
        if !click_lock {
            self.drop_drag();
        }
        true
    }

    /// Ends the active drag by committing its drop state.
    ///
    /// Returns `Some((before, after))` where `before` is the state when the gesture started
    /// (before any chained steps) and `after` is the newly committed state, or `None` if no
    /// drag is in progress. Emits [`DragLifecycleKind::Committed`] on commit.
    pub fn commit_drag(&mut self) -> Option<(S, S)> {
        let session = self.session.take()?;
        self.pending = None;
        self.frame_capture.mark_pointer();
        let before = session.gesture_start_state;
        let after = session.drop_state;
        self.state = after.clone();
        let target = self.view_fn.call_in(&self.state, EvalPass::Settled);
        let duration = session
            .drop_transition
            .map_or(self.transition_duration, |seconds| seconds.max(0.0));
        if duration > 0.0 {
            let from = self.shown.clone();
            self.transition = Some(Transition::new(from, target, duration));
        } else {
            self.shown = target;
        }
        self.events.push(DragLifecycleEvent::committed(
            session.start_node,
            before.clone(),
            after.clone(),
            session.chained,
        ));
        Some((before, after))
    }

    /// Cancels the active drag, rolling [`state`](Self::state) back to the pre-gesture state
    /// (including across any chained steps), rebuilding the view, clearing transitions, and
    /// emitting [`DragLifecycleKind::Cancelled`].
    ///
    /// Returns `false` without mutating state if no drag is in progress.
    pub fn cancel_drag(&mut self) -> bool {
        let Some(session) = self.session.take() else {
            return false;
        };
        self.pending = None;
        self.transition = None;
        self.frame_capture.mark_cancelled();
        let before = session.gesture_start_state;
        self.state = before.clone();
        self.shown = self.view_fn.call_in(&self.state, EvalPass::Settled);
        self.events
            .push(DragLifecycleEvent::cancelled(session.start_node, before));
        true
    }

    /// Cancels the active drag due to an `Escape` press, setting [`consumed_escape`](Self::consumed_escape).
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn cancel_drag_from_escape(&mut self) -> bool {
        if self.cancel_drag() {
            self.frame_capture.mark_escape_cancelled();
            true
        } else {
            false
        }
    }

    /// Ends the drag by switching to the state the last preview pointed at.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn drop_drag(&mut self) {
        self.pending = None;
        let _ = self.commit_drag();
    }
}

/// The outcome of [`follow_chains`].
struct Chained<S> {
    /// The frame to show.
    frame: Frame<S>,
    /// Whether the drag chained into a new one.
    followed: bool,
    /// The blend time the last chaining asked for.
    transition: Option<f32>,
}

/// Continues the drag from the state of every frame that asks for chaining: the state becomes
/// the new start state and the session carries on with the chosen node and spec. A request that
/// cannot be followed, because the node or its spec is missing, is dropped.
fn follow_chains<S: Clone + Send + Sync + 'static>(
    view_fn: &ViewFn<S>,
    session: &mut Session<S>,
    state: &mut S,
    pointer: Pointer,
    mut frame: Frame<S>,
    max_chains: usize,
) -> Chained<S> {
    let mut followed = false;
    let mut transition = None;
    for _ in 0..max_chains {
        let Some(chain) = frame.chain.take() else {
            break;
        };
        let new_state = frame.drop_state.clone();
        let node = chain.dragged.unwrap_or_else(|| session.node.clone());
        let view = view_fn.call_in(&new_state, EvalPass::InteractiveDrag);
        let Some(spec) = chain
            .follow
            .or_else(|| view.get(&node)?.drag_spec(&new_state))
        else {
            break;
        };
        let context = DragContext::with_view_fn(view_fn.clone(), node.clone(), new_state.clone())
            .with_grab_offset(session.grab_offset)
            .with_space(session.space.clone());
        session.behavior = spec.compile(&context);
        session.node = node;
        *state = new_state;
        followed = true;
        transition = chain.transition;
        frame = (session.behavior)(pointer.moved_to(pointer.point - session.grab_offset));
    }
    Chained {
        frame,
        followed,
        transition,
    }
}

#[cfg(test)]
mod tests;
