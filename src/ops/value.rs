//! The value operators `along_axis`, `around_axis` and `across_plane`, and their [`Snap`].
//!
//! Where [`vary`](super::vary) searches for the parameters that bring a node closest to the
//! pointer, these operators measure the pointer directly: the distance along an axis, the angle
//! around an axis, or the offset across a plane. The measured value is handed to a function that
//! applies it to the state, so they need no solver and are exact. They are the building blocks
//! of the handles of a [`Gizmo`](crate::gizmo::Gizmo).
//!
//! The preview shows the state with the value pulled towards the nearest step of the [`Snap`],
//! and releasing commits the state with the exact step. All values are measured from where the
//! drag started, so steps are steps of change, not positions on a fixed grid.

use std::f32::consts::{PI, TAU};

use bevy::math::{Vec2, Vec3};

use crate::behavior::{DragContext, Frame};
use crate::owned::owned_fn;
use crate::space::{DragSpace, Pointer};
use crate::spec::DragSpec;

/// How a measured value settles onto steps: the preview is pulled towards the nearest multiple
/// of `step` once the value is within `radius` of it, and a drop always commits that multiple.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    /// The distance between steps. Zero or less turns snapping off.
    pub step: f32,
    /// How close to a step the preview starts to be pulled towards it, as a distance in the unit
    /// of the value.
    pub radius: f32,
}

impl Snap {
    /// No snapping: the value is the measured one.
    pub const NONE: Self = Self {
        step: 0.0,
        radius: 0.0,
    };

    /// Steps of `step`, with a pull radius of a quarter of a step.
    #[must_use]
    pub fn step(step: f32) -> Self {
        Self {
            step,
            radius: step * 0.25,
        }
    }

    /// The same steps with another pull radius.
    #[must_use]
    pub fn within(self, radius: f32) -> Self {
        Self { radius, ..self }
    }

    /// The value shown in the preview and the value committed on drop for a measured `raw`
    /// value. The shown value is `raw` far from a step, and moves towards the nearest step along
    /// a smoothstep as `raw` gets closer to it: `lerp(raw, step, smoothstep(1 - distance /
    /// radius))`.
    #[must_use]
    pub fn apply(self, raw: f32) -> (f32, f32) {
        if self.step <= 0.0 || !self.step.is_finite() || !raw.is_finite() {
            return (raw, raw);
        }
        let snapped = (raw / self.step).round() * self.step;
        if self.radius <= 0.0 || !self.radius.is_finite() {
            return (raw, snapped);
        }
        let closeness = (1.0 - (raw - snapped).abs() / self.radius).clamp(0.0, 1.0);
        let pull = closeness * closeness * (3.0 - 2.0 * closeness);
        (raw + (snapped - raw) * pull, snapped)
    }

    /// Like [`apply`](Self::apply), but snaps to steps anchored at `origin` (`origin + k * step`)
    /// rather than multiples of `step` around `0.0`.
    #[must_use]
    pub fn apply_from(self, raw: f32, origin: f32) -> (f32, f32) {
        if !origin.is_finite() || origin == 0.0 {
            return self.apply(raw);
        }
        let (shown, committed) = self.apply(raw - origin);
        (shown + origin, committed + origin)
    }
}

/// Optional symmetric bounds applied to measured values, producing a non-zero overshoot gap
/// whenever the pointer exceeds `[min, max]`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ValueClamp {
    min: f32,
    max: f32,
}

impl ValueClamp {
    fn new(min: f32, max: f32) -> Option<Self> {
        if min.is_nan() || max.is_nan() {
            return None;
        }
        Some(Self {
            min: min.min(max),
            max: min.max(max),
        })
    }

    fn apply(self, raw: f32) -> (f32, f32) {
        if raw < self.min {
            (self.min, self.min - raw)
        } else if raw > self.max {
            (self.max, raw - self.max)
        } else {
            (raw, 0.0)
        }
    }
}

/// Configuration passed from [`Tracked`] to its compiled [`DragSpec`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct TrackConfig {
    snap: Snap,
    snap_origin: Vec2,
    clamp: Option<ValueClamp>,
    measured_gap: bool,
}

impl Default for TrackConfig {
    fn default() -> Self {
        Self {
            snap: Snap::NONE,
            snap_origin: Vec2::ZERO,
            clamp: None,
            measured_gap: false,
        }
    }
}

owned_fn! {
    /// Turns the state a drag started from and a measured value into a new state, or `None` when
    /// the intermediate value violates domain constraints.
    TryApply<S, V>, TryApplyCall, (state: &S, value: V) -> Option<S>
}

owned_fn! {
    /// Builds the spec of a value operator from its [`TrackConfig`].
    Build<S>, BuildCall, (config: TrackConfig) -> DragSpec<S>
}

/// A value operator whose snapping, clamping, and gap reporting can still be chosen: turn it into
/// a [`DragSpec`] with `into()`, or configure it first with [`snap`](Self::snap),
/// [`snap_origin`](Self::snap_origin), [`clamp`](Self::clamp), or
/// [`with_measured_gap`](Self::with_measured_gap).
pub struct Tracked<S> {
    build: Build<S>,
    config: TrackConfig,
}

impl<S> Clone for Tracked<S> {
    fn clone(&self) -> Self {
        Self {
            build: self.build.clone(),
            config: self.config,
        }
    }
}

impl<S> Tracked<S> {
    /// Snaps the value to steps. The default is [`Snap::NONE`].
    #[must_use]
    pub fn snap(mut self, snap: Snap) -> Self {
        self.config.snap = snap;
        self
    }

    /// Shifts the snap grid so steps fall at `origin + k * step` (for 2D plane drags, shifts both
    /// local axes by `origin`). Useful for aligning relative drag deltas to a fixed absolute grid.
    #[must_use]
    pub fn snap_origin(mut self, origin: f32) -> Self {
        self.config.snap_origin = Vec2::splat(origin);
        self
    }

    /// Shifts the snap grid independently along each local axis of [`across_plane`] /
    /// [`try_across_plane`].
    #[must_use]
    pub fn snap_origin_2d(mut self, origin: Vec2) -> Self {
        self.config.snap_origin = origin;
        self
    }

    /// Clamps measured values to `[min, max]` (ordered automatically if `min > max`; ignored if
    /// either bound is `NaN`) and reports overshoot beyond `[min, max]` as the frame's `gap` so
    /// the operator composes cleanly with [`closest`](super::closest) and
    /// [`when_far`](crate::DragSpec::when_far).
    #[must_use]
    pub fn clamp(mut self, min: f32, max: f32) -> Self {
        self.config.clamp = ValueClamp::new(min, max);
        self
    }

    /// Reports the true pointer distance (`context.gap_in(&view, &pointer)`) as the frame's `gap`
    /// instead of `0.0`.
    ///
    /// Useful for axis or plane drags whose node tracks the pointer and stops at domain clamps so
    /// [`closest`](super::closest) and [`when_far`](crate::DragSpec::when_far) can switch
    /// branches once the pointer pulls away. Avoid enabling this on pivot-centered
    /// [`around_axis`] rings where the node remains at the pivot while the pointer orbits.
    #[must_use]
    pub fn with_measured_gap(mut self) -> Self {
        self.config.measured_gap = true;
        self
    }
}

impl<S> From<Tracked<S>> for DragSpec<S> {
    fn from(tracked: Tracked<S>) -> Self {
        tracked.build.call(tracked.config)
    }
}

/// Measures a pointer into `(shown, committed, clamp_overshoot)` for one drag.
type Measure<V> = Box<dyn FnMut(&Pointer) -> (V, V, f32) + Send + Sync>;

owned_fn! {
    /// Starts a [`Measure`] for a drag in `space` of a node that started at `anchor`, grabbed at
    /// the point `grab_offset` away from it. The pointers it measures are the grab position of
    /// the node, that is the pointer with `grab_offset` taken off.
    StartMeasure<V>, StartMeasureCall, (space: &DragSpace, anchor: Vec3, grab_offset: Vec3) -> Measure<V>
}

/// The spec of a drag that applies a measured value to the state.
fn value_spec<S, V>(
    apply: TryApply<S, V>,
    start: StartMeasure<V>,
    measured_gap: bool,
) -> DragSpec<S>
where
    S: Clone + Send + Sync + 'static,
    V: Copy + Send + Sync + 'static,
{
    DragSpec::new(move |context: &DragContext<S>| {
        let state = context.start_state().clone();
        let space = context.space().clone();
        let anchor = context
            .anchor_in(&context.render(&state))
            .map_or(space.origin(), |anchor| space.project_point(anchor));
        let mut measure = start.call(&space, anchor, context.grab_offset());
        let apply = apply.clone();
        let context = context.clone();
        let mut last_shown = state.clone();
        let mut last_committed = state.clone();
        Box::new(move |pointer| {
            let (shown, committed, overshoot) = measure(&pointer);
            let rejected = match (apply.call(&state, shown), apply.call(&state, committed)) {
                (Some(next_shown), Some(next_committed)) => {
                    last_shown = next_shown;
                    last_committed = next_committed;
                    false
                }
                _ => true,
            };
            let view = context.render(&last_shown);
            let gap = if measured_gap || rejected {
                context.gap_in(&view, &pointer).max(overshoot)
            } else {
                overshoot
            };
            Frame::new(view, last_committed.clone(), gap)
        })
    })
}

fn tracked<S, V>(
    apply: impl Fn(&S, V) -> Option<S> + Clone + Send + Sync + 'static,
    start: impl Fn(&DragSpace, Vec3, Vec3, TrackConfig) -> Measure<V> + Clone + Send + Sync + 'static,
) -> Tracked<S>
where
    S: Clone + Send + Sync + 'static,
    V: Copy + Send + Sync + 'static,
{
    Tracked {
        build: Build::new(move |config| {
            let start = start.clone();
            value_spec(
                TryApply::new(apply.clone()),
                StartMeasure::new(move |space, anchor, grab| start(space, anchor, grab, config)),
                config.measured_gap,
            )
        }),
        config: TrackConfig::default(),
    }
}

fn clamp_and_snap_1d(raw: f32, config: TrackConfig, origin: f32) -> (f32, f32, f32) {
    let (clamped, overshoot) = match config.clamp {
        Some(bounds) => bounds.apply(raw),
        None => (raw, 0.0),
    };
    let (mut shown, mut committed) = config.snap.apply_from(clamped, origin);
    if let Some(bounds) = config.clamp {
        shown = shown.clamp(bounds.min, bounds.max);
        committed = committed.clamp(bounds.min, bounds.max);
    }
    (shown, committed, overshoot)
}

fn axis_measure(
    space: &DragSpace,
    anchor: Vec3,
    _grab: Vec3,
    config: TrackConfig,
) -> Measure<f32> {
    let space = space.clone();
    let origin = space.local(anchor).x;
    Box::new(move |pointer| {
        let raw = space.local(pointer.point).x - origin;
        clamp_and_snap_1d(raw, config, config.snap_origin.x)
    })
}

fn around_measure(
    space: &DragSpace,
    anchor: Vec3,
    grab: Vec3,
    config: TrackConfig,
) -> Measure<f32> {
    let space = space.clone();
    let angle_of = move |world: Vec3| {
        let local = space.local(world);
        local.y.atan2(local.x)
    };
    // The angle is the one of the pointer itself, so the node may sit on the pivot, as the
    // ring of a rotate handle does.
    let mut last = angle_of(anchor + grab);
    let mut turned = 0.0;
    Box::new(move |pointer| {
        let angle = angle_of(pointer.point + grab);
        turned += (angle - last + PI).rem_euclid(TAU) - PI;
        last = angle;
        clamp_and_snap_1d(turned, config, config.snap_origin.x)
    })
}

fn plane_measure(
    space: &DragSpace,
    anchor: Vec3,
    _grab: Vec3,
    config: TrackConfig,
) -> Measure<Vec3> {
    let space = space.clone();
    let start = space.local(anchor);
    let origin = space.from_local(Vec2::ZERO);
    Box::new(move |pointer| {
        let delta = space.local(pointer.point) - start;
        let (shown_x, snapped_x, over_x) = clamp_and_snap_1d(delta.x, config, config.snap_origin.x);
        let (shown_y, snapped_y, over_y) = clamp_and_snap_1d(delta.y, config, config.snap_origin.y);
        let overshoot = Vec2::new(over_x, over_y).length();
        (
            space.from_local(Vec2::new(shown_x, shown_y)) - origin,
            space.from_local(Vec2::new(snapped_x, snapped_y)) - origin,
            overshoot,
        )
    })
}

/// Drags the distance along the first axis of the space: the direction of an
/// [`Axis`](DragSpace::Axis) space. `apply` turns the distance travelled since the start of the
/// drag into a new state.
pub fn along_axis<S: Clone + Send + Sync + 'static>(
    apply: impl Fn(&S, f32) -> S + Clone + Send + Sync + 'static,
) -> Tracked<S> {
    try_along_axis(move |state, value| Some(apply(state, value)))
}

/// Fallible counterpart of [`along_axis`]: when `apply` returns `None`, the drag retains the last
/// valid state and reports the pointer distance as `gap` so outer operators such as
/// [`closest`](super::closest) and [`when_far`](crate::DragSpec::when_far) can switch branches.
pub fn try_along_axis<S: Clone + Send + Sync + 'static>(
    apply: impl Fn(&S, f32) -> Option<S> + Clone + Send + Sync + 'static,
) -> Tracked<S> {
    tracked(apply, axis_measure)
}

/// Drags the angle, in radians, of the pointer around the normal of the space, measured from the
/// pivot at the origin of a [`Plane`](DragSpace::Plane) space. The angle keeps counting past half a turn, so
/// a drag may spin more than once. `apply` turns the angle turned since the start of the drag
/// into a new state.
pub fn around_axis<S: Clone + Send + Sync + 'static>(
    apply: impl Fn(&S, f32) -> S + Clone + Send + Sync + 'static,
) -> Tracked<S> {
    try_around_axis(move |state, value| Some(apply(state, value)))
}

/// Fallible counterpart of [`around_axis`]: when `apply` returns `None`, the drag retains the last
/// valid state and reports the pointer distance as `gap`.
pub fn try_around_axis<S: Clone + Send + Sync + 'static>(
    apply: impl Fn(&S, f32) -> Option<S> + Clone + Send + Sync + 'static,
) -> Tracked<S> {
    tracked(apply, around_measure)
}

/// Drags the offset across the plane of the space, as a world vector in the plane. `apply` turns
/// the offset since the start of the drag into a new state. Steps apply to each of the two axes
/// of the plane separately.
pub fn across_plane<S: Clone + Send + Sync + 'static>(
    apply: impl Fn(&S, Vec3) -> S + Clone + Send + Sync + 'static,
) -> Tracked<S> {
    try_across_plane(move |state, value| Some(apply(state, value)))
}

/// Fallible counterpart of [`across_plane`]: when `apply` returns `None`, the drag retains the
/// last valid state and reports the pointer distance as `gap`.
pub fn try_across_plane<S: Clone + Send + Sync + 'static>(
    apply: impl Fn(&S, Vec3) -> Option<S> + Clone + Send + Sync + 'static,
) -> Tracked<S> {
    tracked(apply, plane_measure)
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use bevy::math::Dir3;

    use super::*;
    use crate::ops::{closest, state};
    use crate::view::{View, ViewNode};

    /// A node whose position, rotation and offset all come from the state.
    #[derive(Clone, Debug, Default, PartialEq)]
    struct Piece {
        x: f32,
        angle: f32,
        offset: Vec3,
    }

    fn view(piece: &Piece) -> View<Piece> {
        View::new().with(
            ViewNode::circle("item", 1.0)
                .at(Vec3::new(piece.x, 0.0, 0.0) + piece.offset)
                .with_rotation(bevy::math::Quat::from_rotation_z(piece.angle)),
        )
    }

    fn context(space: DragSpace, start: Piece) -> DragContext<Piece> {
        DragContext::new(view, "item".into(), start).with_space(space)
    }

    fn x_axis() -> DragSpace {
        DragSpace::axis(Vec3::ZERO, Dir3::X)
    }

    fn at(x: f32, y: f32) -> Pointer {
        Pointer::at(Vec3::new(x, y, 0.0))
    }

    #[test]
    fn no_snap_leaves_the_value_alone() {
        assert_eq!(Snap::NONE.apply(0.37), (0.37, 0.37));
        assert_eq!(Snap::step(0.0).apply(2.0), (2.0, 2.0));
    }

    #[test]
    fn a_value_far_from_a_step_is_shown_as_measured_and_commits_the_nearest_step() {
        let snap = Snap::step(1.0).within(0.2);
        let (shown, committed) = snap.apply(0.45);
        assert_eq!(shown, 0.45);
        assert_eq!(committed, 0.0);
        assert_eq!(snap.apply(0.55).1, 1.0);
        assert_eq!(snap.apply(-1.6).1, -2.0);
    }

    #[test]
    fn a_value_near_a_step_is_pulled_towards_it_smoothly() {
        let snap = Snap::step(1.0).within(0.2);
        let (at_edge, _) = snap.apply(0.2);
        assert!((at_edge - 0.2).abs() < 1e-6, "no pull at the edge");
        let (halfway, _) = snap.apply(0.1);
        assert!((halfway - 0.05).abs() < 1e-6, "smoothstep(0.5) is one half");
        let (on_step, _) = snap.apply(0.0);
        assert_eq!(on_step, 0.0);
        let pulled: Vec<f32> = [0.19, 0.15, 0.1, 0.05, 0.01]
            .iter()
            .map(|raw| snap.apply(*raw).0)
            .collect();
        assert!(
            pulled.windows(2).all(|pair| pair[1] < pair[0]),
            "{pulled:?}"
        );
        assert!((Snap::step(2.0).radius - 0.5).abs() < 1e-6);
        assert!((Snap::step(2.0).within(1.0).radius - 1.0).abs() < 1e-6);
    }

    #[test]
    fn along_axis_measures_the_distance_since_the_start() {
        let start = Piece::default();
        let spec: DragSpec<Piece> = along_axis(|piece: &Piece, distance| Piece {
            x: piece.x + distance,
            ..piece.clone()
        })
        .into();
        let mut behavior = spec.compile(&context(x_axis(), start));
        let frame = behavior(at(3.5, 7.0));
        assert!((frame.drop_state.x - 3.5).abs() < 1e-5);
        assert!((frame.view.world_position("item").unwrap().x - 3.5).abs() < 1e-5);
        assert_eq!(frame.gap, 0.0);
        let back = behavior(at(-2.0, 0.0));
        assert!((back.drop_state.x + 2.0).abs() < 1e-5);
    }

    #[test]
    fn along_axis_previews_the_pull_and_commits_the_step() {
        let spec: DragSpec<Piece> = along_axis(|piece: &Piece, distance| Piece {
            x: piece.x + distance,
            ..piece.clone()
        })
        .snap(Snap::step(0.5).within(0.1))
        .into();
        let mut behavior = spec.compile(&context(x_axis(), Piece::default()));
        let frame = behavior(at(1.53, 0.0));
        assert!((frame.drop_state.x - 1.5).abs() < 1e-5, "the drop is exact");
        let shown = frame.view.world_position("item").unwrap().x;
        assert!(
            shown > 1.5 && shown < 1.53,
            "the preview is pulled: {shown}"
        );
        let loose = behavior(at(1.7, 0.0));
        assert!((loose.view.world_position("item").unwrap().x - 1.7).abs() < 1e-5);
        assert!((loose.drop_state.x - 1.5).abs() < 1e-5);
    }

    #[test]
    fn around_axis_measures_the_angle_around_the_origin() {
        let start = Piece {
            x: 2.0,
            ..Piece::default()
        };
        let space = DragSpace::plane(Vec3::ZERO, Dir3::Z);
        let spec: DragSpec<Piece> = around_axis(|piece: &Piece, angle| Piece {
            angle: piece.angle + angle,
            ..piece.clone()
        })
        .snap(Snap::step(FRAC_PI_2).within(0.2))
        .into();
        let mut behavior = spec.compile(&context(space, start));
        // A pointer at 80 degrees around the origin settles on 90 degrees.
        let angle = 80_f32.to_radians();
        let frame = behavior(at(2.0 * angle.cos(), 2.0 * angle.sin()));
        assert!((frame.drop_state.angle - FRAC_PI_2).abs() < 1e-4);
        assert!((frame.view.world_position("item").unwrap().x - 2.0).abs() < 1e-4);
    }

    #[test]
    fn around_axis_keeps_counting_past_half_a_turn() {
        let space = DragSpace::plane(Vec3::ZERO, Dir3::Z);
        let spec: DragSpec<Piece> = around_axis(|_: &Piece, angle| Piece {
            angle,
            ..Piece::default()
        })
        .into();
        let start = Piece {
            x: 1.0,
            ..Piece::default()
        };
        let mut behavior = spec.compile(&context(space, start));
        let mut turned = 0.0;
        for degrees in (10..=370).step_by(20) {
            let angle = (degrees as f32).to_radians();
            turned = behavior(at(angle.cos(), angle.sin())).drop_state.angle;
        }
        assert!((turned - 370_f32.to_radians()).abs() < 1e-3, "{turned}");
        let back = behavior(at(1.0, -0.001));
        assert!(back.drop_state.angle > 6.0, "stays on the same turn");
    }

    #[test]
    fn across_plane_measures_an_offset_in_the_plane_and_snaps_each_axis() {
        let ground = DragSpace::plane(Vec3::ZERO, Dir3::Y);
        let spec: DragSpec<Piece> = across_plane(|piece: &Piece, offset: Vec3| Piece {
            offset: piece.offset + offset,
            ..piece.clone()
        })
        .snap(Snap::step(1.0).within(0.25))
        .into();
        let mut behavior = spec.compile(&context(ground, Piece::default()));
        let pointer = Pointer::at(Vec3::new(2.1, 0.0, 3.9));
        let frame = behavior(pointer);
        let committed = frame.drop_state.offset;
        assert!(
            committed.distance(Vec3::new(2.0, 0.0, 4.0)) < 1e-4,
            "{committed}"
        );
        assert!(committed.y.abs() < 1e-6, "the offset stays in the plane");
    }

    #[test]
    fn a_value_operator_wins_a_closest_against_a_state_with_a_gap() {
        let tracked: DragSpec<Piece> = along_axis(|piece: &Piece, distance| Piece {
            x: piece.x + distance,
            ..piece.clone()
        })
        .into();
        let home = Piece::default();
        let spec = closest([state(home.clone()).change_gap(|_| 3.0), tracked]);
        let frame = spec.compile(&context(x_axis(), home.clone()))(at(4.0, 0.0));
        assert!((frame.drop_state.x - 4.0).abs() < 1e-5);
        assert_ne!(frame.drop_state, home);
    }

    #[test]
    fn on_drop_replaces_the_committed_value() {
        let tracked: DragSpec<Piece> = along_axis(|piece: &Piece, distance| Piece {
            x: piece.x + distance,
            ..piece.clone()
        })
        .into();
        let replaced = Piece {
            x: 42.0,
            ..Piece::default()
        };
        let frame = tracked
            .on_drop(replaced.clone())
            .compile(&context(x_axis(), Piece::default()))(at(1.0, 0.0));
        assert_eq!(frame.drop_state, replaced);
        assert!((frame.view.world_position("item").unwrap().x - 1.0).abs() < 1e-5);
    }

    #[test]
    fn a_value_operator_can_chain_into_a_new_drag() {
        let tracked: DragSpec<Piece> = along_axis(|piece: &Piece, distance| Piece {
            x: piece.x + distance,
            ..piece.clone()
        })
        .into();
        let frame = tracked
            .with_chaining()
            .compile(&context(x_axis(), Piece::default()))(at(2.0, 0.0));
        assert!(frame.chain.is_some());
    }

    #[test]
    fn a_missing_node_gives_the_value_without_a_preview_anchor() {
        let tracked: DragSpec<Piece> = along_axis(|piece: &Piece, distance| Piece {
            x: piece.x + distance,
            ..piece.clone()
        })
        .into();
        let context = context(x_axis(), Piece::default()).with_dragged("missing");
        let frame = tracked.compile(&context)(at(1.0, 0.0));
        assert!((frame.drop_state.x - 1.0).abs() < 1e-5);
    }

    #[test]
    fn clamped_along_axis_reports_overshoot_and_composes_with_closest_and_when_far() {
        let detach = Piece {
            x: 10.0,
            ..Piece::default()
        };
        let slider: DragSpec<Piece> = along_axis(|piece: &Piece, distance| Piece {
            x: piece.x + distance,
            ..piece.clone()
        })
        .clamp(0.0, 2.0)
        .into();

        // With `when_far`: inside [0, 2] stays on slider; past x = 3.5 (overshoot > 1.0) switches.
        let with_far = slider.clone().when_far(state(detach.clone()), 1.0);
        let mut far_behavior = with_far.compile(&context(x_axis(), Piece::default()));
        let inside = far_behavior(at(1.5, 0.0));
        assert!((inside.drop_state.x - 1.5).abs() < 1e-5);
        assert_eq!(inside.gap, 0.0);
        let clamped_near = far_behavior(at(2.5, 0.0));
        assert!((clamped_near.drop_state.x - 2.0).abs() < 1e-5);
        assert!((clamped_near.gap - 0.5).abs() < 1e-5);
        let detached = far_behavior(at(3.5, 0.0));
        assert_eq!(detached.drop_state, detach);

        // With `closest`: discrete target at x = 4.0 wins once pointer passes x = 3.0.
        let target = Piece {
            x: 4.0,
            ..Piece::default()
        };
        let mut closest_behavior =
            closest([slider, state(target.clone())]).compile(&context(x_axis(), Piece::default()));
        let still_slider = closest_behavior(at(2.5, 0.0));
        assert!((still_slider.drop_state.x - 2.0).abs() < 1e-5);
        let switched = closest_behavior(at(3.5, 0.0));
        assert_eq!(switched.drop_state, target);
    }

    #[test]
    fn measured_gap_tracks_domain_clamp_in_apply() {
        let detach = Piece {
            x: 5.0,
            ..Piece::default()
        };
        let clamped_in_apply: DragSpec<Piece> = along_axis(|piece: &Piece, distance| Piece {
            x: (piece.x + distance).clamp(0.0, 2.0),
            ..piece.clone()
        })
        .with_measured_gap()
        .into();
        let mut behavior = closest([clamped_in_apply, state(detach.clone())])
            .compile(&context(x_axis(), Piece::default()));
        let within = behavior(at(1.2, 0.0));
        assert!((within.drop_state.x - 1.2).abs() < 1e-5);
        assert!(within.gap < 1e-5);
        let past = behavior(at(4.0, 0.0));
        assert_eq!(past.drop_state, detach);
    }

    #[test]
    fn try_value_operators_hold_last_valid_state_and_report_gap_on_none() {
        let fallback = Piece {
            x: 6.0,
            ..Piece::default()
        };
        let bounded: DragSpec<Piece> = try_along_axis(|piece: &Piece, distance| {
            let next = piece.x + distance;
            (0.0..=2.0).contains(&next).then(|| Piece {
                x: next,
                ..piece.clone()
            })
        })
        .into();
        let mut behavior = bounded.clone().compile(&context(x_axis(), Piece::default()));
        let ok = behavior(at(1.5, 0.0));
        assert!((ok.drop_state.x - 1.5).abs() < 1e-5);
        assert_eq!(ok.gap, 0.0);

        // Moving to x = 3.0 is rejected: last valid x = 1.5 is held and gap is |3.0 - 1.5| = 1.5.
        let rejected = behavior(at(3.0, 0.0));
        assert!((rejected.drop_state.x - 1.5).abs() < 1e-5);
        assert!((rejected.gap - 1.5).abs() < 1e-5);

        // Composing with `when_far` switches when rejection gap exceeds threshold.
        let mut far = bounded
            .when_far(state(fallback.clone()), 1.0)
            .compile(&context(x_axis(), Piece::default()));
        let _ = far(at(1.5, 0.0));
        let switched = far(at(3.0, 0.0));
        assert_eq!(switched.drop_state, fallback);

        // If the very first sample is rejected, start state is preserved.
        let reject_spec: DragSpec<Piece> = try_across_plane(|_: &Piece, _: Vec3| None).into();
        let mut reject_first = reject_spec.compile(&context(
            DragSpace::world_plane(0.0),
            Piece {
                x: 1.0,
                ..Piece::default()
            },
        ));
        let first = reject_first(at(4.0, 0.0));
        assert!((first.drop_state.x - 1.0).abs() < 1e-5);
        assert!((first.gap - 3.0).abs() < 1e-5);
    }

    #[test]
    fn snap_origin_aligns_deltas_to_fixed_grid() {
        // Start at x = 0.3; to land on integer world grid (0, 1, 2, ...), shift delta grid by -0.3.
        let start = Piece {
            x: 0.3,
            ..Piece::default()
        };
        let spec: DragSpec<Piece> = along_axis(|piece: &Piece, distance| Piece {
            x: piece.x + distance,
            ..piece.clone()
        })
        .snap(Snap::step(1.0).within(0.2))
        .snap_origin(-0.3)
        .into();
        let mut behavior = spec.compile(&context(x_axis(), start));
        // Dragging to x = 2.1 (delta = 1.8) snaps delta to 1.7 so final x = 2.0.
        let frame = behavior(at(2.1, 0.0));
        assert!((frame.drop_state.x - 2.0).abs() < 1e-5, "got {}", frame.drop_state.x);
    }

    mod props {
        use proptest::prelude::*;

        use super::*;

        proptest! {
            #[test]
            fn snap_apply_from_commits_on_grid_and_stays_monotonic(
                step in 0.05_f32..10.0,
                origin in -50.0_f32..50.0,
                a in -100.0_f32..100.0,
                b in -100.0_f32..100.0,
            ) {
                let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                let snap = Snap::step(step);
                let (shown_lo, commit_lo) = snap.apply_from(lo, origin);
                let (shown_hi, commit_hi) = snap.apply_from(hi, origin);
                prop_assert!(commit_lo <= commit_hi + 1e-4);
                prop_assert!(shown_lo.is_finite() && shown_hi.is_finite());
                // Committed values lie on `origin + k * step`.
                let k = ((commit_lo - origin) / step).round();
                prop_assert!(((origin + k * step) - commit_lo).abs() < 1e-3 * (1.0 + commit_lo.abs()));
            }

            #[test]
            fn clamp_never_exceeds_bounds_and_overshoot_matches_distance(
                min in -20.0_f32..20.0,
                max in -20.0_f32..20.0,
                step in 0.0_f32..5.0,
                raw in -50.0_f32..50.0,
            ) {
                let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
                let config = TrackConfig {
                    snap: if step > 0.05 { Snap::step(step) } else { Snap::NONE },
                    snap_origin: Vec2::ZERO,
                    clamp: ValueClamp::new(min, max),
                    measured_gap: false,
                };
                let (shown, committed, overshoot) = clamp_and_snap_1d(raw, config, 0.0);
                prop_assert!(shown >= lo - 1e-5 && shown <= hi + 1e-5);
                prop_assert!(committed >= lo - 1e-5 && committed <= hi + 1e-5);
                if raw < lo {
                    prop_assert!((overshoot - (lo - raw)).abs() < 1e-4);
                } else if raw > hi {
                    prop_assert!((overshoot - (raw - hi)).abs() < 1e-4);
                } else {
                    prop_assert!(overshoot.abs() < f32::EPSILON);
                }
            }
        }
    }
}
