//! Typed-port node-wiring drag operator and generic DAG cycle detection.
//!
//! [`would_create_cycle`] checks whether adding a directed edge `from -> to` closes a cycle in
//! any directed graph. [`wire_port`] builds a declarative port-wiring [`DragSpec`] with type
//! compatibility filtering, acyclicity enforcement, magnetic snapping to valid target ports,
//! live valid-target highlighting / rubber-band wire overlays, and automatic click-lock support
//! via [`ViewNode::with_click_lock`](crate::ViewNode::with_click_lock).

use std::collections::HashSet;
use std::hash::Hash;

use bevy::math::{Vec2, Vec3};

use crate::core::{DragContext, DragSpec, Frame, NodeId, ViewNode};
use crate::owned::owned_fn;

/// Default magnetic snap radius (in world/HUD units) for [`wire_port`].
const DEFAULT_WIRE_SNAP_RADIUS: f32 = 0.75;

/// Returns `true` if adding a directed edge `from -> to` would close a cycle (including a
/// self-loop `from == to`), given `outgoing` returning the existing outgoing neighbors of a node.
///
/// Uses an iterative visited-set DFS, so it terminates cleanly even if the input graph already
/// contains cycles.
#[must_use]
pub fn would_create_cycle<Id, I>(from: Id, to: Id, mut outgoing: impl FnMut(&Id) -> I) -> bool
where
    Id: Eq + Hash + Clone,
    I: IntoIterator<Item = Id>,
{
    if from == to {
        return true;
    }
    let mut seen = HashSet::new();
    let mut pending = vec![to];
    while let Some(node) = pending.pop() {
        if node == from {
            return true;
        }
        if seen.insert(node.clone()) {
            pending.extend(outgoing(&node));
        }
    }
    false
}

/// A candidate destination port for [`wire_port`].
#[derive(Clone, Debug, PartialEq)]
pub struct WireTarget<PortId, PortType> {
    /// Application identifier for the candidate target port.
    pub port: PortId,
    /// Type tag checked by the compatibility predicate.
    pub kind: PortType,
    /// Optional `ViewNode` id used to resolve the target's world position automatically when
    /// `position` is `None`.
    pub node_id: Option<NodeId>,
    /// Explicit world-space position of the target port. When `None`, resolved from `node_id` in
    /// the rendered `View`.
    pub position: Option<Vec3>,
}

impl<PortId, PortType> WireTarget<PortId, PortType> {
    /// Creates a candidate target port with the given id and type.
    #[must_use]
    pub fn new(port: PortId, kind: PortType) -> Self {
        Self {
            port,
            kind,
            node_id: None,
            position: None,
        }
    }

    /// Resolves this target's world position from the `ViewNode` with id `node_id`.
    #[must_use]
    pub fn on_node(mut self, node_id: impl Into<NodeId>) -> Self {
        self.node_id = Some(node_id.into());
        self
    }

    /// Sets an explicit world-space position for this target port.
    #[must_use]
    pub fn at(mut self, position: Vec3) -> Self {
        self.position = Some(position);
        self
    }

    /// Sets an explicit 2D (`z = 0`) position for this target port.
    #[must_use]
    pub fn at_xy(self, position: Vec2) -> Self {
        self.at(position.extend(0.0))
    }
}

/// Live drag feedback provided to [`WirePort::with_preview`] and [`WirePort::with_overlay`].
#[derive(Clone, Debug, PartialEq)]
pub struct WirePreview<PortId> {
    /// World-space origin of the wire (the source port's position).
    pub from: Vec3,
    /// World-space tip of the wire: the magnetically snapped target position when snapped, or
    /// the live pointer position when free.
    pub tip: Vec3,
    /// Currently snapped valid target port, if the pointer is within the snap radius.
    pub snapped: Option<PortId>,
    /// All targets that passed type compatibility and cycle/filter checks, paired with their
    /// resolved world positions so callers can highlight valid destinations live during drag.
    pub valid_targets: Vec<(PortId, Vec3)>,
}

owned_fn!(WireConnect<S, PortId>, WireConnectCall, (state: &S, from: &PortId, to: &PortId) -> S);
owned_fn!(WireCompat<PortType>, WireCompatCall, (from: &PortType, to: &PortType) -> bool);
owned_fn!(WireReject<PortId>, WireRejectCall, (from: &PortId, to: &PortId) -> bool);
owned_fn!(WirePreviewFn<S, PortId>, WirePreviewCall, (state: &S, preview: &WirePreview<PortId>) -> S);
owned_fn!(WireOverlayFn<S, PortId>, WireOverlayCall, (preview: &WirePreview<PortId>) -> Vec<ViewNode<S>>);
owned_fn!(WireLooseFn<S, PortId>, WireLooseCall, (state: &S, from: &PortId, tip: Vec3) -> S);

/// Builder for a typed-port node-wiring [`DragSpec`], created by [`wire_port`].
///
/// Converts into [`DragSpec<S>`] via `.into()` or [`into_spec`](Self::into_spec). Works with
/// held drags as well as click-to-wire / tap-to-wire when click-lock mode is enabled on the port
/// node or plugin.
#[derive(Clone)]
pub struct WirePort<S, PortId, PortType> {
    source_port: PortId,
    source_kind: PortType,
    source_position: Option<Vec3>,
    targets: Vec<WireTarget<PortId, PortType>>,
    snap_radius: f32,
    on_connect: WireConnect<S, PortId>,
    compatible: Option<WireCompat<PortType>>,
    reject: Option<WireReject<PortId>>,
    preview: Option<WirePreviewFn<S, PortId>>,
    overlay: Option<WireOverlayFn<S, PortId>>,
    on_loose: Option<WireLooseFn<S, PortId>>,
}

/// Starts building a typed-port wiring operator from `source_port` (of type `source_kind`) over
/// candidate `targets`, committing `on_connect(state, &source_port, &target_port)` when dropped
/// while magnetically snapped to a valid target.
#[must_use]
pub fn wire_port<S, PortId, PortType>(
    source_port: PortId,
    source_kind: PortType,
    targets: impl IntoIterator<Item = WireTarget<PortId, PortType>>,
    on_connect: impl Fn(&S, &PortId, &PortId) -> S + Clone + Send + Sync + 'static,
) -> WirePort<S, PortId, PortType>
where
    S: Clone + Send + Sync + 'static,
    PortId: Clone + PartialEq + Send + Sync + 'static,
    PortType: Clone + Send + Sync + 'static,
{
    WirePort {
        source_port,
        source_kind,
        source_position: None,
        targets: targets.into_iter().collect(),
        snap_radius: DEFAULT_WIRE_SNAP_RADIUS,
        on_connect: WireConnect::new(on_connect),
        compatible: None,
        reject: None,
        preview: None,
        overlay: None,
        on_loose: None,
    }
}

impl<S, PortId, PortType> WirePort<S, PortId, PortType>
where
    S: Clone + Send + Sync + 'static,
    PortId: Clone + PartialEq + Send + Sync + 'static,
    PortType: Clone + Send + Sync + 'static,
{
    /// Sets an explicit world-space origin for the wire instead of reading the dragged node's
    /// position from the rendered view.
    #[must_use]
    pub fn from_position(mut self, position: Vec3) -> Self {
        self.source_position = Some(position);
        self
    }

    /// Sets the magnetic snap radius (in world/HUD units) within which the pointer locks onto the
    /// nearest valid target port.
    #[must_use]
    pub fn with_snap_radius(mut self, radius: f32) -> Self {
        self.snap_radius = if radius.is_finite() {
            radius.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Filters candidate targets to those whose type is compatible with the source port's type.
    #[must_use]
    pub fn with_compatible(
        mut self,
        predicate: impl Fn(&PortType, &PortType) -> bool + Clone + Send + Sync + 'static,
    ) -> Self {
        self.compatible = Some(WireCompat::new(predicate));
        self
    }

    /// Excludes any candidate target for which `predicate(source_port, target_port)` returns
    /// `true` (for example, [`would_create_cycle`] or duplicate-edge checks).
    #[must_use]
    pub fn reject_if(
        mut self,
        predicate: impl Fn(&PortId, &PortId) -> bool + Clone + Send + Sync + 'static,
    ) -> Self {
        self.reject = Some(WireReject::new(predicate));
        self
    }

    /// Synthesizes a preview state from [`WirePreview`] while dragging (for apps that render
    /// rubber-band wires or port highlights from state). Dropping still commits via `on_connect`
    /// (when snapped) or `on_drop_loose` / `drag_start_state` (when loose).
    #[must_use]
    pub fn with_preview(
        mut self,
        preview: impl Fn(&S, &WirePreview<PortId>) -> S + Clone + Send + Sync + 'static,
    ) -> Self {
        self.preview = Some(WirePreviewFn::new(preview));
        self
    }

    /// Adds pure preview overlay [`ViewNode`]s (such as a live rubber-band wire and glowing halos
    /// on every valid target in [`WirePreview::valid_targets`]) without mutating state `S`.
    #[must_use]
    pub fn with_overlay(
        mut self,
        overlay: impl Fn(&WirePreview<PortId>) -> Vec<ViewNode<S>> + Clone + Send + Sync + 'static,
    ) -> Self {
        self.overlay = Some(WireOverlayFn::new(overlay));
        self
    }

    /// Sets the state committed when the wire is dropped away from any valid target port. By
    /// default, dropping loose leaves `drag_start_state` unchanged.
    #[must_use]
    pub fn on_drop_loose(
        mut self,
        on_loose: impl Fn(&S, &PortId, Vec3) -> S + Clone + Send + Sync + 'static,
    ) -> Self {
        self.on_loose = Some(WireLooseFn::new(on_loose));
        self
    }

    /// Compiles this builder into a [`DragSpec<S>`].
    #[must_use]
    pub fn into_spec(self) -> DragSpec<S> {
        DragSpec::new(move |context: &DragContext<S>| {
            let context = context.clone();
            let (start_state, base_view) = context.start_snapshot();
            let grab_offset = context.grab_offset();
            let from = self
                .source_position
                .or_else(|| base_view.world_position(context.dragged()))
                .unwrap_or(Vec3::ZERO);

            let valid_targets: Vec<(PortId, Vec3)> = self
                .targets
                .iter()
                .filter(|target| {
                    self.compatible
                        .as_ref()
                        .is_none_or(|pred| pred.call(&self.source_kind, &target.kind))
                })
                .filter(|target| {
                    self.reject
                        .as_ref()
                        .is_none_or(|pred| !pred.call(&self.source_port, &target.port))
                })
                .filter_map(|target| {
                    let pos = target.position.or_else(|| {
                        target
                            .node_id
                            .as_deref()
                            .and_then(|id| base_view.world_position(id))
                    })?;
                    pos.is_finite().then(|| (target.port.clone(), pos))
                })
                .collect();

            let source_port = self.source_port.clone();
            let snap_radius = self.snap_radius;
            let on_connect = self.on_connect.clone();
            let preview_fn = self.preview.clone();
            let overlay_fn = self.overlay.clone();
            let on_loose = self.on_loose.clone();

            Box::new(move |pointer| {
                let raw_tip = pointer.point + grab_offset;
                let tip_point = if raw_tip.is_finite() { raw_tip } else { from };

                // Find nearest valid target within `snap_radius`.
                let mut best: Option<(usize, f32, Vec3)> = None;
                for (index, (_, pos)) in valid_targets.iter().enumerate() {
                    let dist = tip_point.distance(*pos);
                    if dist <= snap_radius && best.is_none_or(|(_, best_dist, _)| dist < best_dist)
                    {
                        best = Some((index, dist, *pos));
                    }
                }

                let (snapped_index, snapped_port, tip, gap) = match best {
                    Some((idx, dist, pos)) => {
                        (Some(idx), Some(valid_targets[idx].0.clone()), pos, dist)
                    }
                    None => (None, None, tip_point, 0.0),
                };

                let preview = WirePreview {
                    from,
                    tip,
                    snapped: snapped_port.clone(),
                    valid_targets: valid_targets.clone(),
                };

                let drop_state = match &snapped_port {
                    Some(target) => on_connect.call(&start_state, &source_port, target),
                    None => match &on_loose {
                        Some(loose) => loose.call(&start_state, &source_port, tip),
                        None => start_state.clone(),
                    },
                };

                let mut view = match &preview_fn {
                    Some(make_preview) => {
                        let preview_state = make_preview.call(&start_state, &preview);
                        context.render(&preview_state)
                    }
                    None => {
                        if snapped_port.is_some() {
                            context.render(&drop_state)
                        } else {
                            base_view.clone()
                        }
                    }
                };
                if let Some(make_overlay) = &overlay_fn {
                    for node in make_overlay.call(&preview) {
                        view.push(node);
                    }
                }

                let mut frame = Frame::new(view, drop_state, gap);
                if let Some(idx) = snapped_index {
                    frame = frame.in_branch(idx);
                }
                frame.branch_transition = Some(0.0);
                frame
            })
        })
    }
}

#[expect(
    clippy::from_over_into,
    reason = "keeps dependency direction strictly downward from ops::wire to core::DragSpec"
)]
impl<S, PortId, PortType> Into<DragSpec<S>> for WirePort<S, PortId, PortType>
where
    S: Clone + Send + Sync + 'static,
    PortId: Clone + PartialEq + Send + Sync + 'static,
    PortType: Clone + Send + Sync + 'static,
{
    fn into(self) -> DragSpec<S> {
        self.into_spec()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::core::{View, ViewNode};
    use crate::model::DragModel;
    use crate::space::DragSpace;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum PortKind {
        Float,
        Color,
    }

    #[derive(Clone, Debug, PartialEq)]
    struct NodeGraph {
        /// Directed edges `(from_node, to_node)`.
        edges: Vec<(usize, usize)>,
        /// Port world positions for nodes `0..4`.
        positions: [Vec2; 4],
        kinds: [PortKind; 4],
    }

    impl NodeGraph {
        fn initial() -> Self {
            // Existing chain: 0 -> 1 -> 2, and node 3 has an incompatible `Color` port.
            Self {
                edges: vec![(0, 1), (1, 2)],
                positions: [
                    Vec2::new(0.0, 0.0),
                    Vec2::new(3.0, 0.0),
                    Vec2::new(6.0, 0.0),
                    Vec2::new(6.0, 3.0),
                ],
                kinds: [
                    PortKind::Float,
                    PortKind::Float,
                    PortKind::Float,
                    PortKind::Color,
                ],
            }
        }
    }

    fn graph_view(state: &NodeGraph) -> View<NodeGraph> {
        let mut view = View::new();
        for node in 0..4 {
            let targets: Vec<_> = (0..4)
                .map(|dst| WireTarget::new(dst, state.kinds[dst]).on_node(format!("port-{dst}")))
                .collect();
            let edges_for_cycle = state.edges.clone();
            let spec = wire_port(node, state.kinds[node], targets, |s: &NodeGraph, &a, &b| {
                let mut next = s.clone();
                if !next.edges.contains(&(a, b)) {
                    next.edges.push((a, b));
                }
                next
            })
            .with_snap_radius(1.0)
            .with_compatible(|a, b| a == b)
            .reject_if(move |&from, &to| {
                would_create_cycle(from, to, |&n| {
                    edges_for_cycle
                        .iter()
                        .filter_map(move |&(u, v)| (u == n).then_some(v))
                })
            })
            .with_overlay(|preview| {
                let mut nodes = vec![
                    ViewNode::rectangle("rubber-band", Vec2::new(0.2, 0.2)).at(preview.tip),
                ];
                for (id, pos) in &preview.valid_targets {
                    nodes.push(ViewNode::circle(format!("valid-{id}"), 0.5).at(*pos));
                }
                nodes
            });

            view.push(
                ViewNode::circle(format!("port-{node}"), 0.6)
                    .at_xy(state.positions[node])
                    .with_click_lock(true)
                    .draggable_in(DragSpace::world_plane(0.0), move || spec.clone().into()),
            );
        }
        view
    }

    #[test]
    fn wire_port_filters_types_rejects_cycles_snaps_magnetically_and_overlays_valid_targets() {
        let initial = NodeGraph::initial();
        let mut model = DragModel::new(initial.clone(), graph_view);

        // Drag from node 2:
        // - node 2 -> self-loop (rejected)
        // - node 0 -> closes cycle 2 -> 0 -> 1 -> 2 (rejected)
        // - node 1 -> closes cycle 2 -> 1 -> 2 (rejected)
        // - node 3 -> incompatible Color != Float (rejected)
        // Therefore zero targets are valid when wiring out of node 2!
        assert!(model.begin_drag("port-2", Vec3::new(6.0, 0.0, 0.0)));
        assert!(model.update_drag(Vec3::new(0.0, 0.0, 0.0)));
        assert_eq!(model.preview_drop_state(), Some(&initial));
        assert!(model.view().get("valid-0").is_none());
        assert!(model.view().get("valid-1").is_none());
        assert!(model.view().get("valid-3").is_none());
        model.drop_drag();
        assert_eq!(model.state(), &initial);

        // Drag from node 0:
        // - node 0 -> self-loop (rejected)
        // - node 1, 2 -> valid Float targets (no cycle!)
        // - node 3 -> Color != Float (rejected)
        assert!(model.begin_drag("port-0", Vec3::new(0.0, 0.0, 0.0)));
        // Move near incompatible node 3 (6.0, 3.0): must NOT snap or connect.
        assert!(model.update_drag(Vec3::new(6.0, 3.0, 0.0)));
        assert_eq!(model.preview_drop_state(), Some(&initial));
        assert!(model.view().get("valid-1").is_some());
        assert!(model.view().get("valid-2").is_some());
        assert!(model.view().get("valid-3").is_none());

        // Move within snap_radius (1.0) of valid node 2 (6.0, 0.0): snaps tip to (6.0, 0.0) and previews edge (0, 2).
        assert!(model.update_drag(Vec3::new(5.4, 0.2, 0.0)));
        let band_pos = model.view().world_position("rubber-band").unwrap();
        assert!(
            band_pos.distance(Vec3::new(6.0, 0.0, 0.0)) < 1e-4,
            "tip should magnetically snap to target port 2: got {band_pos}"
        );
        assert!(model.preview_drop_state().unwrap().edges.contains(&(0, 2)));

        // Move outside snap_radius to empty space and drop: no broken edge committed.
        assert!(model.update_drag(Vec3::new(3.0, 4.0, 0.0)));
        assert_eq!(model.preview_drop_state(), Some(&initial));
        model.drop_drag();
        assert_eq!(model.state(), &initial);

        // Drag again and drop snapped on node 2: commits edge (0, 2).
        assert!(model.begin_drag("port-0", Vec3::new(0.0, 0.0, 0.0)));
        assert!(model.update_drag(Vec3::new(5.5, 0.0, 0.0)));
        model.drop_drag();
        assert!(model.state().edges.contains(&(0, 2)));
    }

    proptest! {
        #[test]
        fn generic_would_create_cycle_matches_warshall_transitive_closure(
            edges in prop::collection::vec((0_usize..7, 0_usize..7), 0..24),
        ) {
            let mut adj = [[false; 7]; 7];
            for &(u, v) in &edges {
                adj[u][v] = true;
            }
            let mut reach = adj;
            for (i, row) in reach.iter_mut().enumerate() {
                row[i] = true;
            }
            for k in 0..7 {
                for i in 0..7 {
                    for j in 0..7 {
                        reach[i][j] = reach[i][j] || (reach[i][k] && reach[k][j]);
                    }
                }
            }
            for (to, row) in reach.iter().enumerate() {
                for (from, &reaches_from) in row.iter().enumerate() {
                    let got = would_create_cycle(from, to, |&n| {
                        (0..7).filter(move |&next| adj[n][next])
                    });
                    prop_assert_eq!(got, reaches_from);
                }
            }
        }
    }
}
