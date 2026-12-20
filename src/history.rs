//! Opt-in undo/redo transaction history for [`DragModel`].
//!
//! Because every drag gesture produces an atomic [`DragLifecycleEvent::Committed`] with its
//! starting and ending states (`before` and `after`), [`DragHistory<S>`] records one undoable
//! entry per non-noop committed drag while automatically excluding live preview frames,
//! cancelled drags, and no-op drops.
//!
//! Use [`DragHistoryPlugin<S>`] to record committed drags automatically each frame in
//! `PostUpdate`, or drive [`DragHistory<S>::record_events`] directly in headless code.

use std::collections::VecDeque;
use std::marker::PhantomData;
use std::time::Duration;

use bevy::prelude::{App, Plugin, PostUpdate, Res, ResMut, Resource, Time};

use crate::model::{DragLifecycleEvent, DragModel};
use crate::view::NodeId;

/// The default maximum number of undo steps retained by [`DragHistory`].
pub const DEFAULT_MAX_HISTORY_DEPTH: usize = 128;

/// One reversible state transition recorded in [`DragHistory`].
#[derive(Clone, Debug, PartialEq)]
struct HistoryEntry<S> {
    before: S,
    after: S,
    /// Initiating draggable node (`None` for explicit checkpoints).
    node: Option<NodeId>,
    /// Elapsed clock time in seconds when this entry was recorded, if known.
    recorded_at: Option<f64>,
}

/// Opt-in undo/redo transaction log for a [`DragModel<S>`].
///
/// Records exactly one entry per committed non-noop drag (`before != after`), ignoring live
/// preview frames, cancelled drags, and no-op drops. Supports bounded history depth, explicit
/// [`checkpoint`](Self::checkpoint) mutations outside of drags, and optional time-windowed
/// coalescing of rapid consecutive drags on the same node.
#[derive(Resource, Clone, Debug)]
pub struct DragHistory<S: Send + Sync + 'static> {
    undo_stack: VecDeque<HistoryEntry<S>>,
    redo_stack: Vec<HistoryEntry<S>>,
    max_depth: usize,
    coalesce_window: Option<Duration>,
    last_clock_secs: Option<f64>,
}

impl<S: Send + Sync + 'static> Default for DragHistory<S> {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_HISTORY_DEPTH)
    }
}

impl<S: Send + Sync + 'static> DragHistory<S> {
    /// Creates an empty history with room for at most `max_depth` undo entries.
    #[must_use]
    pub fn new(max_depth: usize) -> Self {
        Self {
            undo_stack: VecDeque::new(),
            redo_stack: Vec::new(),
            max_depth,
            coalesce_window: None,
            last_clock_secs: None,
        }
    }

    /// Enables coalescing of consecutive drags on the same node when committed within `window`
    /// of the previous commit on that node.
    #[must_use]
    pub fn with_coalesce_window(mut self, window: Duration) -> Self {
        self.coalesce_window = Some(window);
        self
    }

    /// Sets or clears the same-node coalescing window.
    pub fn set_coalesce_window(&mut self, window: Option<Duration>) {
        self.coalesce_window = window;
    }

    /// The configured same-node coalescing window, if any.
    #[must_use]
    pub fn coalesce_window(&self) -> Option<Duration> {
        self.coalesce_window
    }

    /// Maximum number of entries kept in the undo stack.
    #[must_use]
    pub fn max_depth(&self) -> usize {
        self.max_depth
    }

    /// Updates the maximum undo depth, dropping the oldest entries immediately if needed.
    pub fn set_max_depth(&mut self, max_depth: usize) {
        self.max_depth = max_depth;
        self.enforce_depth();
    }

    /// Whether at least one transition can be undone.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    /// Whether at least one undone transition can be redone.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Number of entries currently on the undo stack.
    #[must_use]
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Number of entries currently on the redo stack.
    #[must_use]
    pub fn redo_len(&self) -> usize {
        self.redo_stack.len()
    }

    /// Whether both the undo and redo stacks are empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.undo_stack.is_empty() && self.redo_stack.is_empty()
    }

    /// Clears both the undo and redo stacks.
    pub fn clear(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
    }

    /// Clears only the redo stack.
    pub fn clear_redo(&mut self) {
        self.redo_stack.clear();
    }

    fn enforce_depth(&mut self) {
        while self.undo_stack.len() > self.max_depth {
            self.undo_stack.pop_front();
        }
    }
}

impl<S: Clone + PartialEq + Send + Sync + 'static> DragHistory<S> {
    /// Records one [`DragLifecycleEvent`] if it represents a committed non-noop state change.
    ///
    /// `Started`, `Cancelled`, and no-op `Committed` (`before == after`) events are ignored and
    /// leave the undo and redo stacks untouched.
    pub fn record_event(&mut self, event: &DragLifecycleEvent<S>) {
        self.record_event_internal(event, None);
    }

    /// Like [`record_event`](Self::record_event), stamping `now_secs` so consecutive commits on
    /// the same node within [`coalesce_window`](Self::coalesce_window) merge into one entry.
    pub fn record_event_at(&mut self, event: &DragLifecycleEvent<S>, now_secs: f64) {
        self.last_clock_secs = Some(now_secs);
        self.record_event_internal(event, Some(now_secs));
    }

    /// Drains queued [`DragLifecycleEvent`]s from `model` and records every committed non-noop
    /// transition.
    pub fn record_events(&mut self, model: &mut DragModel<S>) {
        let now = self.last_clock_secs;
        for event in model.drain_events() {
            self.record_event_internal(&event, now);
        }
    }

    /// Drains queued [`DragLifecycleEvent`]s from `model` at timestamp `now_secs` and records
    /// every committed non-noop transition.
    pub fn record_events_at(&mut self, model: &mut DragModel<S>, now_secs: f64) {
        self.last_clock_secs = Some(now_secs);
        for event in model.drain_events() {
            self.record_event_internal(&event, Some(now_secs));
        }
    }

    /// Applies a non-drag state mutation to `model` and records it as an undoable checkpoint
    /// whenever `next` differs from `model.state()`.
    ///
    /// Any in-progress drag is cancelled by [`DragModel::set_state`], pending lifecycle events
    /// already queued on `model` are flushed first, the redo stack is cleared if `next` differs,
    /// and subsequent drags will not coalesce across this checkpoint.
    pub fn checkpoint(&mut self, model: &mut DragModel<S>, next: S) {
        self.record_events(model);
        let before = model.state().clone();
        model.set_state(next.clone());
        // Discard any `Cancelled` event produced by `set_state` above so callers don't observe
        // stale history noise, while keeping non-noop semantics exact.
        let _ = model.drain_events();
        self.record_transition(before, next);
    }

    /// Records an explicit non-drag transition `(before, after)` when the caller has already
    /// updated the model state.
    ///
    /// No-op transitions (`before == after`) are ignored; non-noop transitions clear the redo
    /// stack and never coalesce with adjacent drag entries.
    pub fn record_transition(&mut self, before: S, after: S) {
        if before == after {
            return;
        }
        self.redo_stack.clear();
        if self.max_depth == 0 {
            return;
        }
        self.undo_stack.push_back(HistoryEntry {
            before,
            after,
            node: None,
            recorded_at: None,
        });
        self.enforce_depth();
    }

    /// Undoes the latest recorded transition and restores its `before` state onto `model`.
    ///
    /// Flushes any unrecorded committed events queued on `model` first so an `undo` on the same
    /// frame as a drop undoes that drop rather than an older entry. Returns `false` when the undo
    /// stack is empty.
    pub fn undo(&mut self, model: &mut DragModel<S>) -> bool {
        self.record_events(model);
        let Some(entry) = self.undo_stack.pop_back() else {
            return false;
        };
        model.set_state(entry.before.clone());
        let _ = model.drain_events();
        self.redo_stack.push(entry);
        true
    }

    /// Re-applies the latest undone transition and restores its `after` state onto `model`.
    ///
    /// Flushes any unrecorded committed events queued on `model` first (which clears the redo
    /// stack if a new drag committed since the last undo). Returns `false` when the redo stack is
    /// empty.
    pub fn redo(&mut self, model: &mut DragModel<S>) -> bool {
        self.record_events(model);
        let Some(entry) = self.redo_stack.pop() else {
            return false;
        };
        model.set_state(entry.after.clone());
        let _ = model.drain_events();
        if self.max_depth > 0 {
            self.undo_stack.push_back(entry);
            self.enforce_depth();
        }
        true
    }

    fn record_event_internal(&mut self, event: &DragLifecycleEvent<S>, now_secs: Option<f64>) {
        let DragLifecycleEvent::Committed {
            node,
            before,
            after,
            ..
        } = event
        else {
            return;
        };
        if before == after {
            return;
        }
        self.redo_stack.clear();
        if self.max_depth == 0 {
            return;
        }
        if let Some(window) = self.coalesce_window
            && let Some(top) = self.undo_stack.back_mut()
            && top.node.as_ref() == Some(node)
            && top.after == *before
            && within_window(top.recorded_at, now_secs, window)
        {
            if top.before == *after {
                // Coalesced edit returned to the original pre-coalesce state: drop zero-net entry.
                self.undo_stack.pop_back();
            } else {
                top.after = after.clone();
                top.recorded_at = now_secs;
            }
            return;
        }
        self.undo_stack.push_back(HistoryEntry {
            before: before.clone(),
            after: after.clone(),
            node: Some(node.clone()),
            recorded_at: now_secs,
        });
        self.enforce_depth();
    }
}

fn within_window(prev: Option<f64>, now: Option<f64>, window: Duration) -> bool {
    let (Some(prev), Some(now)) = (prev, now) else {
        return false;
    };
    let delta = now - prev;
    delta.is_finite() && delta >= 0.0 && delta <= window.as_secs_f64()
}

/// Automatically records committed drags from [`DragModel<S>`] into [`DragHistory<S>`] each
/// frame in `PostUpdate`.
pub struct DragHistoryPlugin<S> {
    max_depth: usize,
    coalesce_window: Option<Duration>,
    marker: PhantomData<fn() -> S>,
}

impl<S> Default for DragHistoryPlugin<S> {
    fn default() -> Self {
        Self::new(DEFAULT_MAX_HISTORY_DEPTH)
    }
}

impl<S> DragHistoryPlugin<S> {
    /// Creates a history plugin retaining at most `max_depth` undo entries.
    #[must_use]
    pub fn new(max_depth: usize) -> Self {
        Self {
            max_depth,
            coalesce_window: None,
            marker: PhantomData,
        }
    }

    /// Sets the maximum number of retained undo entries.
    #[must_use]
    pub fn with_max_depth(mut self, max_depth: usize) -> Self {
        self.max_depth = max_depth;
        self
    }

    /// Coalesces consecutive commits on the same node that finish within `window` of each other.
    #[must_use]
    pub fn with_coalesce_window(mut self, window: Duration) -> Self {
        self.coalesce_window = Some(window);
        self
    }
}

#[derive(Resource)]
struct DragHistoryPluginRegistered<S: 'static>(PhantomData<fn() -> S>);

impl<S: Clone + PartialEq + Send + Sync + 'static> Plugin for DragHistoryPlugin<S> {
    fn is_unique(&self) -> bool {
        false
    }

    fn build(&self, app: &mut App) {
        if app
            .world()
            .contains_resource::<DragHistoryPluginRegistered<S>>()
        {
            return;
        }
        app.insert_resource(DragHistoryPluginRegistered::<S>(PhantomData));
        if !app.world().contains_resource::<DragHistory<S>>() {
            let mut history = DragHistory::<S>::new(self.max_depth);
            history.set_coalesce_window(self.coalesce_window);
            app.insert_resource(history);
        }
        app.add_systems(PostUpdate, record_drag_history::<S>);
    }
}

fn record_drag_history<S: Clone + PartialEq + Send + Sync + 'static>(
    model: Option<ResMut<DragModel<S>>>,
    mut history: ResMut<DragHistory<S>>,
    time: Option<Res<Time>>,
) {
    let Some(mut model) = model else {
        return;
    };
    if model.events().is_empty() {
        return;
    }
    if let Some(time) = time {
        history.record_events_at(&mut model, time.elapsed_secs_f64());
    } else {
        history.record_events(&mut model);
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::world::Mut;
    use bevy::math::{Dir3, Vec2, Vec3};
    use proptest::prelude::*;

    use super::*;
    use crate::ops;
    use crate::space::DragSpace;
    use crate::view::{View, ViewNode};

    #[allow(
        clippy::cast_possible_truncation,
        clippy::trivially_copy_pass_by_ref,
        reason = "DragModel::new requires Fn(&i32) -> View<i32> and integer steps fit cleanly"
    )]
    fn counter_view(value: &i32) -> View<i32> {
        let current = *value;
        View::new()
            .with(
                ViewNode::rectangle("a", Vec2::ONE)
                    .at_xy(Vec2::new(current as f32, 0.0))
                    .draggable_in(DragSpace::axis(Vec3::ZERO, Dir3::X), || {
                        ops::along_axis(|s: &i32, dx: f32| *s + dx.round() as i32).into()
                    }),
            )
            .with(
                ViewNode::rectangle("b", Vec2::ONE)
                    .at_xy(Vec2::new(current as f32, 2.0))
                    .draggable_in(DragSpace::axis(Vec3::new(0.0, 2.0, 0.0), Dir3::X), || {
                        ops::along_axis(|s: &i32, dx: f32| *s + dx.round() as i32).into()
                    }),
            )
    }

    fn commit_drag(model: &mut DragModel<i32>, node: &str, delta: i32) {
        let start_x = *model.state() as f32;
        let y = if node == "a" { 0.0 } else { 2.0 };
        assert!(model.begin_drag(node, Vec3::new(start_x, y, 0.0)));
        // Drive intermediate speculative preview frames before settling at `delta`.
        assert!(model.update_drag(Vec3::new(start_x + delta as f32 * 0.5, y, 0.0)));
        assert!(model.update_drag(Vec3::new(start_x + delta as f32, y, 0.0)));
        model.drop_drag();
    }

    fn cancel_drag_gesture(model: &mut DragModel<i32>, node: &str, delta: i32) {
        let start_x = *model.state() as f32;
        let y = if node == "a" { 0.0 } else { 2.0 };
        assert!(model.begin_drag(node, Vec3::new(start_x, y, 0.0)));
        assert!(model.update_drag(Vec3::new(start_x + delta as f32, y, 0.0)));
        model.cancel_drag();
    }

    #[test]
    fn previews_cancels_and_noop_drops_are_excluded() {
        let mut model = DragModel::new(0_i32, counter_view);
        let mut history = DragHistory::new(16);

        // Live preview frames must not be recorded before commit.
        assert!(model.begin_drag("a", Vec3::ZERO));
        assert!(model.update_drag(Vec3::new(3.0, 0.0, 0.0)));
        assert!(model.update_drag(Vec3::new(7.0, 0.0, 0.0)));
        history.record_events(&mut model);
        assert!(!history.can_undo());
        assert_eq!(history.undo_len(), 0);

        // Cancelling the drag must not record an entry.
        model.cancel_drag();
        history.record_events(&mut model);
        assert!(!history.can_undo());
        assert_eq!(*model.state(), 0);

        // A committed no-op drop (`before == after`) must not record an entry.
        commit_drag(&mut model, "a", 0);
        history.record_events(&mut model);
        assert!(!history.can_undo());

        // A real commit records exactly one entry despite multiple intermediate preview frames.
        commit_drag(&mut model, "a", 5);
        history.record_events(&mut model);
        assert_eq!(*model.state(), 5);
        assert_eq!(history.undo_len(), 1);
        assert!(!history.can_redo());

        // Undo and redo round-trip cleanly.
        assert!(history.undo(&mut model));
        assert_eq!(*model.state(), 0);
        assert!(!history.can_undo());
        assert!(history.can_redo());

        // A cancelled drag while redo is available must NOT clear the redo stack.
        cancel_drag_gesture(&mut model, "a", 9);
        history.record_events(&mut model);
        assert!(history.can_redo());

        assert!(history.redo(&mut model));
        assert_eq!(*model.state(), 5);
        assert!(!history.can_redo());
    }

    #[test]
    fn same_node_coalescing_merges_within_window_and_drops_zero_net() {
        let mut model = DragModel::new(0_i32, counter_view);
        let mut history = DragHistory::new(16).with_coalesce_window(Duration::from_secs(1));

        commit_drag(&mut model, "a", 2);
        history.record_events_at(&mut model, 10.0);
        commit_drag(&mut model, "a", 3);
        history.record_events_at(&mut model, 10.4);
        assert_eq!(*model.state(), 5);
        assert_eq!(
            history.undo_len(),
            1,
            "rapid drags on the same node coalesce"
        );

        // Different node within window must NOT coalesce.
        commit_drag(&mut model, "b", 4);
        history.record_events_at(&mut model, 10.6);
        assert_eq!(*model.state(), 9);
        assert_eq!(history.undo_len(), 2);

        // Same node AFTER window expires must NOT coalesce.
        commit_drag(&mut model, "b", 1);
        history.record_events_at(&mut model, 12.0);
        assert_eq!(*model.state(), 10);
        assert_eq!(history.undo_len(), 3);

        // Coalescing back to the pre-coalesce state drops the zero-net entry instead of keeping a no-op.
        commit_drag(&mut model, "b", -1);
        history.record_events_at(&mut model, 12.3);
        assert_eq!(*model.state(), 9);
        assert_eq!(history.undo_len(), 2);

        // Undoing twice returns to 5 then 0.
        assert!(history.undo(&mut model));
        assert_eq!(*model.state(), 5);
        assert!(history.undo(&mut model));
        assert_eq!(*model.state(), 0);
        assert!(!history.can_undo());
    }

    #[test]
    fn plugin_records_commits_automatically_in_post_update() {
        let mut app = App::new();
        app.insert_resource(DragModel::new(0_i32, counter_view))
            .add_plugins(DragHistoryPlugin::<i32>::new(4));

        app.update();
        {
            let mut model = app.world_mut().resource_mut::<DragModel<i32>>();
            commit_drag(&mut model, "a", 3);
        }
        app.update();
        assert_eq!(app.world().resource::<DragHistory<i32>>().undo_len(), 1);

        // Explicit checkpoint works alongside drag commits.
        app.world_mut()
            .resource_scope(|world, mut history: Mut<DragHistory<i32>>| {
                let mut model = world.resource_mut::<DragModel<i32>>();
                history.checkpoint(&mut model, 42);
            });
        assert_eq!(*app.world().resource::<DragModel<i32>>().state(), 42);
        assert_eq!(app.world().resource::<DragHistory<i32>>().undo_len(), 2);

        app.world_mut()
            .resource_scope(|world, mut history: Mut<DragHistory<i32>>| {
                let mut model = world.resource_mut::<DragModel<i32>>();
                assert!(history.undo(&mut model));
            });
        assert_eq!(*app.world().resource::<DragModel<i32>>().state(), 3);
    }

    #[derive(Clone, Debug)]
    enum Op {
        Commit(bool, i8),
        Cancel(bool, i8),
        Checkpoint(i8),
        Undo,
        Redo,
        Advance(u16),
        SetMaxDepth(u8),
        Clear,
    }

    fn op_strategy() -> impl Strategy<Value = Op> {
        (0_u8..8, any::<bool>(), -5_i8..=5_i8, 0_u16..=2000_u16, 0_u8..=8_u8).prop_map(
            |(tag, node, delta, ms, depth)| match tag {
                0 => Op::Commit(node, delta),
                1 => Op::Cancel(node, delta),
                2 => Op::Checkpoint(delta),
                3 => Op::Undo,
                4 => Op::Redo,
                5 => Op::Advance(ms),
                6 => Op::SetMaxDepth(depth),
                _ => Op::Clear,
            },
        )
    }

    proptest! {
        #[test]
        fn differential_history_matches_reference_model(
            ops in prop::collection::vec(op_strategy(), 1..60),
            max_depth in 0_usize..=6,
            coalesce_ms in prop::option::of(0_u64..=1000),
        ) {
            let mut model = DragModel::new(0_i32, counter_view);
            let mut history = DragHistory::new(max_depth);
            let window = coalesce_ms.map(Duration::from_millis);
            history.set_coalesce_window(window);

            // Independent reference oracle: explicit (before, after, node_id, time) stacks.
            let mut ref_state = 0_i32;
            let mut ref_undo: VecDeque<(i32, i32, Option<bool>, f64)> = VecDeque::new();
            let mut ref_redo: Vec<(i32, i32, Option<bool>, f64)> = Vec::new();
            let mut ref_max = max_depth;
            let mut now = 1.0_f64;

            for op in ops {
                match op {
                    Op::Commit(node_flag, delta) => {
                        let node = if node_flag { "a" } else { "b" };
                        let before = ref_state;
                        let after = ref_state + i32::from(delta);
                        commit_drag(&mut model, node, i32::from(delta));
                        history.record_events_at(&mut model, now);
                        ref_state = after;
                        if before != after {
                            ref_redo.clear();
                            if ref_max > 0 {
                                let coalesced = if let (Some(w), Some(top)) = (window, ref_undo.back_mut()) {
                                    if top.2 == Some(node_flag) && top.1 == before && (now - top.3) <= w.as_secs_f64() {
                                        if top.0 == after {
                                            ref_undo.pop_back();
                                        } else {
                                            top.1 = after;
                                            top.3 = now;
                                        }
                                        true
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                };
                                if !coalesced {
                                    ref_undo.push_back((before, after, Some(node_flag), now));
                                    while ref_undo.len() > ref_max {
                                        ref_undo.pop_front();
                                    }
                                }
                            }
                        }
                    }
                    Op::Cancel(node_flag, delta) => {
                        let node = if node_flag { "a" } else { "b" };
                        cancel_drag_gesture(&mut model, node, i32::from(delta));
                        history.record_events_at(&mut model, now);
                    }
                    Op::Checkpoint(delta) => {
                        let before = ref_state;
                        let after = ref_state + i32::from(delta);
                        history.checkpoint(&mut model, after);
                        ref_state = after;
                        if before != after {
                            ref_redo.clear();
                            if ref_max > 0 {
                                ref_undo.push_back((before, after, None, now));
                                while ref_undo.len() > ref_max {
                                    ref_undo.pop_front();
                                }
                            }
                        }
                    }
                    Op::Undo => {
                        let got = history.undo(&mut model);
                        let expected = if let Some(entry) = ref_undo.pop_back() {
                            ref_state = entry.0;
                            ref_redo.push(entry);
                            true
                        } else {
                            false
                        };
                        prop_assert_eq!(got, expected);
                    }
                    Op::Redo => {
                        let got = history.redo(&mut model);
                        let expected = if let Some(entry) = ref_redo.pop() {
                            ref_state = entry.1;
                            if ref_max > 0 {
                                ref_undo.push_back(entry);
                                while ref_undo.len() > ref_max {
                                    ref_undo.pop_front();
                                }
                            }
                            true
                        } else {
                            false
                        };
                        prop_assert_eq!(got, expected);
                    }
                    Op::Advance(ms) => {
                        now += f64::from(ms) / 1000.0;
                    }
                    Op::SetMaxDepth(n) => {
                        ref_max = usize::from(n);
                        history.set_max_depth(ref_max);
                        while ref_undo.len() > ref_max {
                            ref_undo.pop_front();
                        }
                    }
                    Op::Clear => {
                        history.clear();
                        ref_undo.clear();
                        ref_redo.clear();
                    }
                }

                prop_assert_eq!(*model.state(), ref_state);
                prop_assert_eq!(history.undo_len(), ref_undo.len());
                prop_assert_eq!(history.redo_len(), ref_redo.len());
                prop_assert!(history.undo_len() <= ref_max);
                prop_assert_eq!(history.can_undo(), !ref_undo.is_empty());
                prop_assert_eq!(history.can_redo(), !ref_redo.is_empty());
            }
        }
    }
}
