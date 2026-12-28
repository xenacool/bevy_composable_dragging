//! The `between` operator.

use bevy::math::Vec2;

mod weights;

use weights::{hull_weights, natural_neighbor_weights, triangle_weights, triangulate};
use crate::core::Frame;
use crate::anim::lerp::blend_views;
use crate::core::DragSpec;
use crate::core::View;

/// How [`between_with`] spreads weight over the targets, given where the pointer is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Interpolation {
    /// Barycentric weights in the smallest triangle of targets that contains the pointer. This is
    /// the weighting of [`between`].
    #[default]
    Hull,
    /// Barycentric weights in the triangle of the Delaunay triangulation of the targets that
    /// contains the pointer.
    Delaunay,
    /// Natural neighbor (Sibson) weights: smoother than the triangle schemes, because every
    /// target that borders the pointer in the Voronoi diagram shares the weight.
    NaturalNeighbor,
}

/// Which target a [`between`] drag drops onto.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum DropRule {
    /// The target with the largest blend weight.
    #[default]
    LargestWeight,
    /// The target whose position of the dragged node is nearest to the pointer. This is the rule
    /// of Dragology's `between`.
    NearestTarget,
}

/// Options of [`between_with`]. The defaults match [`between`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct BetweenOptions {
    /// How weight is spread over the targets.
    pub interpolation: Interpolation,
    /// Which target a drop commits to.
    pub drop_rule: DropRule,
    /// Raises every weight to this power and normalizes, which makes the dragged node pull
    /// towards the target it is nearest to: `1.0` adds no attraction, and the larger the value the
    /// closer the behavior gets to [`closest`](crate::ops::closest). It must be positive.
    pub sharpness: f32,
}

impl Default for BetweenOptions {
    fn default() -> Self {
        Self {
            interpolation: Interpolation::default(),
            drop_rule: DropRule::default(),
            sharpness: 1.0,
        }
    }
}

impl BetweenOptions {
    /// The defaults: [`Interpolation::Hull`], [`DropRule::LargestWeight`] and a sharpness of one.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets [`interpolation`](Self::interpolation).
    #[must_use]
    pub fn with_interpolation(mut self, interpolation: Interpolation) -> Self {
        self.interpolation = interpolation;
        self
    }

    /// Sets [`drop_rule`](Self::drop_rule).
    #[must_use]
    pub fn with_drop_rule(mut self, drop_rule: DropRule) -> Self {
        self.drop_rule = drop_rule;
        self
    }

    /// Sets [`sharpness`](Self::sharpness).
    ///
    /// # Panics
    ///
    /// Panics when `sharpness` is not positive.
    #[must_use]
    pub fn with_sharpness(mut self, sharpness: f32) -> Self {
        assert!(
            sharpness > 0.0,
            "between: sharpness ({sharpness}) must be positive"
        );
        self.sharpness = sharpness;
        self
    }
}

/// Blends the views of `targets` according to where the pointer is inside the convex hull of the
/// dragged node's positions in them. Dropping switches to the target with the largest weight
/// (see [`DropRule`] to drop onto the nearest target instead).
///
/// Targets that do not contain the dragged node are ignored. With no usable target the drag
/// shows the starting state.
pub fn between<S: Clone + Send + Sync + 'static>(
    targets: impl IntoIterator<Item = S>,
) -> DragSpec<S> {
    between_with(targets, BetweenOptions::new())
}

/// Like [`between`], with the interpolation mode, drop rule and sharpness of [`BetweenOptions`].
pub fn between_with<S: Clone + Send + Sync + 'static>(
    targets: impl IntoIterator<Item = S>,
    options: BetweenOptions,
) -> DragSpec<S> {
    let targets: Vec<S> = targets.into_iter().collect();
    DragSpec::new(move |context| {
        let mut states = Vec::new();
        let mut views: Vec<View<S>> = Vec::new();
        let mut anchors = Vec::new();
        let space = context.space().clone();
        let pass_aware = context.view_fn().is_pass_aware();
        let probing = context.is_probing_candidates();
        for target in &targets {
            let probed = context.probe(target);
            if let Some(anchor) = context.anchor_in(&probed) {
                let view = if pass_aware && !probing {
                    context.render(target)
                } else {
                    probed
                };
                states.push(target.clone());
                views.push(view);
                anchors.push(space.local(anchor));
            }
        }
        if states.is_empty() {
            let start = context.start_state().clone();
            let view = context.render(&start);
            return Box::new(move |_| Frame::new(view.clone(), start.clone(), f32::INFINITY));
        }
        let triangles = match options.interpolation {
            Interpolation::Delaunay => triangulate(&anchors),
            _ => Vec::new(),
        };
        Box::new(move |pointer| {
            // The weights are 2D math in the basis of the space of the drag.
            let pointer = space.local(pointer.point);
            let mut weights = match options.interpolation {
                Interpolation::Hull => hull_weights(&anchors, pointer),
                Interpolation::Delaunay => triangle_weights(&anchors, &triangles, pointer)
                    .unwrap_or_else(|| hull_weights(&anchors, pointer)),
                Interpolation::NaturalNeighbor => natural_neighbor_weights(&anchors, pointer),
            };
            sharpen(&mut weights, options.sharpness);
            let view_refs: Vec<&View<S>> = views.iter().collect();
            let blended_anchor: Vec2 = anchors.iter().zip(&weights).map(|(a, w)| *a * *w).sum();
            let nearest = match options.drop_rule {
                DropRule::LargestWeight => weights
                    .iter()
                    .enumerate()
                    .max_by(|(_, a), (_, b)| a.total_cmp(b))
                    .map_or(0, |(index, _)| index),
                DropRule::NearestTarget => anchors
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| {
                        a.distance_squared(pointer)
                            .total_cmp(&b.distance_squared(pointer))
                    })
                    .map_or(0, |(index, _)| index),
            };
            Frame::new(
                blend_views(&view_refs, &weights),
                states[nearest].clone(),
                blended_anchor.distance(pointer),
            )
        })
    })
}

/// Raises the weights to `sharpness` and normalizes them. A sharpness of one changes nothing.
fn sharpen(weights: &mut [f32], sharpness: f32) {
    if (sharpness - 1.0).abs() < f32::EPSILON {
        return;
    }
    for weight in weights.iter_mut() {
        *weight = weight.max(0.0).powf(sharpness);
    }
    let total: f32 = weights.iter().sum();
    if total > 0.0 {
        for weight in weights.iter_mut() {
            *weight /= total;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops::testing::{Slot, context};
    use crate::space::Pointer;

    /// A dragged item at one of the corners of a 10 x 10 square.
    #[derive(Clone, Debug, PartialEq)]
    struct Corner(usize);

    fn corner_view(corner: &Corner) -> View<Corner> {
        let corners = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let (x, y) = corners[corner.0];
        View::new().with(crate::core::ViewNode::circle("item", 1.0).at_xy(Vec2::new(x, y)))
    }

    fn corner_frame(options: BetweenOptions, pointer: Vec2) -> Frame<Corner> {
        let context = crate::core::DragContext::new(corner_view, "item".into(), Corner(0));
        between_with((0..4).map(Corner), options).compile(&context)(Pointer::from(pointer))
    }

    #[test]
    fn the_default_options_match_plain_between() {
        let context = context();
        for x in [-3.0, 2.0, 7.0, 14.0, 26.0] {
            let pointer = Vec2::new(x, 4.0);
            let plain =
                between([Slot(0), Slot(1), Slot(2)]).compile(&context)(Pointer::from(pointer));
            let with = between_with([Slot(0), Slot(1), Slot(2)], BetweenOptions::new())
                .compile(&context)(Pointer::from(pointer));
            assert_eq!(plain.drop_state, with.drop_state);
            assert_eq!(plain.gap, with.gap);
            assert_eq!(
                plain.view.world_position("item").unwrap(),
                with.view.world_position("item").unwrap()
            );
        }
    }

    #[test]
    fn every_interpolation_keeps_the_item_on_the_pointer_inside_the_hull() {
        let pointer = Vec2::new(3.0, 4.0);
        for interpolation in [
            Interpolation::Hull,
            Interpolation::Delaunay,
            Interpolation::NaturalNeighbor,
        ] {
            let frame = corner_frame(
                BetweenOptions::new().with_interpolation(interpolation),
                pointer,
            );
            assert!(frame.gap < 1e-3, "{interpolation:?}: gap {}", frame.gap);
        }
    }

    #[test]
    fn every_interpolation_projects_an_outside_pointer_onto_the_hull() {
        for interpolation in [
            Interpolation::Hull,
            Interpolation::Delaunay,
            Interpolation::NaturalNeighbor,
        ] {
            let frame = corner_frame(
                BetweenOptions::new().with_interpolation(interpolation),
                Vec2::new(5.0, -20.0),
            );
            let item = frame.view.world_position("item").unwrap();
            assert!(
                item.truncate().distance(Vec2::new(5.0, 0.0)) < 1e-3,
                "{interpolation:?}: {item}"
            );
            assert!((frame.gap - 20.0).abs() < 1e-3);
        }
    }

    #[test]
    fn the_nearest_target_rule_drops_onto_the_corner_nearest_the_pointer() {
        let nearest = BetweenOptions::new().with_drop_rule(DropRule::NearestTarget);
        let near_corner = Vec2::new(1.0, 1.0);
        assert_eq!(
            corner_frame(nearest, near_corner).drop_state,
            corner_frame(BetweenOptions::new(), near_corner).drop_state
        );
        assert_eq!(corner_frame(nearest, near_corner).drop_state, Corner(0));
        let outside = Vec2::new(40.0, 9.0);
        assert_eq!(corner_frame(nearest, outside).drop_state, Corner(2));
    }

    #[test]
    fn sharpness_pulls_the_item_towards_the_nearest_target() {
        let pointer = Vec2::new(3.0, 2.0);
        let soft = corner_frame(BetweenOptions::new(), pointer);
        let sharp = corner_frame(BetweenOptions::new().with_sharpness(4.0), pointer);
        let from_corner =
            |frame: &Frame<Corner>| frame.view.world_position("item").unwrap().length();
        assert!(from_corner(&sharp) < from_corner(&soft));
        assert!(sharp.gap > soft.gap);
    }

    #[test]
    fn sharpness_of_one_leaves_the_weights_alone() {
        let mut weights = vec![0.2, 0.3, 0.5];
        sharpen(&mut weights, 1.0);
        assert_eq!(weights, vec![0.2, 0.3, 0.5]);
        sharpen(&mut weights, 2.0);
        assert!((weights.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        assert!(weights[2] > 0.5);
    }

    #[test]
    #[should_panic(expected = "sharpness")]
    fn a_non_positive_sharpness_is_rejected() {
        let _ = BetweenOptions::new().with_sharpness(0.0);
    }

    mod props {
        use proptest::prelude::*;

        use super::*;

        fn distinct_polygon(half: f32, sides: usize, phase: f32) -> Vec<Vec2> {
            (0..sides)
                .map(|i| {
                    let angle = phase + std::f32::consts::TAU * i as f32 / sides as f32;
                    Vec2::new(angle.cos() * half, angle.sin() * half)
                })
                .collect()
        }

        proptest! {
            #[test]
            fn sharpened_weights_stay_finite_unit_and_commit_exact_vertices(
                half in 0.5f32..25.0,
                sides in 3usize..=6,
                phase in -std::f32::consts::PI..std::f32::consts::PI,
                sharpness in 0.1f32..8.0,
                qx in -30.0f32..30.0,
                qy in -30.0f32..30.0,
            ) {
                let anchors = distinct_polygon(half, sides, phase);
                let triangles = triangulate(&anchors);
                let query = Vec2::new(qx, qy);

                for interpolation in [
                    Interpolation::Hull,
                    Interpolation::Delaunay,
                    Interpolation::NaturalNeighbor,
                ] {
                    // Arbitrary query points (interior, boundary, exterior) always yield finite,
                    // non-negative weights summing to 1.0 after sharpening.
                    let mut weights = match interpolation {
                        Interpolation::Hull => hull_weights(&anchors, query),
                        Interpolation::Delaunay => triangle_weights(&anchors, &triangles, query)
                            .unwrap_or_else(|| hull_weights(&anchors, query)),
                        Interpolation::NaturalNeighbor => {
                            natural_neighbor_weights(&anchors, query)
                        }
                    };
                    sharpen(&mut weights, sharpness);
                    prop_assert!(
                        weights.iter().all(|w| w.is_finite() && (0.0..=1.0).contains(w)),
                        "{interpolation:?} sharpness={sharpness} query={query}: {weights:?}"
                    );
                    let sum: f32 = weights.iter().sum();
                    prop_assert!(
                        (sum - 1.0).abs() < 1e-4,
                        "{interpolation:?} sharpness={sharpness} sum={sum}"
                    );

                    // Querying at any polygon vertex commits that exact vertex under both rules.
                    let poly = anchors.clone();
                    let render = move |corner: &Corner| {
                        let at = poly[corner.0];
                        View::new().with(
                            crate::core::ViewNode::circle("item", 1.0).at_xy(at),
                        )
                    };
                    for drop_rule in [DropRule::LargestWeight, DropRule::NearestTarget] {
                        let options = BetweenOptions::new()
                            .with_interpolation(interpolation)
                            .with_drop_rule(drop_rule)
                            .with_sharpness(sharpness);
                        let context =
                            crate::core::DragContext::new(render.clone(), "item".into(), Corner(0));
                        let mut behavior =
                            between_with((0..sides).map(Corner), options).compile(&context);
                        for (idx, &vertex) in anchors.iter().enumerate() {
                            let frame = behavior(Pointer::from(vertex));
                            prop_assert_eq!(
                                frame.drop_state,
                                Corner(idx),
                                "{:?} {:?} sharpness={} vertex={} ({})",
                                interpolation,
                                drop_rule,
                                sharpness,
                                idx,
                                vertex
                            );
                        }
                    }
                }
            }
        }
    }
}
