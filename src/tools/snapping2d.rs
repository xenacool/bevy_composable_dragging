//! 2D axis-aligned rectangle magnetic edge snapping, obstacle clearance resolution, container
//! clamping, and alignment guide generation.
//!
//! Designed to compose directly with [`ops::across_plane`](crate::ops::across_plane) and
//! [`ops::custom`](crate::ops::custom) for 2D layout editors, floorplans, dashboards, and canvas
//! tools without requiring any optional crate features.

use bevy::math::{Rect, Vec2};

/// Orientation of an emitted [`SnapGuide2d`] alignment line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SnapAxis {
    /// A vertical guide line at constant `x` (`start.x == end.x`).
    Vertical,
    /// A horizontal guide line at constant `y` (`start.y == end.y`).
    Horizontal,
}

/// Visual alignment guide segment emitted by [`snap_rect_2d`] when an edge or center aligns with
/// a neighbor obstacle or container boundary.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapGuide2d {
    /// Start point of the alignment guide segment in 2D space.
    pub start: Vec2,
    /// End point of the alignment guide segment in 2D space.
    pub end: Vec2,
    /// Whether this guide is vertical or horizontal.
    pub axis: SnapAxis,
}

/// Configuration for [`snap_rect_2d`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap2dConfig {
    /// Minimum required edge clearance gap from every obstacle rectangle (non-negative).
    /// `0.0` allows flush edge contact without overlap.
    pub clearance: f32,
    /// Maximum distance within which magnetic edge/center snapping activates (non-negative).
    pub snap_threshold: f32,
    /// Optional outer container rectangle that the snapped rectangle must stay within.
    pub container_bounds: Option<Rect>,
    /// Non-negative inset margin kept inside [`container_bounds`](Self::container_bounds).
    pub container_margin: Vec2,
    /// Whether to resolve overlap with obstacles so at least [`clearance`](Self::clearance)
    /// separation is maintained whenever a feasible position exists. Default is `true`.
    pub resolve_overlap: bool,
}

impl Default for Snap2dConfig {
    fn default() -> Self {
        Self {
            clearance: 0.0,
            snap_threshold: 0.0,
            container_bounds: None,
            container_margin: Vec2::ZERO,
            resolve_overlap: true,
        }
    }
}

impl Snap2dConfig {
    /// Creates a default 2D snap configuration (`clearance: 0.0`, `snap_threshold: 0.0`,
    /// no container bounds, `resolve_overlap: true`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the minimum separation gap from every obstacle (clamped to `>= 0.0`).
    #[must_use]
    pub fn with_clearance(mut self, clearance: f32) -> Self {
        self.clearance = sanitize_non_negative(clearance);
        self
    }

    /// Sets the magnetic snapping distance threshold (clamped to `>= 0.0`).
    #[must_use]
    pub fn with_snap_threshold(mut self, threshold: f32) -> Self {
        self.snap_threshold = sanitize_non_negative(threshold);
        self
    }

    /// Sets the outer container rectangle that keeps the snapped rectangle inside bounds.
    #[must_use]
    pub fn with_container(mut self, bounds: Rect) -> Self {
        self.container_bounds = Some(normalize_rect(bounds));
        self
    }

    /// Sets the inset margin inside the container bounds (clamped to `>= 0.0` per axis).
    #[must_use]
    pub fn with_container_margin(mut self, margin: Vec2) -> Self {
        self.container_margin = Vec2::new(
            sanitize_non_negative(margin.x),
            sanitize_non_negative(margin.y),
        );
        self
    }

    /// Enables or disables automatic overlap/clearance resolution against obstacles.
    #[must_use]
    pub fn with_resolve_overlap(mut self, resolve: bool) -> Self {
        self.resolve_overlap = resolve;
        self
    }
}

/// Output of [`snap_rect_2d`].
#[derive(Clone, Debug, PartialEq)]
pub struct SnapResult2d {
    /// Final axis-aligned rectangle with the requested size.
    pub rect: Rect,
    /// Center of [`rect`](Self::rect).
    pub center: Vec2,
    /// Whether the final X position aligns with a snap target (neighbor or container).
    pub snapped_x: bool,
    /// Whether the final Y position aligns with a snap target (neighbor or container).
    pub snapped_y: bool,
    /// Whether the final rectangle satisfies container bounds and obstacle clearance.
    pub feasible: bool,
    /// Visual alignment guide segments coincident with the final snapped edges or centers.
    pub guides: Vec<SnapGuide2d>,
}

/// Signed Chebyshev ($L_\infty$) separation between two axis-aligned rectangles.
///
/// Positive values give the separation gap along the most separated axis, `0.0` means flush edge
/// contact, and negative values give the negated penetration depth of an overlap.
#[must_use]
pub fn rect_clearance(a: Rect, b: Rect) -> f32 {
    let a = normalize_rect(a);
    let b = normalize_rect(b);
    let dx = (a.min.x - b.max.x).max(b.min.x - a.max.x);
    let dy = (a.min.y - b.max.y).max(b.min.y - a.max.y);
    dx.max(dy)
}

fn sanitize_non_negative(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn normalize_rect(rect: Rect) -> Rect {
    Rect {
        min: rect.min.min(rect.max),
        max: rect.min.max(rect.max),
    }
}

fn clearance_tolerance(center: Vec2, half: Vec2, obs: Rect, clearance: f32) -> f32 {
    let scale = center
        .abs()
        .max(half)
        .max(obs.min.abs())
        .max(obs.max.abs())
        .max_element()
        .max(clearance);
    1e-5 * (1.0 + scale)
}

fn is_clear_of_obstacles(center: Vec2, size: Vec2, obstacles: &[Rect], clearance: f32) -> bool {
    let rect = Rect::from_center_size(center, size);
    let half = size * 0.5;
    obstacles.iter().all(|&obs| {
        let tol = clearance_tolerance(center, half, obs, clearance);
        rect_clearance(rect, obs) >= clearance - tol
    })
}

fn clamp_center(point: Vec2, bounds: Option<Rect>) -> Vec2 {
    match bounds {
        Some(inner) => point.clamp(inner.min, inner.max),
        None => point,
    }
}

fn pick_nearest_target(
    value: f32,
    threshold: f32,
    range: Option<(f32, f32)>,
    targets: &[f32],
) -> Option<f32> {
    if threshold <= 0.0 {
        return None;
    }
    let mut best: Option<(f32, f32)> = None;
    for &target in targets {
        if !target.is_finite() {
            continue;
        }
        if let Some((lo, hi)) = range
            && (target < lo - 1e-5 || target > hi + 1e-5)
        {
            continue;
        }
        let target = range.map_or(target, |(lo, hi)| target.clamp(lo, hi));
        let dist = (target - value).abs();
        if dist <= threshold + 1e-5 {
            let wins = match best {
                None => true,
                Some((best_dist, best_val)) => {
                    dist < best_dist - 1e-6
                        || ((dist - best_dist).abs() <= 1e-6 && target < best_val)
                }
            };
            if wins {
                best = Some((dist, target));
            }
        }
    }
    best.map(|(_, val)| val)
}

fn collect_snap_targets(
    half: Vec2,
    clearance: f32,
    obstacles: &[Rect],
    container_inner: Option<Rect>,
    container_outer: Option<Rect>,
) -> (Vec<f32>, Vec<f32>) {
    let mut xs = Vec::with_capacity(obstacles.len() * 5 + 3);
    let mut ys = Vec::with_capacity(obstacles.len() * 5 + 3);
    for &obs in obstacles {
        // Clearance-contact edges (flush when clearance == 0).
        xs.push(obs.min.x - half.x - clearance);
        xs.push(obs.max.x + half.x + clearance);
        ys.push(obs.min.y - half.y - clearance);
        ys.push(obs.max.y + half.y + clearance);
        // Same-edge and center alignments.
        xs.push(obs.min.x + half.x);
        xs.push(obs.max.x - half.x);
        xs.push(obs.center().x);
        ys.push(obs.min.y + half.y);
        ys.push(obs.max.y - half.y);
        ys.push(obs.center().y);
    }
    if let Some(inner) = container_inner {
        xs.push(inner.min.x);
        xs.push(inner.max.x);
        ys.push(inner.min.y);
        ys.push(inner.max.y);
    }
    if let Some(outer) = container_outer {
        xs.push(outer.center().x);
        ys.push(outer.center().y);
    }
    (xs, ys)
}

fn dedup_sorted(values: &mut Vec<f32>) {
    values.retain(|v| v.is_finite());
    values.sort_by(f32::total_cmp);
    let mut write = 0_usize;
    for read in 0..values.len() {
        if write == 0 || (values[read] - values[write - 1]).abs() > 1e-6 {
            values[write] = values[read];
            write += 1;
        }
    }
    values.truncate(write);
}

/// Finds the exact Euclidean-nearest point in `container_inner \ union(F_i)` to `reference` by
/// evaluating the orthogonal boundary grid generated by all obstacle clearance borders and
/// container walls.
fn find_nearest_feasible_center(
    reference: Vec2,
    snap_x: Option<f32>,
    snap_y: Option<f32>,
    size: Vec2,
    obstacles: &[Rect],
    clearance: f32,
    container_inner: Option<Rect>,
) -> Option<Vec2> {
    let half = size * 0.5;
    let mut xs = Vec::with_capacity(obstacles.len() * 2 + 4);
    let mut ys = Vec::with_capacity(obstacles.len() * 2 + 4);
    xs.push(reference.x);
    ys.push(reference.y);
    if let Some(sx) = snap_x {
        xs.push(sx);
    }
    if let Some(sy) = snap_y {
        ys.push(sy);
    }
    if let Some(inner) = container_inner {
        xs.push(inner.min.x);
        xs.push(inner.max.x);
        ys.push(inner.min.y);
        ys.push(inner.max.y);
    }
    for &obs in obstacles {
        xs.push(obs.min.x - half.x - clearance);
        xs.push(obs.max.x + half.x + clearance);
        ys.push(obs.min.y - half.y - clearance);
        ys.push(obs.max.y + half.y + clearance);
    }
    if let Some(inner) = container_inner {
        xs.retain(|&x| x >= inner.min.x - 1e-5 && x <= inner.max.x + 1e-5);
        ys.retain(|&y| y >= inner.min.y - 1e-5 && y <= inner.max.y + 1e-5);
        for x in &mut xs {
            *x = x.clamp(inner.min.x, inner.max.x);
        }
        for y in &mut ys {
            *y = y.clamp(inner.min.y, inner.max.y);
        }
    }
    dedup_sorted(&mut xs);
    dedup_sorted(&mut ys);

    let mut best: Option<(f32, Vec2)> = None;
    for &x in &xs {
        for &y in &ys {
            let candidate = Vec2::new(x, y);
            if !is_clear_of_obstacles(candidate, size, obstacles, clearance) {
                continue;
            }
            let dist_sq = candidate.distance_squared(reference);
            let wins = match best {
                None => true,
                Some((best_sq, best_pt)) => {
                    dist_sq < best_sq - 1e-6
                        || ((dist_sq - best_sq).abs() <= 1e-6
                            && (candidate.x < best_pt.x - 1e-6
                                || ((candidate.x - best_pt.x).abs() <= 1e-6
                                    && candidate.y < best_pt.y)))
                }
            };
            if wins {
                best = Some((dist_sq, candidate));
            }
        }
    }
    best.map(|(_, pt)| pt)
}

fn push_merged_guide(guides: &mut Vec<SnapGuide2d>, axis: SnapAxis, coord: f32, lo: f32, hi: f32) {
    let (lo, hi) = (lo.min(hi), lo.max(hi));
    for guide in guides.iter_mut() {
        if guide.axis != axis {
            continue;
        }
        let existing_coord = match axis {
            SnapAxis::Vertical => guide.start.x,
            SnapAxis::Horizontal => guide.start.y,
        };
        if (existing_coord - coord).abs() <= 1e-4 {
            match axis {
                SnapAxis::Vertical => {
                    guide.start.y = guide.start.y.min(lo);
                    guide.end.y = guide.end.y.max(hi);
                }
                SnapAxis::Horizontal => {
                    guide.start.x = guide.start.x.min(lo);
                    guide.end.x = guide.end.x.max(hi);
                }
            }
            return;
        }
    }
    let (start, end) = match axis {
        SnapAxis::Vertical => (Vec2::new(coord, lo), Vec2::new(coord, hi)),
        SnapAxis::Horizontal => (Vec2::new(lo, coord), Vec2::new(hi, coord)),
    };
    guides.push(SnapGuide2d { start, end, axis });
}

fn build_alignment_guides(
    rect: Rect,
    obstacles: &[Rect],
    clearance: f32,
    container_usable: Option<Rect>,
) -> (Vec<SnapGuide2d>, bool, bool) {
    let mut guides = Vec::new();
    let eps = 1e-3;
    let center = rect.center();

    for &obs in obstacles {
        let span_y = (rect.min.y.min(obs.min.y), rect.max.y.max(obs.max.y));
        let span_x = (rect.min.x.min(obs.min.x), rect.max.x.max(obs.max.x));
        let obs_c = obs.center();

        // Vertical alignments (same edge, center, or clearance-contact edge).
        if (rect.min.x - obs.min.x).abs() <= eps {
            push_merged_guide(&mut guides, SnapAxis::Vertical, obs.min.x, span_y.0, span_y.1);
        }
        if (rect.max.x - obs.max.x).abs() <= eps {
            push_merged_guide(&mut guides, SnapAxis::Vertical, obs.max.x, span_y.0, span_y.1);
        }
        if (center.x - obs_c.x).abs() <= eps {
            push_merged_guide(&mut guides, SnapAxis::Vertical, obs_c.x, span_y.0, span_y.1);
        }
        if (rect.max.x - (obs.min.x - clearance)).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Vertical,
                rect.max.x,
                span_y.0,
                span_y.1,
            );
        }
        if (rect.min.x - (obs.max.x + clearance)).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Vertical,
                rect.min.x,
                span_y.0,
                span_y.1,
            );
        }

        // Horizontal alignments (same edge, center, or clearance-contact edge).
        if (rect.min.y - obs.min.y).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Horizontal,
                obs.min.y,
                span_x.0,
                span_x.1,
            );
        }
        if (rect.max.y - obs.max.y).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Horizontal,
                obs.max.y,
                span_x.0,
                span_x.1,
            );
        }
        if (center.y - obs_c.y).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Horizontal,
                obs_c.y,
                span_x.0,
                span_x.1,
            );
        }
        if (rect.max.y - (obs.min.y - clearance)).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Horizontal,
                rect.max.y,
                span_x.0,
                span_x.1,
            );
        }
        if (rect.min.y - (obs.max.y + clearance)).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Horizontal,
                rect.min.y,
                span_x.0,
                span_x.1,
            );
        }
    }

    if let Some(usable) = container_usable {
        if (rect.min.x - usable.min.x).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Vertical,
                usable.min.x,
                usable.min.y,
                usable.max.y,
            );
        }
        if (rect.max.x - usable.max.x).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Vertical,
                usable.max.x,
                usable.min.y,
                usable.max.y,
            );
        }
        if (center.x - usable.center().x).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Vertical,
                usable.center().x,
                usable.min.y,
                usable.max.y,
            );
        }
        if (rect.min.y - usable.min.y).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Horizontal,
                usable.min.y,
                usable.min.x,
                usable.max.x,
            );
        }
        if (rect.max.y - usable.max.y).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Horizontal,
                usable.max.y,
                usable.min.x,
                usable.max.x,
            );
        }
        if (center.y - usable.center().y).abs() <= eps {
            push_merged_guide(
                &mut guides,
                SnapAxis::Horizontal,
                usable.center().y,
                usable.min.x,
                usable.max.x,
            );
        }
    }

    let snapped_x = guides.iter().any(|g| g.axis == SnapAxis::Vertical);
    let snapped_y = guides.iter().any(|g| g.axis == SnapAxis::Horizontal);
    (guides, snapped_x, snapped_y)
}

/// Snaps a 2D rectangle of `size` near `desired_center` against `obstacles` and optional container
/// bounds according to `config`.
///
/// Guarantees:
/// - When `config.container_bounds` is large enough to fit `size + 2 * container_margin` and a
///   non-overlapping placement with at least `config.clearance` separation from all `obstacles`
///   exists, `result.feasible` is `true`, `result.rect` lies inside the inset container, and
///   `rect_clearance(result.rect, obstacle) >= config.clearance` (within floating-point epsilon)
///   for every finite obstacle.
/// - Emitted [`SnapGuide2d`] segments always correspond to edges or centers of `result.rect`.
#[must_use]
pub fn snap_rect_2d(
    desired_center: Vec2,
    size: Vec2,
    obstacles: &[Rect],
    config: &Snap2dConfig,
) -> SnapResult2d {
    let size = Vec2::new(sanitize_non_negative(size.x), sanitize_non_negative(size.y));
    let half = size * 0.5;
    let clearance = sanitize_non_negative(config.clearance);
    let threshold = sanitize_non_negative(config.snap_threshold);
    let margin = Vec2::new(
        sanitize_non_negative(config.container_margin.x),
        sanitize_non_negative(config.container_margin.y),
    );
    let obstacles: Vec<Rect> = obstacles
        .iter()
        .copied()
        .filter(|r| r.min.is_finite() && r.max.is_finite())
        .map(normalize_rect)
        .collect();

    let (container_usable, container_inner, container_fits) = match config.container_bounds {
        Some(raw) if raw.min.is_finite() && raw.max.is_finite() => {
            let outer = normalize_rect(raw);
            let usable_min = outer.min + margin;
            let usable_max = outer.max - margin;
            let inner_min = usable_min + half;
            let inner_max = usable_max - half;
            let fits = inner_min.x <= inner_max.x + 1e-5 && inner_min.y <= inner_max.y + 1e-5;
            if fits {
                let inner = Rect {
                    min: inner_min.min(inner_max),
                    max: inner_min.max(inner_max),
                };
                let usable = Rect {
                    min: usable_min.min(usable_max),
                    max: usable_min.max(usable_max),
                };
                (Some(usable), Some(inner), true)
            } else {
                let mid = outer.center();
                let clamped_x = if inner_min.x <= inner_max.x {
                    desired_center
                        .x
                        .clamp(inner_min.x, inner_max.x)
                } else {
                    mid.x
                };
                let clamped_y = if inner_min.y <= inner_max.y {
                    desired_center
                        .y
                        .clamp(inner_min.y, inner_max.y)
                } else {
                    mid.y
                };
                let fallback = Vec2::new(
                    if clamped_x.is_finite() { clamped_x } else { mid.x },
                    if clamped_y.is_finite() { clamped_y } else { mid.y },
                );
                let rect = Rect::from_center_size(fallback, size);
                return SnapResult2d {
                    rect,
                    center: fallback,
                    snapped_x: false,
                    snapped_y: false,
                    feasible: false,
                    guides: Vec::new(),
                };
            }
        }
        _ => (None, None, true),
    };

    let fallback_origin = container_usable.map_or(Vec2::ZERO, |r| r.center());
    let clean_desired = Vec2::new(
        if desired_center.x.is_finite() {
            desired_center.x
        } else {
            fallback_origin.x
        },
        if desired_center.y.is_finite() {
            desired_center.y
        } else {
            fallback_origin.y
        },
    );
    let base = clamp_center(clean_desired, container_inner);

    let (x_targets, y_targets) =
        collect_snap_targets(half, clearance, &obstacles, container_inner, container_usable);
    let x_range = container_inner.map(|r| (r.min.x, r.max.x));
    let y_range = container_inner.map(|r| (r.min.y, r.max.y));
    let snap_x = pick_nearest_target(base.x, threshold, x_range, &x_targets);
    let snap_y = pick_nearest_target(base.y, threshold, y_range, &y_targets);

    let (final_center, feasible) = if config.resolve_overlap {
        // Prefer full snap, then single-axis snap, then base, then exact nearest feasible boundary.
        let mut chosen: Option<Vec2> = None;
        if let (Some(sx), Some(sy)) = (snap_x, snap_y) {
            let p = clamp_center(Vec2::new(sx, sy), container_inner);
            if is_clear_of_obstacles(p, size, &obstacles, clearance) {
                chosen = Some(p);
            }
        }
        if chosen.is_none() {
            let mut axis_candidates = Vec::with_capacity(2);
            if let Some(sx) = snap_x {
                axis_candidates.push(clamp_center(Vec2::new(sx, base.y), container_inner));
            }
            if let Some(sy) = snap_y {
                axis_candidates.push(clamp_center(Vec2::new(base.x, sy), container_inner));
            }
            axis_candidates.sort_by(|a, b| {
                a.distance_squared(base)
                    .total_cmp(&b.distance_squared(base))
            });
            for candidate in axis_candidates {
                if is_clear_of_obstacles(candidate, size, &obstacles, clearance) {
                    chosen = Some(candidate);
                    break;
                }
            }
        }
        if chosen.is_none() && is_clear_of_obstacles(base, size, &obstacles, clearance) {
            chosen = Some(base);
        }
        if let Some(pt) = chosen {
            (pt, true)
        } else if let Some(pt) = find_nearest_feasible_center(
            base,
            snap_x,
            snap_y,
            size,
            &obstacles,
            clearance,
            container_inner,
        ) {
            (pt, true)
        } else {
            (base, false)
        }
    } else {
        let candidate = clamp_center(
            Vec2::new(snap_x.unwrap_or(base.x), snap_y.unwrap_or(base.y)),
            container_inner,
        );
        let clear = container_fits && is_clear_of_obstacles(candidate, size, &obstacles, clearance);
        (candidate, clear)
    };

    let rect = Rect::from_center_size(final_center, size);
    let (guides, snapped_x, snapped_y) =
        build_alignment_guides(rect, &obstacles, clearance, container_usable);
    SnapResult2d {
        rect,
        center: final_center,
        snapped_x,
        snapped_y,
        feasible,
        guides,
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn flush_and_clearance_magnetic_snap_emits_matching_guides() {
        let obstacle = Rect::from_center_size(Vec2::ZERO, Vec2::new(4.0, 2.0));
        let cfg = Snap2dConfig::new()
            .with_clearance(0.5)
            .with_snap_threshold(0.4);

        // Moving rect of size (2, 2) near right side of obstacle: flush+clearance center x is 2 + 1 + 0.5 = 3.5.
        let res = snap_rect_2d(Vec2::new(3.75, 0.15), Vec2::splat(2.0), &[obstacle], &cfg);
        assert!(res.feasible);
        assert!(res.snapped_x);
        assert!(res.snapped_y);
        assert!((res.center.x - 3.5).abs() < 1e-4, "{:?}", res.center);
        assert!(res.center.y.abs() < 1e-4, "{:?}", res.center);
        assert!((rect_clearance(res.rect, obstacle) - 0.5).abs() < 1e-4);
        assert!(res.guides.iter().any(|g| g.axis == SnapAxis::Vertical));
        assert!(res.guides.iter().any(|g| g.axis == SnapAxis::Horizontal));
    }

    #[test]
    fn infeasible_when_container_smaller_than_rect_plus_margins() {
        let cfg = Snap2dConfig::new()
            .with_container(Rect::from_center_size(Vec2::ZERO, Vec2::new(4.0, 4.0)))
            .with_container_margin(Vec2::splat(1.0));
        let res = snap_rect_2d(Vec2::new(10.0, 10.0), Vec2::new(3.0, 1.0), &[], &cfg);
        assert!(!res.feasible);
        assert!(res.center.x.abs() < 1e-4);
    }

    #[test]
    fn resolves_corner_squeeze_between_wall_and_obstacle() {
        let container = Rect::from_corners(Vec2::new(0.0, 0.0), Vec2::new(10.0, 10.0));
        // Obstacle fills bottom-left up to (6, 6); rect (2x2) with clearance 0.5 cannot fit left or below,
        // so it must resolve cleanly to x >= 7.5 or y >= 7.5 inside [1, 9]^2.
        let obstacle = Rect::from_corners(Vec2::new(0.0, 0.0), Vec2::new(6.0, 6.0));
        let cfg = Snap2dConfig::new()
            .with_clearance(0.5)
            .with_snap_threshold(0.5)
            .with_container(container);
        let res = snap_rect_2d(Vec2::new(2.0, 2.0), Vec2::splat(2.0), &[obstacle], &cfg);
        assert!(res.feasible);
        assert!(res.rect.min.x >= container.min.x - 1e-4);
        assert!(res.rect.min.y >= container.min.y - 1e-4);
        assert!(res.rect.max.x <= container.max.x + 1e-4);
        assert!(res.rect.max.y <= container.max.y + 1e-4);
        assert!(rect_clearance(res.rect, obstacle) >= 0.5 - 1e-4);
    }

    fn rect_strategy() -> impl Strategy<Value = Rect> {
        (-15.0_f32..15.0, -15.0_f32..15.0, 0.5_f32..6.0, 0.5_f32..6.0)
            .prop_map(|(cx, cy, w, h)| Rect::from_center_size(Vec2::new(cx, cy), Vec2::new(w, h)))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn snap_rect_2d_respects_container_bounds_and_obstacle_clearance_whenever_feasible(
            desired_x in -25.0_f32..25.0,
            desired_y in -25.0_f32..25.0,
            size_x in 0.5_f32..4.0,
            size_y in 0.5_f32..4.0,
            clearance in 0.0_f32..1.5,
            threshold in 0.0_f32..2.0,
            margin_x in 0.0_f32..2.0,
            margin_y in 0.0_f32..2.0,
            obstacles in prop::collection::vec(rect_strategy(), 0..8),
            probe_x in -15.0_f32..15.0,
            probe_y in -15.0_f32..15.0,
        ) {
            let container = Rect::from_corners(Vec2::new(-18.0, -18.0), Vec2::new(18.0, 18.0));
            let cfg = Snap2dConfig::new()
                .with_clearance(clearance)
                .with_snap_threshold(threshold)
                .with_container(container)
                .with_container_margin(Vec2::new(margin_x, margin_y));
            let size = Vec2::new(size_x, size_y);
            let res = snap_rect_2d(Vec2::new(desired_x, desired_y), size, &obstacles, &cfg);

            prop_assert!(res.center.is_finite());
            prop_assert!((res.rect.size() - size).length() < 1e-3);

            let usable_min = container.min + Vec2::new(margin_x, margin_y);
            let usable_max = container.max - Vec2::new(margin_x, margin_y);
            let inner_min = usable_min + size * 0.5;
            let inner_max = usable_max - size * 0.5;

            if res.feasible {
                prop_assert!(
                    res.rect.min.x >= usable_min.x - 1e-3
                        && res.rect.min.y >= usable_min.y - 1e-3
                        && res.rect.max.x <= usable_max.x + 1e-3
                        && res.rect.max.y <= usable_max.y + 1e-3,
                    "rect {:?} escaped container [{:?}, {:?}]",
                    res.rect,
                    usable_min,
                    usable_max
                );
                for obs in &obstacles {
                    let gap = rect_clearance(res.rect, *obs);
                    prop_assert!(
                        gap >= clearance - 1e-3,
                        "clearance violated: gap={gap}, required={clearance}, rect={:?}, obs={:?}",
                        res.rect,
                        obs
                    );
                }
                for guide in &res.guides {
                    prop_assert!(guide.start.is_finite() && guide.end.is_finite());
                    match guide.axis {
                        SnapAxis::Vertical => {
                            prop_assert!((guide.start.x - guide.end.x).abs() < 1e-4);
                            let x = guide.start.x;
                            let matches_rect = (x - res.rect.min.x).abs() < 2e-3
                                || (x - res.rect.max.x).abs() < 2e-3
                                || (x - res.center.x).abs() < 2e-3;
                            prop_assert!(matches_rect, "stale vertical guide x={x} for {:?}", res.rect);
                        }
                        SnapAxis::Horizontal => {
                            prop_assert!((guide.start.y - guide.end.y).abs() < 1e-4);
                            let y = guide.start.y;
                            let matches_rect = (y - res.rect.min.y).abs() < 2e-3
                                || (y - res.rect.max.y).abs() < 2e-3
                                || (y - res.center.y).abs() < 2e-3;
                            prop_assert!(matches_rect, "stale horizontal guide y={y} for {:?}", res.rect);
                        }
                    }
                }
            } else if inner_min.x <= inner_max.x && inner_min.y <= inner_max.y {
                // Differential witness check: if snap_rect_2d declared infeasible, no random valid
                // probe inside the container may strictly satisfy clearance against all obstacles.
                let probe = Vec2::new(
                    probe_x.clamp(inner_min.x, inner_max.x),
                    probe_y.clamp(inner_min.y, inner_max.y),
                );
                let probe_rect = Rect::from_center_size(probe, size);
                let probe_valid = obstacles
                    .iter()
                    .all(|obs| rect_clearance(probe_rect, *obs) >= clearance + 1e-3);
                prop_assert!(
                    !probe_valid,
                    "snap_rect_2d returned infeasible even though probe {:?} is valid",
                    probe
                );
            }
        }
    }
}
