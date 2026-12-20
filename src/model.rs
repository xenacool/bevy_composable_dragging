//! The interface state together with the view that is currently shown.

use bevy::ecs::entity::Entity;
use bevy::ecs::resource::Resource;
use bevy::math::{Dir3, Vec3};
use bevy::prelude::Ray3d;

use crate::core::{DragBehavior, DragContext, Frame, NodeId, View, ViewFn};
use crate::space::{DragSpace, Pointer};
use crate::transition::{DEFAULT_DURATION, Transition, pinned};

/// The default maximum number of chains per drag.
const DEFAULT_MAX_CHAINS: usize = 16;

/// A lifecycle event emitted by [`DragModel`] when a drag starts, commits, or is cancelled.
///
/// Events strictly alternate `Started` → (`Committed` | `Cancelled`). For chained drags,
/// `before` and `node` always reflect the state and node at the start of the gesture so
/// single-step undo/redo stays atomic.
#[derive(Clone, Debug, PartialEq)]
pub enum DragLifecycleEvent<S> {
    /// A drag gesture began on `node` from state `before`.
    Started {
        /// The draggable node that initiated the gesture.
        node: NodeId,
        /// The model state when the gesture began.
        before: S,
    },
    /// A drag gesture finished and committed `after`.
    Committed {
        /// The draggable node that initiated the gesture.
        node: NodeId,
        /// The model state when the gesture began.
        before: S,
        /// The final state committed by the gesture.
        after: S,
        /// Whether the drag chained into another drag at least once before committing.
        chained: bool,
    },
    /// A drag gesture was aborted via [`DragModel::cancel_drag`] or [`DragModel::set_state`].
    Cancelled {
        /// The draggable node that initiated the gesture.
        node: NodeId,
        /// The model state when the gesture began.
        before: S,
    },
}

/// A pointer press that may turn into a drag.
#[cfg_attr(not(feature = "pbr"), allow(dead_code))]
struct PendingDrag {
    node: NodeId,
    camera: Entity,
    /// The space of the drag, with a camera-facing space already fixed to a plane.
    space: DragSpace,
    /// Where the press landed in the space.
    point: Vec3,
    /// Whether releasing without moving promotes this press into a click-locked drag.
    click_lock: bool,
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
    /// A running blend after the branch changed; its target is the latest frame's view.
    blend: Option<Transition<S>>,
}

/// Per-frame capture and cancellation flags cleared at the end of the frame in `Last`.
#[derive(Default)]
struct FrameCapture {
    pointer: bool,
    cancelled: bool,
    escape: bool,
}

impl FrameCapture {
    fn any(&self) -> bool {
        self.pointer || self.cancelled || self.escape
    }

    fn clear(&mut self) {
        self.pointer = false;
        self.cancelled = false;
        self.escape = false;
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
        Self::from_view_fn(state, ViewFn::new(view_fn))
    }

    pub(crate) fn from_view_fn(state: S, view_fn: ViewFn<S>) -> Self {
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
        let shown = view_fn.call(&state);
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
            self.events.push(DragLifecycleEvent::Cancelled {
                node: session.start_node,
                before: session.gesture_start_state,
            });
            true
        } else {
            false
        };
        if had_pending || had_session {
            self.frame_capture.pointer = true;
        }
        self.transition = None;
        self.shown = self.view_fn.call(&state);
        self.state = state;
    }

    /// Applies an orthogonal background state update without cancelling an active press, drag, or
    /// drop transition, and without emitting [`DragLifecycleEvent::Cancelled`].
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
            let base = self.view_fn.call(&self.state);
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
                if !recompiled {
                    patch(&mut frame.drop_state);
                }
                session.drop_state = frame.drop_state;
                session.drop_transition = frame.drop_transition;
                session.branch = Some(frame.branch);
                if let Some(blend) = session.blend.as_mut() {
                    self.shown = blend.retarget_pinned(frame.view, &session.node);
                } else {
                    self.shown = frame.view;
                }
            } else if let Some(blend) = session.blend.as_mut() {
                self.shown = blend.retarget_pinned(base, &session.node);
            } else {
                self.shown = base;
            }
            return;
        }
        let target = self.view_fn.call(&self.state);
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

    /// The view that the one on screen settles on: the target of the animation that is running,
    /// or the view on screen when none is. The scenes of the nodes are read from it, since a
    /// blend of two views carries none.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn settled_view(&self) -> &View<S> {
        let active = self
            .session
            .as_ref()
            .and_then(|session| session.blend.as_ref())
            .or(self.transition.as_ref());
        Transition::resolve_target(active, &self.shown)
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
        let (shown, finished) = transition.step_view(seconds, || self.view_fn.call(&self.state));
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
        self.pending.is_some() || self.session.is_some() || self.frame_capture.pointer
    }

    /// Whether an active drag was cancelled on the current frame (either programmatically via
    /// [`cancel_drag`](Self::cancel_drag) or via `Escape`). Cleared in `Last` without waking
    /// change detection.
    #[must_use]
    pub fn cancelled_this_frame(&self) -> bool {
        self.frame_capture.cancelled
    }

    /// Whether `KeyCode::Escape` was consumed to cancel an active drag on the current frame.
    ///
    /// Layered `Escape` handlers in `Update` (e.g., cancel drag → close overlay → clear selection)
    /// should check this flag and skip handling `Escape` when it returns `true`. Cleared in `Last`
    /// without waking `DragModel` change detection.
    #[must_use]
    pub fn consumed_escape(&self) -> bool {
        self.frame_capture.escape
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

        let anchor = self
            .shown
            .world_position(&node)
            .or_else(|| self.view_fn.call(&self.state).world_position(&node));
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
                camera,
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
            self.frame_capture.pointer = true;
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
        self.pending.as_ref().map(|pending| pending.camera)
    }

    /// Compiles the drag spec for `node` at `point` in `space` and starts a session.
    /// Emits [`DragLifecycleEvent::Started`] on success.
    fn begin_session(
        &mut self,
        node: NodeId,
        camera: Option<Entity>,
        space: DragSpace,
        point: Vec3,
        click_locked: bool,
    ) -> bool {
        if self.session.is_some() {
            return false;
        }
        let base = self.view_fn.call(&self.state);
        let Some(spec) = base.get(&node).and_then(|n| n.drag_spec(&self.state)) else {
            return false;
        };
        let grab_offset = self
            .shown
            .world_position(&node)
            .or_else(|| base.world_position(&node))
            .map_or(Vec3::ZERO, |anchor| point - space.project_point(anchor));
        let context =
            DragContext::with_view_fn(self.view_fn.clone(), node.clone(), self.state.clone())
                .with_grab_offset(grab_offset)
                .with_space(space.clone());
        let behavior = spec.compile(&context);
        let before = self.state.clone();
        if self.transition.take().is_some() {
            self.shown = pinned(base, &self.shown, &node);
        }
        self.events.push(DragLifecycleEvent::Started {
            node: node.clone(),
            before: before.clone(),
        });
        self.session = Some(Session {
            node: node.clone(),
            start_node: node,
            gesture_start_state: before.clone(),
            chained: false,
            click_locked,
            camera,
            behavior,
            space,
            grab_offset,
            last_pointer: None,
            drop_state: before,
            drop_transition: None,
            branch: None,
            blend: None,
        });
        true
    }

    /// Turns the pending press into a drag. Returns the camera the pointer is projected through.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn start_drag(&mut self) -> Option<Entity> {
        let pending = self.pending.take()?;
        if self.begin_session(
            pending.node,
            Some(pending.camera),
            pending.space,
            pending.point,
            false,
        ) {
            Some(pending.camera)
        } else {
            self.frame_capture.pointer = true;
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
        if self.begin_session(picked_id, None, space, point, false) {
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
            frame,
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
        session.chained |= followed;
        session.drop_state = frame.drop_state;
        session.drop_transition = frame.drop_transition;
        let switched = followed || session.branch.is_some_and(|branch| branch != frame.branch);
        session.branch = Some(frame.branch);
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
        if !self.begin_session(
            pending.node,
            Some(pending.camera),
            pending.space,
            pending.point,
            pending.click_lock,
        ) {
            self.frame_capture.pointer = true;
            return false;
        }
        self.drive(ray);
        if !pending.click_lock {
            self.drop_drag();
        }
        true
    }

    /// Ends the active drag by committing its drop state.
    ///
    /// Returns `Some((before, after))` where `before` is the state when the gesture started
    /// (before any chained steps) and `after` is the newly committed state, or `None` if no
    /// drag is in progress. Emits [`DragLifecycleEvent::Committed`] on commit.
    pub fn commit_drag(&mut self) -> Option<(S, S)> {
        let session = self.session.take()?;
        self.pending = None;
        self.frame_capture.pointer = true;
        let before = session.gesture_start_state;
        let after = session.drop_state;
        self.state = after.clone();
        let target = self.view_fn.call(&self.state);
        let duration = session
            .drop_transition
            .map_or(self.transition_duration, |seconds| seconds.max(0.0));
        if duration > 0.0 {
            let from = self.shown.clone();
            self.transition = Some(Transition::new(from, target, duration));
        } else {
            self.shown = target;
        }
        self.events.push(DragLifecycleEvent::Committed {
            node: session.start_node,
            before: before.clone(),
            after: after.clone(),
            chained: session.chained,
        });
        Some((before, after))
    }

    /// Cancels the active drag, rolling [`state`](Self::state) back to the pre-gesture state
    /// (including across any chained steps), rebuilding the view, clearing transitions, and
    /// emitting [`DragLifecycleEvent::Cancelled`].
    ///
    /// Returns `false` without mutating state if no drag is in progress.
    pub fn cancel_drag(&mut self) -> bool {
        let Some(session) = self.session.take() else {
            return false;
        };
        self.pending = None;
        self.transition = None;
        self.frame_capture.pointer = true;
        self.frame_capture.cancelled = true;
        let before = session.gesture_start_state;
        self.state = before.clone();
        self.shown = self.view_fn.call(&self.state);
        self.events.push(DragLifecycleEvent::Cancelled {
            node: session.start_node,
            before,
        });
        true
    }

    /// Cancels the active drag due to an `Escape` press, setting [`consumed_escape`](Self::consumed_escape).
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn cancel_drag_from_escape(&mut self) -> bool {
        if self.cancel_drag() {
            self.frame_capture.escape = true;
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
        let view = view_fn.call(&new_state);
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
mod tests {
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
                DragLifecycleEvent::Started {
                    node: NodeId::from("walker"),
                    before: Walker(0),
                },
                DragLifecycleEvent::Cancelled {
                    node: NodeId::from("walker"),
                    before: Walker(0),
                },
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
                DragLifecycleEvent::Started {
                    node: NodeId::from("walker"),
                    before: Walker(0),
                },
                DragLifecycleEvent::Committed {
                    node: NodeId::from("walker"),
                    before: Walker(0),
                    after: Walker(2),
                    chained: true,
                },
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
                DragLifecycleEvent::Started {
                    node: NodeId::from("walker"),
                    before: Walker(1),
                },
                DragLifecycleEvent::Cancelled {
                    node: NodeId::from("walker"),
                    before: Walker(1),
                },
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
                DragLifecycleEvent::Started {
                    node: NodeId::from("knob"),
                    before: Switch::Off,
                },
                DragLifecycleEvent::Committed {
                    node: NodeId::from("knob"),
                    before: Switch::Off,
                    after: Switch::Off,
                    chained: false,
                },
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
            vec![DragLifecycleEvent::Started {
                node: NodeId::from("parent"),
                before: Probe,
            }]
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
                match event {
                    DragLifecycleEvent::Started { node, before } => {
                        prop_assert!(
                            bracket.is_none(),
                            "I1 violated: duplicate Started while bracket open: {bracket:?}"
                        );
                        *bracket = Some((node.clone(), *before));
                    }
                    DragLifecycleEvent::Committed {
                        node,
                        before,
                        after: _,
                        chained: _,
                    } => {
                        let open = bracket.take();
                        prop_assert_eq!(
                            open,
                            Some((node.clone(), *before)),
                            "I1/I2 violated: Committed did not match Started"
                        );
                    }
                    DragLifecycleEvent::Cancelled { node, before } => {
                        let open = bracket.take();
                        prop_assert_eq!(
                            open,
                            Some((node.clone(), *before)),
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
                        match ev {
                            DragLifecycleEvent::Started { node, before } => {
                                prop_assert!(bracket.is_none());
                                bracket = Some((node, before));
                            }
                            DragLifecycleEvent::Committed { node, before, after, .. } => {
                                let (open_node, open_before) = bracket.take().expect("open bracket");
                                prop_assert_eq!(node, open_node);
                                prop_assert_eq!(before, open_before);
                                prop_assert_eq!(after.bg, expected_bg);
                            }
                            DragLifecycleEvent::Cancelled { node, before } => {
                                let (open_node, open_before) = bracket.take().expect("open bracket");
                                prop_assert_eq!(node, open_node);
                                prop_assert_eq!(before, open_before);
                            }
                        }
                    }
                    // Keep bracket's expected `before.bg` synced when `PatchBg` ran mid-drag.
                    if let Some((_, ref mut b)) = bracket {
                        b.bg = expected_bg;
                    }
                    prop_assert_eq!(bracket.is_some(), model.is_dragging());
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
                DragLifecycleEvent::Started {
                    node: NodeId::from("knob"),
                    before: Scene {
                        knob_x: -50,
                        hud_width: 1024,
                    },
                },
                DragLifecycleEvent::Committed {
                    node: NodeId::from("knob"),
                    before: Scene {
                        knob_x: -50,
                        hud_width: 1440,
                    },
                    after: Scene {
                        knob_x: 50,
                        hud_width: 1440,
                    },
                    chained: false,
                },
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
            vec![DragLifecycleEvent::Started {
                node: NodeId::from("knob"),
                before: Switch::Off,
            }]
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
            vec![DragLifecycleEvent::Committed {
                node: NodeId::from("knob"),
                before: Switch::Off,
                after: Switch::On,
                chained: false,
            }]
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
}
