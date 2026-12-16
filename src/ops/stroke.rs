//! Continuous stroke-accumulation drag operators.
//!
//! [`paint_stroke`] and [`paint_polyline`] accumulate pointer samples from drag start to release,
//! preview the full accumulated stroke from `drag_start_state`, commit once on drop, and roll
//! back the entire stroke cleanly on cancel (`Escape`).

use bevy::math::Vec3;

use crate::behavior::{DragContext, Frame};
use crate::spec::DragSpec;

/// Configuration for [`paint_stroke_with`] and [`paint_polyline_with`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokeOptions {
    /// Minimum world-space distance a new pointer sample must move from the previous recorded
    /// sample before another segment/point is appended. Default is `0.0` (every moved sample is
    /// recorded).
    pub min_distance: f32,
    /// Optional maximum sub-segment length (in world units). When `Some(step)` with `step > 0.0`,
    /// a fast pointer jump from `from` to `to` is subdivided into equal sub-segments of length
    /// `<= step` so custom brush callbacks never leave beaded gaps. `None` (default) passes each
    /// `(from, to)` segment directly (ideal for analytic segment sweeps such as
    /// [`Heightmap::raised_segment`](crate::heightmap::Heightmap::raised_segment)).
    pub max_step: Option<f32>,
}

impl Default for StrokeOptions {
    fn default() -> Self {
        Self {
            min_distance: 0.0,
            max_step: None,
        }
    }
}

impl StrokeOptions {
    /// Creates default stroke options (`min_distance: 0.0`, `max_step: None`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ignores micro-jitter moves shorter than `distance` world units.
    #[must_use]
    pub fn with_min_distance(mut self, distance: f32) -> Self {
        self.min_distance = if distance.is_finite() {
            distance.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Subdivides long pointer jumps into consecutive segments of length at most `step`.
    #[must_use]
    pub fn with_max_step(mut self, step: f32) -> Self {
        self.max_step = (step.is_finite() && step > 0.0).then_some(step);
        self
    }
}

/// Continuously accumulates pointer segments `(from, to)` in world space over the course of a
/// drag, folding each segment onto the running stroke state via `apply`.
///
/// The first pointer frame applies from the initial press point to the first drag sample so even
/// rapid flicks leave no gap at the start of the stroke; taps without movement apply a single
/// point segment `(p, p)`. Live frames preview the entire accumulated stroke while leaving
/// [`DragModel::state`](crate::DragModel::state) untouched until release, so dropping commits one
/// atomic transaction and cancelling rolls back the whole stroke cleanly.
pub fn paint_stroke<S: Clone + Send + Sync + 'static>(
    apply: impl Fn(&S, Vec3, Vec3) -> S + Clone + Send + Sync + 'static,
) -> DragSpec<S> {
    paint_stroke_with(StrokeOptions::default(), apply)
}

/// Like [`paint_stroke`], configured with [`StrokeOptions`] (`min_distance` and optional
/// `max_step` sub-segment subdivision).
pub fn paint_stroke_with<S: Clone + Send + Sync + 'static>(
    options: StrokeOptions,
    apply: impl Fn(&S, Vec3, Vec3) -> S + Clone + Send + Sync + 'static,
) -> DragSpec<S> {
    let min_distance = if options.min_distance.is_finite() {
        options.min_distance.max(0.0)
    } else {
        0.0
    };
    let max_step = options
        .max_step
        .filter(|step| step.is_finite() && *step > 0.0);

    DragSpec::new(move |context: &DragContext<S>| {
        let context = context.clone();
        let apply = apply.clone();
        let grab_offset = context.grab_offset();
        let initial_point = context
            .render(context.start_state())
            .world_position(context.dragged())
            .map(|anchor| context.space().project_point(anchor) + grab_offset)
            .filter(|point| point.is_finite());

        let mut accumulated = context.start_state().clone();
        let mut last_point: Option<Vec3> = None;
        let mut cached_view = None;

        Box::new(move |pointer| {
            let current = pointer.point + grab_offset;
            if !current.is_finite() {
                let view = cached_view
                    .clone()
                    .unwrap_or_else(|| context.render(&accumulated));
                return Frame::new(view, accumulated.clone(), 0.0);
            }

            let segment = match last_point {
                None => Some((initial_point.unwrap_or(current), current)),
                Some(prev) => (prev.distance(current) >= min_distance
                    && prev.distance_squared(current) > 0.0)
                    .then_some((prev, current)),
            };

            if let Some((from, to)) = segment {
                apply_subdivided(&mut accumulated, from, to, max_step, &apply);
                last_point = Some(to);
                let view = context.render(&accumulated);
                cached_view = Some(view.clone());
                return Frame::new(view, accumulated.clone(), 0.0);
            }

            let view = cached_view
                .clone()
                .unwrap_or_else(|| context.render(&accumulated));
            Frame::new(view, accumulated.clone(), 0.0)
        })
    })
}

/// Continuously accumulates the full world-space polyline `&[Vec3]` from drag start to release
/// and evaluates `apply(drag_start_state, &points)` to synthesize each preview frame.
///
/// Useful for vector sketching, spline fitting, or non-self-overlapping stroke brushes where the
/// stroke is computed globally from `drag_start_state` and the complete point trail.
pub fn paint_polyline<S: Clone + Send + Sync + 'static>(
    apply: impl Fn(&S, &[Vec3]) -> S + Clone + Send + Sync + 'static,
) -> DragSpec<S> {
    paint_polyline_with(StrokeOptions::default(), apply)
}

/// Like [`paint_polyline`], configured with [`StrokeOptions`].
pub fn paint_polyline_with<S: Clone + Send + Sync + 'static>(
    options: StrokeOptions,
    apply: impl Fn(&S, &[Vec3]) -> S + Clone + Send + Sync + 'static,
) -> DragSpec<S> {
    let min_distance = if options.min_distance.is_finite() {
        options.min_distance.max(0.0)
    } else {
        0.0
    };
    let max_step = options
        .max_step
        .filter(|step| step.is_finite() && *step > 0.0);

    DragSpec::new(move |context: &DragContext<S>| {
        let context = context.clone();
        let apply = apply.clone();
        let grab_offset = context.grab_offset();
        let initial_point = context
            .render(context.start_state())
            .world_position(context.dragged())
            .map(|anchor| context.space().project_point(anchor) + grab_offset)
            .filter(|point| point.is_finite());

        let mut points: Vec<Vec3> = Vec::new();
        let mut last_state = context.start_state().clone();
        let mut cached_view = None;

        Box::new(move |pointer| {
            let current = pointer.point + grab_offset;
            if !current.is_finite() {
                let view = cached_view
                    .clone()
                    .unwrap_or_else(|| context.render(&last_state));
                return Frame::new(view, last_state.clone(), 0.0);
            }

            let changed = if let Some(&prev) = points.last() {
                let dist = prev.distance(current);
                if dist >= min_distance && dist > 0.0 {
                    push_subdivided(&mut points, prev, current, max_step);
                    true
                } else {
                    false
                }
            } else {
                if let Some(start) = initial_point {
                    points.push(start);
                    if start.distance_squared(current) > f32::EPSILON {
                        push_subdivided(&mut points, start, current, max_step);
                    }
                } else {
                    points.push(current);
                }
                true
            };

            if changed {
                last_state = apply(context.start_state(), &points);
                let view = context.render(&last_state);
                cached_view = Some(view.clone());
                return Frame::new(view, last_state.clone(), 0.0);
            }

            let view = cached_view
                .clone()
                .unwrap_or_else(|| context.render(&last_state));
            Frame::new(view, last_state.clone(), 0.0)
        })
    })
}

fn apply_subdivided<S>(
    state: &mut S,
    from: Vec3,
    to: Vec3,
    max_step: Option<f32>,
    apply: &impl Fn(&S, Vec3, Vec3) -> S,
) {
    let Some(step) = max_step else {
        *state = apply(state, from, to);
        return;
    };
    let dist = from.distance(to);
    if dist <= step {
        *state = apply(state, from, to);
        return;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "segment subdivision count is positive and clamped"
    )]
    let count = (dist / step).ceil().min(4096.0) as usize;
    let mut prev = from;
    for i in 1..=count {
        let next = from.lerp(to, i as f32 / count as f32);
        *state = apply(state, prev, next);
        prev = next;
    }
}

fn push_subdivided(points: &mut Vec<Vec3>, from: Vec3, to: Vec3, max_step: Option<f32>) {
    let Some(step) = max_step else {
        points.push(to);
        return;
    };
    let dist = from.distance(to);
    if dist <= step {
        points.push(to);
        return;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "polyline subdivision count is positive and clamped"
    )]
    let count = (dist / step).ceil().min(4096.0) as usize;
    for i in 1..=count {
        points.push(from.lerp(to, i as f32 / count as f32));
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "basic-terrain")]
    use bevy::math::Dir3;
    use bevy::math::{Vec2, Vec3};

    use super::*;
    use crate::model::{DragLifecycleEvent, DragModel};
    use crate::space::DragSpace;
    use crate::view::{View, ViewNode};

    #[derive(Clone, Debug, PartialEq)]
    struct Canvas {
        segments: Vec<(Vec3, Vec3)>,
    }

    fn canvas_view(_canvas: &Canvas) -> View<Canvas> {
        View::new().with(
            ViewNode::rectangle("canvas", Vec2::splat(20.0))
                .at(Vec3::new(3.0, -2.0, 0.0))
                .draggable_in(DragSpace::world_plane(0.0), || {
                    paint_stroke(|state: &Canvas, from, to| {
                        let mut segments = state.segments.clone();
                        segments.push((from, to));
                        Canvas { segments }
                    })
                }),
        )
    }

    #[test]
    fn paint_stroke_accumulates_segments_commits_atomically_and_rolls_back_on_cancel() {
        let start = Canvas {
            segments: Vec::new(),
        };
        let mut model = DragModel::new(start.clone(), canvas_view);

        // Press at (-4, 1, 0), jump rapidly to (0, 1, 0), then to (5, 4, 0), then cancel.
        assert!(model.begin_drag("canvas", Vec3::new(-4.0, 1.0, 0.0)));
        assert!(model.update_drag(Vec3::new(0.0, 1.0, 0.0)));
        assert!(model.update_drag(Vec3::new(5.0, 4.0, 0.0)));
        assert_eq!(model.state(), &start, "pre-drop state must remain untouched");
        assert_eq!(
            model.preview_drop_state().unwrap().segments,
            vec![
                (Vec3::new(-4.0, 1.0, 0.0), Vec3::new(0.0, 1.0, 0.0)),
                (Vec3::new(0.0, 1.0, 0.0), Vec3::new(5.0, 4.0, 0.0)),
            ]
        );

        // Cancelling rolls back the entire stroke cleanly.
        model.cancel_drag();
        assert_eq!(model.state(), &start);
        assert_eq!(model.preview_drop_state(), None);
        let _ = model.drain_events();

        // Repeating the stroke and dropping commits once as an atomic transaction.
        assert!(model.begin_drag("canvas", Vec3::new(-4.0, 1.0, 0.0)));
        assert!(model.update_drag(Vec3::new(0.0, 1.0, 0.0)));
        assert!(model.update_drag(Vec3::new(5.0, 4.0, 0.0)));
        model.drop_drag();
        assert_eq!(model.state().segments.len(), 2);
        let events = model.drain_events();
        assert_eq!(events.len(), 2);
        assert!(matches!(
            &events[1],
            DragLifecycleEvent::Committed { before, after, .. }
                if before.segments.is_empty() && after.segments.len() == 2
        ));
    }

    #[test]
    fn paint_stroke_with_max_step_subdivides_fast_jumps() {
        let mut model = DragModel::new(
            Canvas {
                segments: Vec::new(),
            },
            |_: &Canvas| {
                View::new().with(
                    ViewNode::rectangle("canvas", Vec2::splat(20.0)).draggable_in(
                        DragSpace::world_plane(0.0),
                        || {
                            paint_stroke_with(
                                StrokeOptions::new().with_max_step(2.0),
                                |state: &Canvas, from, to| {
                                    let mut segments = state.segments.clone();
                                    segments.push((from, to));
                                    Canvas { segments }
                                },
                            )
                        },
                    ),
                )
            },
        );
        assert!(model.begin_drag("canvas", Vec3::new(0.0, 0.0, 0.0)));
        assert!(model.update_drag(Vec3::new(10.0, 0.0, 0.0)));
        model.drop_drag();
        assert_eq!(model.state().segments.len(), 5);
        for (a, b) in &model.state().segments {
            assert!(a.distance(*b) <= 2.0 + 1e-4);
        }
        assert!(model.state().segments[0].0.distance(Vec3::ZERO) < 1e-4);
        assert!(
            model
                .state()
                .segments
                .last()
                .unwrap()
                .1
                .distance(Vec3::new(10.0, 0.0, 0.0))
                < 1e-4
        );
    }

    #[cfg(feature = "basic-terrain")]
    #[test]
    fn paint_stroke_with_heightmap_raised_segment_leaves_zero_gaps_and_rolls_back() {
        use bevy::math::UVec2;

        use crate::heightmap::{Brush, Grid, Heightmap};

        let grid = Grid::new(UVec2::splat(2), 10, Vec2::splat(-5.0), 0.5);
        let flat = Heightmap::new(grid, 0.0, -2.0, 4.0);
        let mut model = DragModel::new(flat.clone(), |_map: &Heightmap| {
            View::new().with(
                ViewNode::rectangle("ground", Vec2::splat(10.0))
                    .at(Vec3::ZERO)
                    .draggable_in(DragSpace::plane(Vec3::ZERO, Dir3::Y), || {
                        paint_stroke(|m: &Heightmap, from, to| {
                            m.raised_segment(
                                Vec2::new(from.x, from.z),
                                Vec2::new(to.x, to.z),
                                &Brush {
                                    center: Vec2::ZERO,
                                    radius: 1.0,
                                    amount: 1.2,
                                    falloff: 0.8,
                                },
                            )
                        })
                    }),
            )
        });
        // Single huge fast jump across the terrain: (-3, 0, -3) -> (3, 0, 3).
        assert!(model.begin_drag("ground", Vec3::new(-3.0, 0.0, -3.0)));
        assert!(model.update_drag(Vec3::new(3.0, 0.0, 3.0)));
        let preview = model.preview_drop_state().unwrap();
        for i in 0..=20 {
            let t = i as f32 / 20.0;
            let p = Vec2::new(-3.0, -3.0).lerp(Vec2::new(3.0, 3.0), t);
            assert!(
                preview.surface(p) > 0.9,
                "interior point {p} was skipped during fast stroke: height={}",
                preview.surface(p)
            );
        }
        // Cancel restores flat terrain completely.
        model.cancel_drag();
        assert_eq!(model.state(), &flat);
    }
}
