//! Leaf value types and modifier option structs for [`crate::core`].

use std::borrow::Cow;

use bevy::ecs::error::BevyError;
use bevy::math::Vec3;
use bevy::prelude::EntityWorldMut;

use crate::owned::owned_fn;

/// The render layer for gizmo handles. They sit on this layer so they are always picked first,
/// even when scene geometry covers them. A camera that shows the scene should also show this
/// layer, which the plugin does by default.
pub const GIZMO_LAYER: usize = 31;

/// The stable, globally unique identifier that matches a node across different views.
pub type NodeId = Cow<'static, str>;

/// Evaluation phase passed to pass-aware [`ViewFn`](crate::ViewFn) builders.
///
/// World-scale editors can skip expensive geometry or texture synthesis during
/// [`Probe`](Self::Probe), emit cheap draft representations during
/// [`InteractiveDrag`](Self::InteractiveDrag), and trigger full-detail final synthesis only
/// during [`Settled`](Self::Settled).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EvalPass {
    /// Speculative evaluation to measure anchors, hit bounds, or solver costs.
    Probe,
    /// Live preview evaluation while a drag session is active.
    InteractiveDrag,
    /// Committed, idle, or settled scene evaluation.
    #[default]
    Settled,
}

/// What a node does when it exists in only one of the two views that are blended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Presence {
    /// Fades in or out by scaling its opacity, and is dropped once it is invisible. This is what
    /// Dragology does with elements that exist in one state only.
    #[default]
    Fade,
    /// Switches at the midpoint of the blend.
    Pop,
    /// Grows from (or shrinks into) the node with the given id: scale zero and opacity zero at
    /// that node's transform, as `dragologyEmergeFrom` does.
    Emerge {
        /// The node the node emerges from.
        from: NodeId,
    },
}

/// The node that a ray hit first, see [`View::hit_test`](crate::View::hit_test).
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    /// The node that was hit.
    pub id: NodeId,
    /// The distance from the origin of the ray to the hit.
    pub distance: f32,
    /// The world position of the hit.
    pub point: Vec3,
}

/// Candidate hit tracked during ray intersection tie-breaking.
pub(crate) struct HitCandidate {
    pub(crate) hit: Hit,
    pub(crate) exact: bool,
    pub(crate) perp_dist_sq: f32,
    pub(crate) is_gizmo: bool,
}

impl HitCandidate {
    /// Returns whether `self` beats `best` under exact, gizmo-layer, and slop priority rules.
    pub(crate) fn beats(&self, best: Option<&Self>) -> bool {
        let Some(best) = best else {
            return true;
        };
        if self.exact != best.exact {
            return self.exact;
        }
        if self.exact {
            #[allow(
                clippy::float_cmp,
                reason = "hits at exactly the same distance are the tie that is being broken"
            )]
            return if self.is_gizmo {
                best.hit.distance < self.hit.distance
                    || (best.hit.distance == self.hit.distance && best.hit.id != self.hit.id)
            } else {
                self.hit.distance <= best.hit.distance
            };
        }
        if self.is_gizmo != best.is_gizmo {
            return self.is_gizmo;
        }
        self.perp_dist_sq < best.perp_dist_sq
            || ((self.perp_dist_sq - best.perp_dist_sq).abs() <= f32::EPSILON
                && self.hit.distance <= best.hit.distance)
    }
}

/// How far a floating node is lifted by default, along the normal of the drag space, so it is
/// drawn above the others.
const DEFAULT_FLOATING_LIFT: f32 = 0.5;

owned_fn! {
    /// Maps the distance between the pointer and the node's drop position to the distance the
    /// floating node keeps from that position.
    pub(crate) Tether<>, TetherCall, (distance: f32) -> f32
}

/// Options of [`with_floating_options`](crate::DragSpec::with_floating_options). The defaults
/// match [`with_floating`](crate::DragSpec::with_floating).
#[derive(Clone)]
#[non_exhaustive]
pub struct FloatingOptions {
    /// How far the floating node is lifted along the normal of the drag space, so it is drawn
    /// above its neighbors. Zero keeps it in the plane of the drag.
    pub lift: f32,
    /// When set, a copy of the dragged node stays where dropping would put it, drawn with its
    /// alpha multiplied by this opacity. The copy has the id `ghost-<id>` and is not draggable.
    /// Nodes drawn with a gradient style are not faded, only nodes drawn from their color.
    pub ghost: Option<f32>,
    pub(crate) tether: Option<Tether>,
}

impl Default for FloatingOptions {
    fn default() -> Self {
        Self {
            lift: DEFAULT_FLOATING_LIFT,
            ghost: None,
            tether: None,
        }
    }
}

impl FloatingOptions {
    /// The defaults: a lift of half a unit, no ghost and no tether.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets [`lift`](Self::lift).
    #[must_use]
    pub fn with_lift(mut self, lift: f32) -> Self {
        self.lift = lift;
        self
    }

    /// Leaves a ghost of the dragged node at its drop position, with the given opacity.
    #[must_use]
    pub fn with_ghost(mut self, opacity: f32) -> Self {
        self.ghost = Some(opacity);
        self
    }

    /// Limits how far the floating node strays from where dropping would put it: `tether` maps
    /// the distance between the pointer and that position to the distance the node keeps, for
    /// example `|distance| distance.min(40.0)` for a leash or `|distance| distance * 0.5` for a
    /// rubber band.
    #[must_use]
    pub fn with_tether(
        mut self,
        tether: impl Fn(f32) -> f32 + Clone + Send + Sync + 'static,
    ) -> Self {
        self.tether = Some(Tether::new(tether));
        self
    }
}

/// How far overlay nodes are lifted by default so they are drawn above everything, including a
/// floating node (see [`with_floating`](crate::DragSpec::with_floating)).
const DEFAULT_OVERLAY_LIFT: f32 = 1.0;

/// Options of [`with_overlay_options`](crate::DragSpec::with_overlay_options). The defaults match
/// [`with_overlay`](crate::DragSpec::with_overlay).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct OverlayOptions {
    /// How far overlay nodes are lifted along the Z axis of their parent, so they are drawn above
    /// the preview, including a floating node. Zero leaves them where the overlay put them.
    pub lift: f32,
}

impl Default for OverlayOptions {
    fn default() -> Self {
        Self {
            lift: DEFAULT_OVERLAY_LIFT,
        }
    }
}

impl OverlayOptions {
    /// The defaults: a lift of one unit.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets [`lift`](Self::lift).
    #[must_use]
    pub fn with_lift(mut self, lift: f32) -> Self {
        self.lift = lift;
        self
    }
}

/// Options of [`with_snap_radius_options`](crate::DragSpec::with_snap_radius_options). The
/// defaults match [`with_snap_radius`](crate::DragSpec::with_snap_radius).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct SnapOptions {
    /// When set, snapping and unsnapping count as a switch of branch that blends the preview over
    /// this many seconds, instead of jumping.
    pub transition: Option<f32>,
    /// When set, a drag that is snapped to a state other than the one it started from continues
    /// as a new drag from that state (see [`with_chaining`](crate::DragSpec::with_chaining)).
    pub chain: bool,
}

impl SnapOptions {
    /// The defaults: no blending and no chaining.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets [`transition`](Self::transition).
    #[must_use]
    pub fn with_transition(mut self, seconds: f32) -> Self {
        self.transition = Some(seconds);
        self
    }

    /// Turns on [`chain`](Self::chain).
    #[must_use]
    pub fn with_chain(mut self) -> Self {
        self.chain = true;
        self
    }
}

/// What puts the scene of a node on its entity, built from the scene function of
/// [`ViewNode::with_scene`](crate::ViewNode::with_scene).
pub(crate) type SceneApplier = Box<dyn FnOnce(&mut EntityWorldMut) -> Result<(), BevyError> + Send>;

/// Lazily builds the scene of a node, so the scene function only runs for a node that appears
/// in the shown world and never for a speculative view.
pub(crate) type SceneFactory = Box<dyn Fn() -> SceneApplier + Send + Sync>;

/// Contiguous subtree metadata populated by [`View::push_subtree`](crate::View::push_subtree).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SubtreeMeta {
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) len: usize,
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) has_instanced: bool,
}

impl SubtreeMeta {
    pub(crate) const LEAF: Self = Self {
        len: 1,
        has_instanced: false,
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProbedPreview {
    Static,
    Dynamic,
}

/// The prefix that keeps overlay node ids separate from preview node ids.
const OVERLAY_PREFIX: &str = "overlay-";

pub(crate) fn prefixed_overlay_id(id: &str) -> NodeId {
    format!("{OVERLAY_PREFIX}{id}").into()
}

pub(crate) fn non_negative_finite(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}
