//! Declarative multi-selection (`Selection`, `marquee_select`, `toggle_or_drag`) and
//! group-transform drag operators (`group_translate`, `group_translate_axis`, `group_rotate`,
//! `group_scale`).

use std::collections::BTreeSet;

use bevy::color::Color;
use bevy::math::{Dir3, Mat3, Quat, Vec2, Vec3};

use crate::core::{DragContext, DragSpec, Frame, NodeId, View, ViewNode};
use crate::ops::button::button_from_start;
use crate::ops::value::{Tracked, across_plane, along_axis, around_axis};
use crate::owned::owned_fn;

/// Deterministic, value-semantic selection set suitable for embedding directly in drag state `S`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Selection<Id: Ord = NodeId> {
    items: BTreeSet<Id>,
}

impl<Id: Ord> Default for Selection<Id> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Id: Ord> Selection<Id> {
    /// An empty selection.
    #[must_use]
    pub fn new() -> Self {
        Self {
            items: BTreeSet::new(),
        }
    }

    /// A selection containing only `id`.
    #[must_use]
    pub fn single(id: Id) -> Self {
        let mut items = BTreeSet::new();
        items.insert(id);
        Self { items }
    }

    /// Builds a selection from an iterator of ids.
    #[must_use]
    pub fn from_items(iter: impl IntoIterator<Item = Id>) -> Self {
        Self {
            items: iter.into_iter().collect(),
        }
    }

    /// Whether `id` is currently selected.
    #[must_use]
    pub fn contains(&self, id: &Id) -> bool {
        self.items.contains(id)
    }

    /// Number of selected items.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether no items are selected.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Iterates over selected ids in deterministic ascending order.
    pub fn iter(&self) -> impl Iterator<Item = &Id> {
        self.items.iter()
    }
}

impl<Id: Ord + Clone> Selection<Id> {
    /// Returns a copy with `id` added.
    #[must_use]
    pub fn with_selected(&self, id: Id) -> Self {
        let mut next = self.clone();
        next.items.insert(id);
        next
    }

    /// Returns a copy with `id` removed.
    #[must_use]
    pub fn without(&self, id: &Id) -> Self {
        let mut next = self.clone();
        next.items.remove(id);
        next
    }

    /// Returns a copy with `id` toggled (Shift-click semantics: removes if present, inserts if
    /// absent).
    #[must_use]
    pub fn toggled(&self, id: Id) -> Self {
        let mut next = self.clone();
        if !next.items.remove(&id) {
            next.items.insert(id);
        }
        next
    }

    /// Returns a selection containing only `items`.
    #[must_use]
    pub fn replaced(&self, items: impl IntoIterator<Item = Id>) -> Self {
        Self::from_items(items)
    }

    /// Returns a copy containing the union of `self` and `items` (additive Shift-marquee).
    #[must_use]
    pub fn unioned(&self, items: impl IntoIterator<Item = Id>) -> Self {
        let mut next = self.clone();
        next.items.extend(items);
        next
    }

    /// Returns an empty selection.
    #[must_use]
    pub fn cleared(&self) -> Self {
        Self::new()
    }

    /// Ensures `id` is selected for dragging: keeps the full multi-selection intact if `id` is
    /// already selected, or collapses the selection to `[id]` otherwise.
    #[must_use]
    pub fn ensure_selected(&self, id: Id) -> Self {
        if self.items.contains(&id) {
            self.clone()
        } else {
            Self::single(id)
        }
    }

    /// Selected ids collected as a `Vec`.
    #[must_use]
    pub fn to_vec(&self) -> Vec<Id> {
        self.items.iter().cloned().collect()
    }
}

/// Computes the arithmetic centroid of finite positions, returning `None` when empty.
#[must_use]
pub fn centroid(positions: impl IntoIterator<Item = Vec3>) -> Option<Vec3> {
    let mut sum = Vec3::ZERO;
    let mut count = 0_usize;
    for pos in positions {
        if pos.is_finite() {
            sum += pos;
            count += 1;
        }
    }
    (count > 0).then(|| sum / count as f32)
}

/// Computes the shared world-space centroid of the named nodes in `view`, ignoring missing or
/// non-finite nodes.
#[must_use]
pub fn selection_centroid<S, I, T>(view: &View<S>, ids: I) -> Option<Vec3>
where
    I: IntoIterator<Item = T>,
    T: AsRef<str>,
{
    let worlds = view.world_transforms();
    centroid(ids.into_iter().filter_map(|id| {
        worlds
            .get(id.as_ref())
            .map(|transform| transform.translation)
    }))
}

/// How [`marquee_select`] tests candidate nodes against the dragged selection rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarqueeMode {
    /// Select nodes whose world origin projects inside `[min, max]` (default).
    #[default]
    Center,
    /// Select nodes whose projected oriented bounding box overlaps `[min, max]`.
    Intersects,
}

/// Geometry of the live marquee rectangle in drag-space local 2D coordinates and world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarqueeRect {
    /// Minimum corner `(min_u, min_v)` in drag-space local coordinates.
    pub min: Vec2,
    /// Maximum corner `(max_u, max_v)` in drag-space local coordinates.
    pub max: Vec2,
    /// Center of the marquee rectangle in world space.
    pub center_world: Vec3,
    /// Width and height of the marquee rectangle.
    pub size: Vec2,
    /// World orientation aligning a local XY rectangle onto the drag plane.
    pub rotation: Quat,
}

/// Configuration for [`marquee_select_with`].
#[derive(Clone, Debug)]
pub struct MarqueeOptions {
    /// Whether nodes match by center point or bounding-box overlap. Default is [`MarqueeMode::Center`].
    pub mode: MarqueeMode,
    /// Node id of the automatic selection rectangle overlay. Default is `"marquee-selection"`.
    pub overlay_id: NodeId,
    /// Fill color of the automatic selection rectangle overlay.
    pub fill_color: Color,
    /// Depth lift along the drag space normal so the overlay renders cleanly above the canvas.
    pub lift: f32,
    /// Minimum drag diagonal below which a click is treated as an empty-box tap (`hits = []`) and
    /// no overlay rectangle is shown.
    pub min_drag: f32,
    /// Whether to automatically draw the translucent selection rectangle overlay. Default is `true`.
    pub show_overlay: bool,
}

impl Default for MarqueeOptions {
    fn default() -> Self {
        Self {
            mode: MarqueeMode::Center,
            overlay_id: NodeId::Borrowed("marquee-selection"),
            fill_color: Color::srgba(0.24, 0.56, 0.96, 0.22),
            lift: 0.05,
            min_drag: 1e-3,
            show_overlay: true,
        }
    }
}

impl MarqueeOptions {
    /// Creates default marquee options.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Selects between center-point and bounding-box overlap hit testing.
    #[must_use]
    pub fn with_mode(mut self, mode: MarqueeMode) -> Self {
        self.mode = mode;
        self
    }

    /// Sets the `ViewNode` id used for the automatic overlay rectangle.
    #[must_use]
    pub fn with_overlay_id(mut self, id: impl Into<NodeId>) -> Self {
        self.overlay_id = id.into();
        self
    }

    /// Sets the fill color of the automatic selection rectangle overlay.
    #[must_use]
    pub fn with_fill_color(mut self, color: Color) -> Self {
        self.fill_color = color;
        self
    }

    /// Sets the normal offset (lift) of the selection rectangle overlay.
    #[must_use]
    pub fn with_lift(mut self, lift: f32) -> Self {
        self.lift = if lift.is_finite() { lift } else { 0.0 };
        self
    }

    /// Enables or disables the default rectangle overlay (disable if supplying a custom overlay
    /// via [`MarqueeSelect::with_overlay`]).
    #[must_use]
    pub fn with_show_overlay(mut self, show: bool) -> Self {
        self.show_overlay = show;
        self
    }
}

owned_fn!(MarqueeApply<S>, MarqueeApplyCall, (state: &S, hits: &[NodeId]) -> S);
owned_fn!(MarqueeFilter<>, MarqueeFilterCall, (id: &NodeId) -> bool);
owned_fn!(MarqueeOverlayFn<S>, MarqueeOverlayCall, (rect: MarqueeRect, hits: &[NodeId]) -> Vec<ViewNode<S>>);

/// Builder for a declarative marquee box-selection [`DragSpec`], created by [`marquee_select`].
#[derive(Clone)]
pub struct MarqueeSelect<S> {
    options: MarqueeOptions,
    apply: MarqueeApply<S>,
    filter: Option<MarqueeFilter>,
    overlay: Option<MarqueeOverlayFn<S>>,
}

/// Creates a marquee box-selection operator that draws a live translucent rectangle overlay and
/// passes the hit node IDs within the dragged bounds (corner-order invariant) to `apply`.
///
/// Attach this to a background canvas or ground plane node. Cancelling mid-drag (`Escape`) rolls
/// back cleanly to the pre-marquee selection.
#[must_use]
pub fn marquee_select<S: Clone + Send + Sync + 'static>(
    apply: impl Fn(&S, &[NodeId]) -> S + Clone + Send + Sync + 'static,
) -> MarqueeSelect<S> {
    marquee_select_with(MarqueeOptions::default(), apply)
}

/// Like [`marquee_select`], configured with [`MarqueeOptions`].
#[must_use]
pub fn marquee_select_with<S: Clone + Send + Sync + 'static>(
    options: MarqueeOptions,
    apply: impl Fn(&S, &[NodeId]) -> S + Clone + Send + Sync + 'static,
) -> MarqueeSelect<S> {
    MarqueeSelect {
        options,
        apply: MarqueeApply::new(apply),
        filter: None,
        overlay: None,
    }
}

impl<S: Clone + Send + Sync + 'static> MarqueeSelect<S> {
    /// Restricts selectable nodes to those matching `predicate` (for example, excluding chrome or
    /// background nodes by id prefix).
    #[must_use]
    pub fn with_filter(
        mut self,
        predicate: impl Fn(&NodeId) -> bool + Clone + Send + Sync + 'static,
    ) -> Self {
        self.filter = Some(MarqueeFilter::new(predicate));
        self
    }

    /// Adds custom overlay [`ViewNode`]s rendered live from the current [`MarqueeRect`] and hit
    /// node IDs (for example, a dashed SDF border).
    #[must_use]
    pub fn with_overlay(
        mut self,
        overlay: impl Fn(MarqueeRect, &[NodeId]) -> Vec<ViewNode<S>> + Clone + Send + Sync + 'static,
    ) -> Self {
        self.overlay = Some(MarqueeOverlayFn::new(overlay));
        self
    }

    /// Compiles this marquee selector into a [`DragSpec<S>`].
    #[must_use]
    pub fn into_spec(self) -> DragSpec<S> {
        DragSpec::new(move |context: &DragContext<S>| {
            let context = context.clone();
            let (start_state, base_view) = context.start_snapshot();
            let dragged_id = context.dragged().to_owned();
            let grab_offset = context.grab_offset();
            let space = context.space().clone();
            let plane_rotation = plane_basis_rotation(&space);

            let canvas_layer = base_view.get(&dragged_id).map_or(0, |node| node.layer);
            let canvas_rendering = base_view
                .get(&dragged_id)
                .and_then(|node| node.rendering);
            let initial_world = context.pointer_anchor(&base_view);
            let candidates = collect_marquee_candidates(
                &base_view,
                &dragged_id,
                &space,
                self.filter.as_ref(),
            );

            let options = self.options.clone();
            let apply = self.apply.clone();
            let custom_overlay = self.overlay.clone();
            let mut anchor_world = initial_world;

            Box::new(move |pointer| {
                let current_world = pointer.point + grab_offset;
                if !current_world.is_finite() {
                    return Frame::new(base_view.clone(), start_state.clone(), 0.0);
                }
                let start_world = *anchor_world.get_or_insert(current_world);
                let rect = build_marquee_rect(
                    &space,
                    plane_rotation,
                    options.lift,
                    start_world,
                    current_world,
                );
                let is_drag = rect.size.length() >= options.min_drag;
                let hits = if is_drag {
                    filter_marquee_hits(&candidates, rect.min, rect.max, options.mode)
                } else {
                    Vec::new()
                };

                let next_state = apply.call(&start_state, &hits);
                let mut view = context.render(&next_state);
                if is_drag {
                    push_marquee_overlays(
                        &mut view,
                        &options,
                        rect,
                        &hits,
                        canvas_layer,
                        canvas_rendering,
                        custom_overlay.as_ref(),
                    );
                }
                let mut frame = Frame::new(view, next_state, 0.0);
                frame.branch_transition = Some(0.0);
                frame
            })
        })
    }
}

struct MarqueeCandidate {
    id: NodeId,
    center: Vec2,
    bmin: Vec2,
    bmax: Vec2,
}

fn plane_basis_rotation(space: &crate::space::DragSpace) -> Quat {
    let (axis_u, axis_v) = space.basis();
    let axis_w = axis_u.cross(axis_v).normalize_or_zero();
    if axis_w.length_squared() > 0.5 {
        Quat::from_mat3(&Mat3::from_cols(axis_u, axis_v, axis_w))
    } else {
        Quat::IDENTITY
    }
}

fn collect_marquee_candidates<S>(
    base_view: &View<S>,
    dragged_id: &str,
    space: &crate::space::DragSpace,
    filter: Option<&MarqueeFilter>,
) -> Vec<MarqueeCandidate> {
    // Precompute selectable candidate projections in the drag space's local 2D basis once.
    let worlds = base_view.world_transforms();
    let visibilities = base_view.effective_visibilities();
    base_view
        .nodes()
        .iter()
        .filter(|node| {
            node.id.as_ref() != dragged_id
                && node.pickable
                && visibilities.get(node.id.as_ref()).copied().unwrap_or(true)
                && filter.is_none_or(|pred| pred.call(&node.id))
        })
        .filter_map(|node| {
            let world = worlds.get(node.id.as_ref())?;
            if !world.translation.is_finite() {
                return None;
            }
            let center = space.local(world.translation);
            let bounds = node.geometry.bounds();
            let h = bounds.half_extents;
            let mut bmin = Vec2::splat(f32::INFINITY);
            let mut bmax = Vec2::splat(f32::NEG_INFINITY);
            for sx in [-1.0_f32, 1.0] {
                for sy in [-1.0_f32, 1.0] {
                    for sz in [-1.0_f32, 1.0] {
                        let corner = world.transform_point(
                            bounds.center + Vec3::new(sx * h.x, sy * h.y, sz * h.z),
                        );
                        let local = space.local(corner);
                        bmin = bmin.min(local);
                        bmax = bmax.max(local);
                    }
                }
            }
            Some(MarqueeCandidate {
                id: node.id.clone(),
                center,
                bmin,
                bmax,
            })
        })
        .collect()
}

fn build_marquee_rect(
    space: &crate::space::DragSpace,
    plane_rotation: Quat,
    lift: f32,
    start_world: Vec3,
    current_world: Vec3,
) -> MarqueeRect {
    let a = space.local(start_world);
    let b = space.local(current_world);
    let min = a.min(b);
    let max = a.max(b);
    let size = max - min;
    let mid = (min + max) * 0.5;
    let center_world = space.from_local(mid) + *space.normal() * lift;
    MarqueeRect {
        min,
        max,
        center_world,
        size,
        rotation: plane_rotation,
    }
}

fn filter_marquee_hits(
    candidates: &[MarqueeCandidate],
    min: Vec2,
    max: Vec2,
    mode: MarqueeMode,
) -> Vec<NodeId> {
    candidates
        .iter()
        .filter(|c| match mode {
            MarqueeMode::Center => {
                c.center.x >= min.x
                    && c.center.x <= max.x
                    && c.center.y >= min.y
                    && c.center.y <= max.y
            }
            MarqueeMode::Intersects => {
                c.bmax.x >= min.x && c.bmin.x <= max.x && c.bmax.y >= min.y && c.bmin.y <= max.y
            }
        })
        .map(|c| c.id.clone())
        .collect()
}

fn push_marquee_overlays<S>(
    view: &mut View<S>,
    options: &MarqueeOptions,
    rect: MarqueeRect,
    hits: &[NodeId],
    canvas_layer: usize,
    canvas_rendering: Option<crate::rendering::Rendering>,
    custom_overlay: Option<&MarqueeOverlayFn<S>>,
) {
    if options.show_overlay {
        let mut rect_node =
            ViewNode::rectangle(options.overlay_id.clone(), rect.size.max(Vec2::splat(1e-3)))
                .at(rect.center_world)
                .with_rotation(rect.rotation)
                .with_color(options.fill_color)
                .on_layer(canvas_layer)
                .pickable(false)
                .casts_shadow(false);
        rect_node.rendering = canvas_rendering;
        view.push(rect_node);
    }
    if let Some(make_overlay) = custom_overlay {
        for node in make_overlay.call(rect, hits) {
            view.push(node);
        }
    }
}

#[expect(
    clippy::from_over_into,
    reason = "keeps dependency direction strictly downward from ops::selection to core::DragSpec"
)]
impl<S: Clone + Send + Sync + 'static> Into<DragSpec<S>> for MarqueeSelect<S> {
    fn into(self) -> DragSpec<S> {
        self.into_spec()
    }
}

/// Switches cleanly between Shift-click toggle selection and normal node/group dragging without
/// breaking single-node drag ergonomics.
///
/// When `toggle` is `true` (e.g. Shift is held), clicking or pressing the node emits
/// [`button(on_toggle(start_state))`](button); otherwise it runs `drag_spec`.
#[must_use]
pub fn toggle_or_drag<S: Clone + Send + Sync + 'static>(
    toggle: bool,
    on_toggle: impl Fn(&S) -> S + Clone + Send + Sync + 'static,
    drag_spec: DragSpec<S>,
) -> DragSpec<S> {
    if toggle {
        button_from_start(on_toggle, f32::INFINITY)
    } else {
        drag_spec
    }
}

/// Translates every item in `selected` together across the node's [`DragSpace`](crate::DragSpace)
/// plane, conserving all pairwise relative offsets.
///
/// Returns [`Tracked<S>`] so snapping (`.snap(...)`), gap measurement (`.with_measured_gap()`),
/// and `closest` / `when_far` compose cleanly on top of group drags.
pub fn group_translate<S, K>(
    selected: impl IntoIterator<Item = K>,
    get_pos: impl Fn(&S, &K) -> Option<Vec3> + Clone + Send + Sync + 'static,
    set_pos: impl Fn(&mut S, &K, Vec3) + Clone + Send + Sync + 'static,
) -> Tracked<S>
where
    S: Clone + Send + Sync + 'static,
    K: Clone + Send + Sync + 'static,
{
    let keys: Vec<K> = selected.into_iter().collect();
    across_plane(move |state: &S, delta: Vec3| {
        let mut next = state.clone();
        for key in &keys {
            if let Some(start) = get_pos(state, key) {
                set_pos(&mut next, key, start + delta);
            }
        }
        next
    })
}

/// Translates every item in `selected` together along `axis` by the dragged scalar distance,
/// conserving all pairwise relative offsets.
///
/// Returns [`Tracked<S>`] so `.snap(...)`, `.clamp(min, max)`, and `.with_measured_gap()` compose
/// directly.
pub fn group_translate_axis<S, K>(
    axis: Dir3,
    selected: impl IntoIterator<Item = K>,
    get_pos: impl Fn(&S, &K) -> Option<Vec3> + Clone + Send + Sync + 'static,
    set_pos: impl Fn(&mut S, &K, Vec3) + Clone + Send + Sync + 'static,
) -> Tracked<S>
where
    S: Clone + Send + Sync + 'static,
    K: Clone + Send + Sync + 'static,
{
    let keys: Vec<K> = selected.into_iter().collect();
    along_axis(move |state: &S, delta: f32| {
        let offset = *axis * delta;
        let mut next = state.clone();
        for key in &keys {
            if let Some(start) = get_pos(state, key) {
                set_pos(&mut next, key, start + offset);
            }
        }
        next
    })
}

/// Rotates every item in `selected` rigidly around `pivot` and `axis` by the angle dragged on a
/// circular handle (built on [`around_axis`]).
///
/// Preserves every item's distance to `pivot` as well as all pairwise inter-item distances.
/// Returns [`Tracked<S>`] so angle snapping (e.g. `.snap(Snap::step(FRAC_PI_4))`) and `.clamp`
/// compose directly.
pub fn group_rotate<S, K>(
    pivot: Vec3,
    axis: Dir3,
    selected: impl IntoIterator<Item = K>,
    get_pos: impl Fn(&S, &K) -> Option<Vec3> + Clone + Send + Sync + 'static,
    set_pos: impl Fn(&mut S, &K, Vec3) + Clone + Send + Sync + 'static,
) -> Tracked<S>
where
    S: Clone + Send + Sync + 'static,
    K: Clone + Send + Sync + 'static,
{
    let keys: Vec<K> = selected.into_iter().collect();
    around_axis(move |state: &S, angle: f32| {
        let rotation = Quat::from_axis_angle(*axis, angle);
        let mut next = state.clone();
        for key in &keys {
            if let Some(start) = get_pos(state, key) {
                let rotated = pivot + rotation * (start - pivot);
                set_pos(&mut next, key, rotated);
            }
        }
        next
    })
}

/// Uniformly scales every item in `selected` radially around `pivot` along a 1D scale handle
/// (built on [`along_axis`]).
///
/// Moving by `reference_radius` along the handle axis doubles the radial distance from `pivot`
/// (`scale = (1.0 + delta / reference_radius).max(min_scale)`). Preserves collinearity through
/// `pivot` and never collapses past `min_scale` (clamped `>= 1e-4`).
pub fn group_scale<S, K>(
    pivot: Vec3,
    reference_radius: f32,
    min_scale: f32,
    selected: impl IntoIterator<Item = K>,
    get_pos: impl Fn(&S, &K) -> Option<Vec3> + Clone + Send + Sync + 'static,
    set_pos: impl Fn(&mut S, &K, Vec3) + Clone + Send + Sync + 'static,
) -> Tracked<S>
where
    S: Clone + Send + Sync + 'static,
    K: Clone + Send + Sync + 'static,
{
    let keys: Vec<K> = selected.into_iter().collect();
    let radius = if reference_radius.is_finite() {
        reference_radius.abs().max(1e-4)
    } else {
        1.0
    };
    let floor = if min_scale.is_finite() {
        min_scale.max(1e-4)
    } else {
        0.05
    };
    along_axis(move |state: &S, delta: f32| {
        let factor = (1.0 + delta / radius).max(floor);
        let mut next = state.clone();
        for key in &keys {
            if let Some(start) = get_pos(state, key) {
                set_pos(&mut next, key, pivot + (start - pivot) * factor);
            }
        }
        next
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::runtime::model::DragModel;
    use crate::space::DragSpace;

    #[derive(Clone, Debug, PartialEq)]
    struct Board {
        items: Vec<Vec3>,
        selected: Selection<usize>,
        shift: bool,
    }

    fn board_view(board: &Board) -> View<Board> {
        let mut view = View::new();
        let shift = board.shift;
        view.push(
            ViewNode::rectangle("bg", Vec2::splat(40.0))
                .at(Vec3::new(0.0, 0.0, -0.1))
                .draggable_in(DragSpace::world_plane(0.0), move || {
                    marquee_select(move |b: &Board, hits| {
                        let ids = hits
                            .iter()
                            .filter_map(|id| id.strip_prefix("item-")?.parse::<usize>().ok());
                        let selected = if shift {
                            b.selected.unioned(ids)
                        } else {
                            b.selected.replaced(ids)
                        };
                        Board {
                            selected,
                            ..b.clone()
                        }
                    })
                    .with_filter(|id| id.starts_with("item-"))
                    .into()
                }),
        );
        for (idx, pos) in board.items.iter().enumerate() {
            let active_group = board.selected.ensure_selected(idx).to_vec();
            let drag = group_translate(
                active_group,
                |b: &Board, &i| b.items.get(i).copied(),
                |b: &mut Board, &i, p| {
                    if let Some(slot) = b.items.get_mut(i) {
                        *slot = p;
                    }
                },
            );
            let spec = toggle_or_drag(
                board.shift,
                move |b: &Board| Board {
                    selected: b.selected.toggled(idx),
                    ..b.clone()
                },
                drag.into(),
            );
            view.push(
                ViewNode::rectangle(format!("item-{idx}"), Vec2::ONE)
                    .at(*pos)
                    .draggable_in(DragSpace::world_plane(0.0), move || spec.clone()),
            );
        }
        view
    }

    #[test]
    fn selection_helpers_and_shift_toggle_preserve_single_and_group_drag_ergonomics() {
        let initial = Board {
            items: vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(3.0, 0.0, 0.0),
                Vec3::new(6.0, 2.0, 0.0),
            ],
            selected: Selection::new(),
            shift: true,
        };
        let mut model = DragModel::new(initial, board_view);

        // Shift-click toggles item 0 and item 1 into the selection without moving them.
        assert!(model.begin_drag("item-0", Vec3::new(0.0, 0.0, 0.0)));
        assert!(model.update_drag(Vec3::new(0.0, 0.0, 0.0)));
        model.drop_drag();
        assert!(model.state().selected.contains(&0));
        assert_eq!(model.state().selected.len(), 1);

        assert!(model.begin_drag("item-1", Vec3::new(3.0, 0.0, 0.0)));
        assert!(model.update_drag(Vec3::new(3.0, 0.0, 0.0)));
        model.drop_drag();
        assert!(model.state().selected.contains(&0) && model.state().selected.contains(&1));
        assert!(!model.state().selected.contains(&2));

        // Release Shift and drag item 0 by (+2, +1): both selected items 0 and 1 move together,
        // while unselected item 2 stays put.
        model.patch_state(|b| b.shift = false);
        assert!(model.begin_drag("item-0", Vec3::new(0.0, 0.0, 0.0)));
        assert!(model.update_drag(Vec3::new(2.0, 1.0, 0.0)));
        model.drop_drag();
        assert!(model.state().items[0].distance(Vec3::new(2.0, 1.0, 0.0)) < 1e-4);
        assert!(model.state().items[1].distance(Vec3::new(5.0, 1.0, 0.0)) < 1e-4);
        assert!(model.state().items[2].distance(Vec3::new(6.0, 2.0, 0.0)) < 1e-4);

        // Dragging unselected item 2 moves only item 2 (single-node ergonomics intact).
        assert!(model.begin_drag("item-2", Vec3::new(6.0, 2.0, 0.0)));
        assert!(model.update_drag(Vec3::new(7.0, 3.0, 0.0)));
        model.drop_drag();
        assert!(model.state().items[0].distance(Vec3::new(2.0, 1.0, 0.0)) < 1e-4);
        assert!(model.state().items[2].distance(Vec3::new(7.0, 3.0, 0.0)) < 1e-4);
    }

    #[test]
    fn marquee_select_draws_overlay_supports_intersects_mode_and_rolls_back_on_cancel() {
        let initial = Board {
            items: vec![
                Vec3::new(-2.0, 0.0, 0.0),
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(8.0, 0.0, 0.0),
            ],
            selected: Selection::single(2),
            shift: false,
        };
        let mut model = DragModel::new(initial.clone(), board_view);

        assert!(model.begin_drag("bg", Vec3::new(-4.0, -2.0, 0.0)));
        assert!(model.update_drag(Vec3::new(4.0, 2.0, 0.0)));
        assert!(
            model.view().get("marquee-selection").is_some(),
            "marquee overlay must render live while dragging"
        );
        let preview_sel = &model.preview_drop_state().unwrap().selected;
        assert!(preview_sel.contains(&0) && preview_sel.contains(&1) && !preview_sel.contains(&2));

        // Escape cancel restores original selection `{2}`.
        model.cancel_drag();
        assert_eq!(model.state().selected, initial.selected);
        assert!(model.view().get("marquee-selection").is_none());

        // Dropping commits `{0, 1}`.
        assert!(model.begin_drag("bg", Vec3::new(-4.0, -2.0, 0.0)));
        assert!(model.update_drag(Vec3::new(4.0, 2.0, 0.0)));
        model.drop_drag();
        assert_eq!(model.state().selected, Selection::from_items([0, 1]));
    }

    #[test]
    fn group_rotate_and_group_scale_preserve_pivot_invariants() {
        let items = vec![
            Vec3::new(-2.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 0.0),
            Vec3::new(0.0, 2.0, 0.0),
        ];
        let pivot = centroid(items.iter().copied()).unwrap();

        // Rotate 90 degrees around Z around `pivot`.
        let mut rot_model = DragModel::new(items.clone(), move |_pts: &Vec<Vec3>| {
            let p = pivot;
            View::new().with(
                ViewNode::circle("ring", 1.0)
                    .at(p)
                    .draggable_in(DragSpace::plane(p, Dir3::Z), move || {
                        group_rotate(
                            p,
                            Dir3::Z,
                            0..3,
                            |v: &Vec<Vec3>, &i| v.get(i).copied(),
                            |v: &mut Vec<Vec3>, &i, pos| v[i] = pos,
                        )
                        .into()
                    }),
            )
        });
        assert!(rot_model.begin_drag("ring", pivot + Vec3::X));
        assert!(rot_model.update_drag(pivot + Vec3::Y));
        rot_model.drop_drag();
        for i in 0..3 {
            let d_before = items[i].distance(pivot);
            let d_after = rot_model.state()[i].distance(pivot);
            assert!((d_before - d_after).abs() < 1e-4);
            for j in (i + 1)..3 {
                let pair_before = items[i].distance(items[j]);
                let pair_after = rot_model.state()[i].distance(rot_model.state()[j]);
                assert!((pair_before - pair_after).abs() < 1e-4);
            }
        }

        // Scale 2x around `pivot` along X with reference_radius = 2.0 (delta = +2.0 -> 2x).
        let mut scale_model = DragModel::new(items.clone(), move |_pts: &Vec<Vec3>| {
            let p = pivot;
            View::new().with(
                ViewNode::rectangle("scale", Vec2::ONE)
                    .at(p)
                    .draggable_in(DragSpace::axis(p, Dir3::X), move || {
                        group_scale(
                            p,
                            2.0,
                            0.1,
                            0..3,
                            |v: &Vec<Vec3>, &i| v.get(i).copied(),
                            |v: &mut Vec<Vec3>, &i, pos| v[i] = pos,
                        )
                        .into()
                    }),
            )
        });
        assert!(scale_model.begin_drag("scale", pivot));
        assert!(scale_model.update_drag(pivot + Vec3::X * 2.0));
        scale_model.drop_drag();
        for (got, &orig) in scale_model.state().iter().zip(&items) {
            let expected = pivot + (orig - pivot) * 2.0;
            assert!(got.distance(expected) < 1e-4);
        }
        // Negative huge drag clamps safely to `min_scale = 0.1` without inverting.
        assert!(scale_model.begin_drag("scale", pivot));
        assert!(scale_model.update_drag(pivot - Vec3::X * 100.0));
        scale_model.drop_drag();
        let after_2x: Vec<Vec3> = items.iter().map(|p| pivot + (*p - pivot) * 2.0).collect();
        for (got, &prev) in scale_model.state().iter().zip(&after_2x) {
            let expected = pivot + (prev - pivot) * 0.1;
            assert!(got.distance(expected) < 1e-4);
        }
    }

    proptest! {
        #[test]
        fn marquee_select_is_invariant_to_corner_drag_order(
            x0 in -10.0_f32..10.0,
            y0 in -10.0_f32..10.0,
            dx in 0.2_f32..8.0,
            dy in 0.2_f32..8.0,
        ) {
            let base = Board {
                items: vec![
                    Vec3::new(-5.0, -3.0, 0.0),
                    Vec3::new(0.0, 0.0, 0.0),
                    Vec3::new(3.5, 2.0, 0.0),
                    Vec3::new(7.0, -4.0, 0.0),
                    Vec3::new(-2.0, 6.0, 0.0),
                ],
                selected: Selection::new(),
                shift: false,
            };
            let x1 = x0 + dx;
            let y1 = y0 + dy;
            let corners = [
                (Vec3::new(x0, y0, 0.0), Vec3::new(x1, y1, 0.0)),
                (Vec3::new(x1, y1, 0.0), Vec3::new(x0, y0, 0.0)),
                (Vec3::new(x0, y1, 0.0), Vec3::new(x1, y0, 0.0)),
                (Vec3::new(x1, y0, 0.0), Vec3::new(x0, y1, 0.0)),
            ];
            let mut results = Vec::new();
            for (from, to) in corners {
                let mut model = DragModel::new(base.clone(), board_view);
                prop_assert!(model.begin_drag("bg", from));
                prop_assert!(model.update_drag(to));
                model.drop_drag();
                results.push(model.state().selected.clone());
            }
            for result in &results[1..] {
                prop_assert_eq!(result, &results[0]);
            }
        }

        #[test]
        fn group_translate_conserves_pairwise_relative_offsets(
            dx in -15.0_f32..15.0,
            dy in -15.0_f32..15.0,
        ) {
            let base = Board {
                items: vec![
                    Vec3::new(-3.0, 1.5, 0.0),
                    Vec3::new(2.0, -4.0, 0.0),
                    Vec3::new(5.5, 3.0, 0.0),
                ],
                selected: Selection::from_items([0, 1, 2]),
                shift: false,
            };
            let mut model = DragModel::new(base.clone(), board_view);
            prop_assert!(model.begin_drag("item-0", base.items[0]));
            prop_assert!(model.update_drag(base.items[0] + Vec3::new(dx, dy, 0.0)));
            model.drop_drag();
            for i in 0..3 {
                for j in 0..3 {
                    let before = base.items[i] - base.items[j];
                    let after = model.state().items[i] - model.state().items[j];
                    prop_assert!(before.distance(after) < 1e-4);
                }
            }
        }
    }
}
