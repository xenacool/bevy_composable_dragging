//! Leaf value types and modifier option structs for [`crate::core`].

use std::borrow::Cow;

use bevy::math::Vec3;

use crate::owned::owned_fn;

/// The render layer for gizmo handles. They sit on this layer so they are always picked first,
/// even when scene geometry covers them. A camera that shows the scene should also show this
/// layer, which the plugin does by default.
pub const GIZMO_LAYER: usize = 31;

/// The stable, globally unique identifier that matches a node across different views.
pub type NodeId = Cow<'static, str>;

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
