//! Canvas rubber-band creation drags ([`draw_rect`] and [`draw_segment`]).
//!
//! Attach these operators to a background canvas or ground plane node to drag out new rectangles
//! (crop boxes, region annotations, obstacles) or line segments with a minimum drag threshold,
//! live rubber-band preview geometry during drag, atomic commit on drop, and clean rollback on
//! cancel (`Escape`).

use bevy::color::Color;
use bevy::math::{Mat3, Quat, Rect, Vec2, Vec3};

use crate::core::{DragContext, DragSpec, Frame, NodeId, View, ViewNode};
use crate::owned::owned_fn;
use crate::rendering::Rendering;
use crate::space::DragSpace;

/// Geometry of a rectangle being dragged out on a canvas in drag-space local 2D coordinates and
/// world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnRect {
    /// Drag anchor point in drag-space local 2D coordinates.
    pub start: Vec2,
    /// Current pointer point in drag-space local 2D coordinates.
    pub end: Vec2,
    /// Minimum corner `(min_u, min_v)` in drag-space local 2D coordinates.
    pub min: Vec2,
    /// Maximum corner `(max_u, max_v)` in drag-space local 2D coordinates.
    pub max: Vec2,
    /// Width and height (`max - min`).
    pub size: Vec2,
    /// Center of the rectangle in world space (lifted along the drag-space normal).
    pub center_world: Vec3,
    /// World orientation aligning a local XY rectangle onto the drag plane.
    pub rotation: Quat,
}

impl DrawnRect {
    /// Normalized 2D [`Rect`] in drag-space local coordinates (`min..=max`), ready to pass to
    /// [`crate::snapping2d`].
    #[must_use]
    pub fn rect(self) -> Rect {
        Rect {
            min: self.min,
            max: self.max,
        }
    }
}

/// Configuration for [`draw_rect_with`].
#[derive(Clone, Debug, PartialEq)]
pub struct DrawRectOptions {
    /// Minimum drag diagonal below which the gesture is rejected (returns start state unchanged
    /// with no preview overlay). Default is `1e-2`.
    pub min_drag: f32,
    /// Node id of the automatic rubber-band preview rectangle. Default is `"draw-rect-preview"`.
    pub overlay_id: NodeId,
    /// Fill color of the automatic rubber-band preview rectangle.
    pub fill_color: Color,
    /// Depth lift along the drag-space normal so the preview renders above the canvas.
    pub lift: f32,
    /// Whether to draw the built-in translucent preview rectangle during drag. Default is `true`.
    pub show_overlay: bool,
    /// Whether to render `view_fn(&next_state)` live during drag instead of overlaying the
    /// rubber-band on the drag-start view. Default is `false` (rubber-band preview only until drop).
    pub live_state_preview: bool,
}

impl Default for DrawRectOptions {
    fn default() -> Self {
        Self {
            min_drag: 1e-2,
            overlay_id: NodeId::Borrowed("draw-rect-preview"),
            fill_color: Color::srgba(0.18, 0.72, 0.56, 0.28),
            lift: 0.05,
            show_overlay: true,
            live_state_preview: false,
        }
    }
}

impl DrawRectOptions {
    /// Creates default rectangle-drawing options.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the minimum drag diagonal required before a rectangle previews and commits.
    #[must_use]
    pub fn with_min_drag(mut self, min_drag: f32) -> Self {
        self.min_drag = sanitize_non_negative(min_drag);
        self
    }

    /// Sets the `ViewNode` id of the automatic preview rectangle.
    #[must_use]
    pub fn with_overlay_id(mut self, id: impl Into<NodeId>) -> Self {
        self.overlay_id = id.into();
        self
    }

    /// Sets the fill color of the automatic preview rectangle.
    #[must_use]
    pub fn with_fill_color(mut self, color: Color) -> Self {
        self.fill_color = color;
        self
    }

    /// Sets the normal offset (lift) of the preview rectangle above the canvas.
    #[must_use]
    pub fn with_lift(mut self, lift: f32) -> Self {
        self.lift = if lift.is_finite() { lift } else { 0.0 };
        self
    }

    /// Enables or disables the automatic rectangle overlay.
    #[must_use]
    pub fn with_show_overlay(mut self, show: bool) -> Self {
        self.show_overlay = show;
        self
    }

    /// Enables rendering `view_fn(&next_state)` live during drag in addition to any overlays.
    #[must_use]
    pub fn with_live_state_preview(mut self, enabled: bool) -> Self {
        self.live_state_preview = enabled;
        self
    }
}

/// Geometry of a line segment being dragged out on a canvas in drag-space local 2D coordinates
/// and world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnSegment {
    /// Start point in drag-space local 2D coordinates.
    pub start: Vec2,
    /// End point in drag-space local 2D coordinates.
    pub end: Vec2,
    /// Start point in world space (lifted along the drag-space normal).
    pub start_world: Vec3,
    /// End point in world space (lifted along the drag-space normal).
    pub end_world: Vec3,
    /// Euclidean segment length (`start.distance(end)`).
    pub length: f32,
    /// Midpoint in world space (lifted along the drag-space normal).
    pub midpoint_world: Vec3,
    /// World orientation aligning local `+X` along the segment and local `+Z` along the plane normal.
    pub rotation: Quat,
}

/// Configuration for [`draw_segment_with`].
#[derive(Clone, Debug, PartialEq)]
pub struct DrawSegmentOptions {
    /// Minimum segment length below which the drag is rejected. Default is `1e-2`.
    pub min_drag: f32,
    /// Width of the automatic preview strip along the drag plane. Default is `0.08`.
    pub thickness: f32,
    /// Node id of the automatic rubber-band preview strip. Default is `"draw-segment-preview"`.
    pub overlay_id: NodeId,
    /// Color of the automatic rubber-band preview strip.
    pub color: Color,
    /// Depth lift along the drag-space normal so the preview renders above the canvas.
    pub lift: f32,
    /// Whether to draw the built-in preview strip during drag. Default is `true`.
    pub show_overlay: bool,
    /// Whether to render `view_fn(&next_state)` live during drag instead of overlaying the
    /// rubber-band on the drag-start view. Default is `false`.
    pub live_state_preview: bool,
}

impl Default for DrawSegmentOptions {
    fn default() -> Self {
        Self {
            min_drag: 1e-2,
            thickness: 0.08,
            overlay_id: NodeId::Borrowed("draw-segment-preview"),
            color: Color::srgba(0.95, 0.58, 0.18, 0.85),
            lift: 0.05,
            show_overlay: true,
            live_state_preview: false,
        }
    }
}

impl DrawSegmentOptions {
    /// Creates default segment-drawing options.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the minimum segment length required before a segment previews and commits.
    #[must_use]
    pub fn with_min_drag(mut self, min_drag: f32) -> Self {
        self.min_drag = sanitize_non_negative(min_drag);
        self
    }

    /// Sets the thickness of the automatic preview strip (clamped to `>= 1e-4`).
    #[must_use]
    pub fn with_thickness(mut self, thickness: f32) -> Self {
        self.thickness = sanitize_non_negative(thickness).max(1e-4);
        self
    }

    /// Sets the `ViewNode` id of the automatic preview strip.
    #[must_use]
    pub fn with_overlay_id(mut self, id: impl Into<NodeId>) -> Self {
        self.overlay_id = id.into();
        self
    }

    /// Sets the color of the automatic preview strip.
    #[must_use]
    pub fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Sets the normal offset (lift) of the preview strip above the canvas.
    #[must_use]
    pub fn with_lift(mut self, lift: f32) -> Self {
        self.lift = if lift.is_finite() { lift } else { 0.0 };
        self
    }

    /// Enables or disables the automatic segment strip overlay.
    #[must_use]
    pub fn with_show_overlay(mut self, show: bool) -> Self {
        self.show_overlay = show;
        self
    }

    /// Enables rendering `view_fn(&next_state)` live during drag in addition to any overlays.
    #[must_use]
    pub fn with_live_state_preview(mut self, enabled: bool) -> Self {
        self.live_state_preview = enabled;
        self
    }
}

owned_fn!(DrawRectApply<S>, DrawRectApplyCall, (state: &S, rect: DrawnRect) -> S);
owned_fn!(DrawRectOverlayFn<S>, DrawRectOverlayCall, (rect: DrawnRect) -> Vec<ViewNode<S>>);
owned_fn!(DrawSegmentApply<S>, DrawSegmentApplyCall, (state: &S, segment: DrawnSegment) -> S);
owned_fn!(DrawSegmentOverlayFn<S>, DrawSegmentOverlayCall, (segment: DrawnSegment) -> Vec<ViewNode<S>>);

/// Builder for a canvas rubber-band rectangle creation [`DragSpec`], created by [`draw_rect`].
#[derive(Clone)]
pub struct DrawRect<S> {
    options: DrawRectOptions,
    apply: DrawRectApply<S>,
    overlay: Option<DrawRectOverlayFn<S>>,
}

/// Creates a canvas drag operator that previews a live rubber-band rectangle while dragging and
/// commits `apply(&start_state, drawn_rect)` once on drop.
///
/// Drags shorter than [`DrawRectOptions::min_drag`] are rejected without calling `apply`.
/// Cancelling mid-drag (`Escape`) discards the preview and restores the pre-drag state cleanly.
#[must_use]
pub fn draw_rect<S: Clone + Send + Sync + 'static>(
    apply: impl Fn(&S, DrawnRect) -> S + Clone + Send + Sync + 'static,
) -> DrawRect<S> {
    draw_rect_with(DrawRectOptions::default(), apply)
}

/// Like [`draw_rect`], configured with [`DrawRectOptions`].
#[must_use]
pub fn draw_rect_with<S: Clone + Send + Sync + 'static>(
    options: DrawRectOptions,
    apply: impl Fn(&S, DrawnRect) -> S + Clone + Send + Sync + 'static,
) -> DrawRect<S> {
    DrawRect {
        options,
        apply: DrawRectApply::new(apply),
        overlay: None,
    }
}

impl<S: Clone + Send + Sync + 'static> DrawRect<S> {
    /// Adds custom preview [`ViewNode`]s rendered live from the current [`DrawnRect`].
    #[must_use]
    pub fn with_overlay(
        mut self,
        overlay: impl Fn(DrawnRect) -> Vec<ViewNode<S>> + Clone + Send + Sync + 'static,
    ) -> Self {
        self.overlay = Some(DrawRectOverlayFn::new(overlay));
        self
    }

    /// Compiles this rectangle-drawing builder into a [`DragSpec<S>`].
    #[must_use]
    pub fn into_spec(self) -> DragSpec<S> {
        DragSpec::new(move |context: &DragContext<S>| {
            let context = context.clone();
            let (start_state, base_view) = context.start_snapshot();
            let dragged_id = context.dragged().to_owned();
            let grab_offset = context.grab_offset();
            let space = context.space().clone();
            let plane_rotation = space.plane_rotation();
            let canvas_layer = base_view.get(&dragged_id).map_or(0, |node| node.layer);
            let canvas_rendering = base_view.get(&dragged_id).and_then(|node| node.rendering);
            let mut anchor_world = context.pointer_anchor(&base_view);

            let options = self.options.clone();
            let min_drag = sanitize_non_negative(options.min_drag);
            let apply = self.apply.clone();
            let custom_overlay = self.overlay.clone();

            Box::new(move |pointer| {
                let current_world = pointer.point + grab_offset;
                if !current_world.is_finite() {
                    return Frame::new(base_view.clone(), start_state.clone(), 0.0);
                }
                let start_world = *anchor_world.get_or_insert(current_world);
                let drawn = build_drawn_rect(
                    &space,
                    plane_rotation,
                    options.lift,
                    start_world,
                    current_world,
                );
                if drawn.size.length() < min_drag {
                    let mut frame = Frame::new(base_view.clone(), start_state.clone(), 0.0);
                    frame.branch_transition = Some(0.0);
                    return frame;
                }

                let next_state = apply.call(&start_state, drawn);
                let mut view = if options.live_state_preview {
                    context.render(&next_state)
                } else {
                    base_view.clone()
                };
                push_rect_overlays(
                    &mut view,
                    &options,
                    drawn,
                    canvas_layer,
                    canvas_rendering,
                    custom_overlay.as_ref(),
                );
                let mut frame = Frame::new(view, next_state, 0.0);
                frame.branch_transition = Some(0.0);
                frame
            })
        })
    }
}

#[expect(
    clippy::from_over_into,
    reason = "keeps dependency direction strictly downward from ops::stroke::draw to core::DragSpec"
)]
impl<S: Clone + Send + Sync + 'static> Into<DragSpec<S>> for DrawRect<S> {
    fn into(self) -> DragSpec<S> {
        self.into_spec()
    }
}

/// Builder for a canvas rubber-band segment creation [`DragSpec`], created by [`draw_segment`].
#[derive(Clone)]
pub struct DrawSegment<S> {
    options: DrawSegmentOptions,
    apply: DrawSegmentApply<S>,
    overlay: Option<DrawSegmentOverlayFn<S>>,
}

/// Creates a canvas drag operator that previews a live rubber-band segment while dragging and
/// commits `apply(&start_state, drawn_segment)` once on drop.
///
/// Drags shorter than [`DrawSegmentOptions::min_drag`] are rejected without calling `apply`.
/// Cancelling mid-drag (`Escape`) discards the preview and restores the pre-drag state cleanly.
#[must_use]
pub fn draw_segment<S: Clone + Send + Sync + 'static>(
    apply: impl Fn(&S, DrawnSegment) -> S + Clone + Send + Sync + 'static,
) -> DrawSegment<S> {
    draw_segment_with(DrawSegmentOptions::default(), apply)
}

/// Like [`draw_segment`], configured with [`DrawSegmentOptions`].
#[must_use]
pub fn draw_segment_with<S: Clone + Send + Sync + 'static>(
    options: DrawSegmentOptions,
    apply: impl Fn(&S, DrawnSegment) -> S + Clone + Send + Sync + 'static,
) -> DrawSegment<S> {
    DrawSegment {
        options,
        apply: DrawSegmentApply::new(apply),
        overlay: None,
    }
}

impl<S: Clone + Send + Sync + 'static> DrawSegment<S> {
    /// Adds custom preview [`ViewNode`]s rendered live from the current [`DrawnSegment`].
    #[must_use]
    pub fn with_overlay(
        mut self,
        overlay: impl Fn(DrawnSegment) -> Vec<ViewNode<S>> + Clone + Send + Sync + 'static,
    ) -> Self {
        self.overlay = Some(DrawSegmentOverlayFn::new(overlay));
        self
    }

    /// Compiles this segment-drawing builder into a [`DragSpec<S>`].
    #[must_use]
    pub fn into_spec(self) -> DragSpec<S> {
        DragSpec::new(move |context: &DragContext<S>| {
            let context = context.clone();
            let (start_state, base_view) = context.start_snapshot();
            let dragged_id = context.dragged().to_owned();
            let grab_offset = context.grab_offset();
            let space = context.space().clone();
            let canvas_layer = base_view.get(&dragged_id).map_or(0, |node| node.layer);
            let canvas_rendering = base_view.get(&dragged_id).and_then(|node| node.rendering);
            let mut anchor_world = context.pointer_anchor(&base_view);

            let options = self.options.clone();
            let min_drag = sanitize_non_negative(options.min_drag);
            let apply = self.apply.clone();
            let custom_overlay = self.overlay.clone();

            Box::new(move |pointer| {
                let current_world = pointer.point + grab_offset;
                if !current_world.is_finite() {
                    return Frame::new(base_view.clone(), start_state.clone(), 0.0);
                }
                let start_world = *anchor_world.get_or_insert(current_world);
                let drawn = build_drawn_segment(&space, options.lift, start_world, current_world);
                if drawn.length < min_drag {
                    let mut frame = Frame::new(base_view.clone(), start_state.clone(), 0.0);
                    frame.branch_transition = Some(0.0);
                    return frame;
                }

                let next_state = apply.call(&start_state, drawn);
                let mut view = if options.live_state_preview {
                    context.render(&next_state)
                } else {
                    base_view.clone()
                };
                push_segment_overlays(
                    &mut view,
                    &options,
                    drawn,
                    canvas_layer,
                    canvas_rendering,
                    custom_overlay.as_ref(),
                );
                let mut frame = Frame::new(view, next_state, 0.0);
                frame.branch_transition = Some(0.0);
                frame
            })
        })
    }
}

#[expect(
    clippy::from_over_into,
    reason = "keeps dependency direction strictly downward from ops::stroke::draw to core::DragSpec"
)]
impl<S: Clone + Send + Sync + 'static> Into<DragSpec<S>> for DrawSegment<S> {
    fn into(self) -> DragSpec<S> {
        self.into_spec()
    }
}

fn sanitize_non_negative(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

fn build_drawn_rect(
    space: &DragSpace,
    plane_rotation: Quat,
    lift: f32,
    start_world: Vec3,
    current_world: Vec3,
) -> DrawnRect {
    let start = space.local(start_world);
    let end = space.local(current_world);
    let min = start.min(end);
    let max = start.max(end);
    let size = max - min;
    let mid = (min + max) * 0.5;
    let lift_vec = *space.normal() * if lift.is_finite() { lift } else { 0.0 };
    let center_world = space.from_local(mid) + lift_vec;
    DrawnRect {
        start,
        end,
        min,
        max,
        size,
        center_world,
        rotation: plane_rotation,
    }
}

fn build_drawn_segment(
    space: &DragSpace,
    lift: f32,
    start_world: Vec3,
    current_world: Vec3,
) -> DrawnSegment {
    let start = space.local(start_world);
    let end = space.local(current_world);
    let delta = end - start;
    let length = delta.length();
    let lift_vec = *space.normal() * if lift.is_finite() { lift } else { 0.0 };
    let start_lifted = space.from_local(start) + lift_vec;
    let end_lifted = space.from_local(end) + lift_vec;
    let midpoint_world = (start_lifted + end_lifted) * 0.5;

    let (axis_u, axis_v) = space.basis();
    let axis_w = axis_u.cross(axis_v).normalize_or_zero();
    let dir_world = if length > 1e-6 {
        (axis_u * delta.x + axis_v * delta.y) / length
    } else {
        axis_u
    };
    let perp_world = axis_w.cross(dir_world).normalize_or_zero();
    let rotation = if axis_w.length_squared() > 0.5 && perp_world.length_squared() > 0.5 {
        Quat::from_mat3(&Mat3::from_cols(dir_world, perp_world, axis_w))
    } else {
        Quat::IDENTITY
    };

    DrawnSegment {
        start,
        end,
        start_world: start_lifted,
        end_world: end_lifted,
        length,
        midpoint_world,
        rotation,
    }
}

fn push_rect_overlays<S>(
    view: &mut View<S>,
    options: &DrawRectOptions,
    drawn: DrawnRect,
    canvas_layer: usize,
    canvas_rendering: Option<Rendering>,
    custom_overlay: Option<&DrawRectOverlayFn<S>>,
) {
    if options.show_overlay {
        let mut node =
            ViewNode::rectangle(options.overlay_id.clone(), drawn.size.max(Vec2::splat(1e-3)))
                .at(drawn.center_world)
                .with_rotation(drawn.rotation)
                .with_color(options.fill_color)
                .on_layer(canvas_layer)
                .pickable(false)
                .casts_shadow(false);
        node.rendering = canvas_rendering;
        view.push(node);
    }
    if let Some(make_overlay) = custom_overlay {
        for node in make_overlay.call(drawn) {
            view.push(node);
        }
    }
}

fn push_segment_overlays<S>(
    view: &mut View<S>,
    options: &DrawSegmentOptions,
    drawn: DrawnSegment,
    canvas_layer: usize,
    canvas_rendering: Option<Rendering>,
    custom_overlay: Option<&DrawSegmentOverlayFn<S>>,
) {
    if options.show_overlay {
        let thickness = sanitize_non_negative(options.thickness).max(1e-4);
        let mut node = ViewNode::rectangle(
            options.overlay_id.clone(),
            Vec2::new(drawn.length.max(1e-3), thickness),
        )
        .at(drawn.midpoint_world)
        .with_rotation(drawn.rotation)
        .with_color(options.color)
        .on_layer(canvas_layer)
        .pickable(false)
        .casts_shadow(false);
        node.rendering = canvas_rendering;
        view.push(node);
    }
    if let Some(make_overlay) = custom_overlay {
        for node in make_overlay.call(drawn) {
            view.push(node);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::model::DragModel;

    #[derive(Clone, Debug, Default, PartialEq)]
    struct Sketch {
        rects: Vec<Rect>,
        segments: Vec<(Vec2, Vec2)>,
    }

    fn rect_canvas_view(sketch: &Sketch) -> View<Sketch> {
        let mut view = View::new().with(
            ViewNode::rectangle("canvas", Vec2::splat(20.0)).draggable_in(
                DragSpace::world_plane(0.0),
                || {
                    draw_rect_with(
                        DrawRectOptions::new().with_min_drag(0.5),
                        |s: &Sketch, drawn| {
                            let mut next = s.clone();
                            next.rects.push(drawn.rect());
                            next
                        },
                    )
                    .into()
                },
            ),
        );
        for (i, r) in sketch.rects.iter().enumerate() {
            view.push(
                ViewNode::rectangle(format!("rect-{i}"), r.size())
                    .at_xy(r.center())
                    .pickable(false),
            );
        }
        view
    }

    fn segment_canvas_view(sketch: &Sketch) -> View<Sketch> {
        let mut view = View::new().with(
            ViewNode::rectangle("canvas", Vec2::splat(20.0)).draggable_in(
                DragSpace::world_plane(0.0),
                || {
                    draw_segment_with(
                        DrawSegmentOptions::new()
                            .with_min_drag(0.5)
                            .with_thickness(0.1),
                        |s: &Sketch, seg| {
                            let mut next = s.clone();
                            next.segments.push((seg.start, seg.end));
                            next
                        },
                    )
                    .into()
                },
            ),
        );
        for (i, (a, b)) in sketch.segments.iter().enumerate() {
            let mid = (*a + *b) * 0.5;
            view.push(
                ViewNode::rectangle(format!("seg-{i}"), Vec2::new(a.distance(*b), 0.1))
                    .at_xy(mid)
                    .pickable(false),
            );
        }
        view
    }

    #[test]
    fn draw_rect_previews_live_rejects_small_drags_commits_on_drop_and_rolls_back_on_cancel() {
        let mut model = DragModel::new(Sketch::default(), rect_canvas_view);
        model.set_transition_duration(0.0);

        // Small drag below min_drag (0.5): no preview overlay, no state change on drop.
        assert!(model.begin_drag("canvas", Vec3::new(0.0, 0.0, 0.0)));
        assert!(model.update_drag(Vec3::new(0.2, 0.1, 0.0)));
        assert!(model.view().get("draw-rect-preview").is_none());
        model.drop_drag();
        assert_eq!(model.state().rects, Vec::new());

        // Drag out past min_drag, verify live rubber-band preview, then drag back below min_drag:
        // drop must reject cleanly.
        assert!(model.begin_drag("canvas", Vec3::new(1.0, 1.0, 0.0)));
        assert!(model.update_drag(Vec3::new(4.0, 3.0, 0.0)));
        let preview = model
            .view()
            .get("draw-rect-preview")
            .expect("live preview node during drag");
        assert!((preview.transform.scale.truncate() - Vec2::new(3.0, 2.0)).length() < 1e-4);
        assert!(model.state().rects.is_empty(), "committed state untouched during drag");

        assert!(model.update_drag(Vec3::new(1.1, 1.1, 0.0)));
        assert!(model.view().get("draw-rect-preview").is_none());
        model.drop_drag();
        assert_eq!(model.state().rects, Vec::new());

        // Drag out and cancel: state untouched and overlay gone.
        assert!(model.begin_drag("canvas", Vec3::new(-2.0, 3.0, 0.0)));
        assert!(model.update_drag(Vec3::new(2.0, -1.0, 0.0)));
        assert!(model.view().get("draw-rect-preview").is_some());
        model.cancel_drag();
        assert_eq!(model.state().rects, Vec::new());
        assert!(model.view().get("draw-rect-preview").is_none());

        // Drag bottom-right to top-left (reversed corners) and drop: normalized rect committed.
        assert!(model.begin_drag("canvas", Vec3::new(3.0, -1.0, 0.0)));
        assert!(model.update_drag(Vec3::new(-1.0, 2.0, 0.0)));
        model.drop_drag();
        assert_eq!(model.state().rects.len(), 1);
        assert_eq!(
            model.state().rects[0],
            Rect::from_corners(Vec2::new(-1.0, -1.0), Vec2::new(3.0, 2.0))
        );
        assert!(model.view().get("draw-rect-preview").is_none());
    }

    #[test]
    fn draw_segment_previews_oriented_strip_rejects_short_drags_and_commits_on_drop() {
        let mut model = DragModel::new(Sketch::default(), segment_canvas_view);
        model.set_transition_duration(0.0);

        // Short drag below threshold rejected.
        assert!(model.begin_drag("canvas", Vec3::ZERO));
        assert!(model.update_drag(Vec3::new(0.2, 0.1, 0.0)));
        assert!(model.view().get("draw-segment-preview").is_none());
        model.drop_drag();
        assert_eq!(model.state().segments, Vec::new());

        // Diagonal segment (0, 0) -> (3, 4), length 5.0.
        assert!(model.begin_drag("canvas", Vec3::ZERO));
        assert!(model.update_drag(Vec3::new(3.0, 4.0, 0.0)));
        let strip = model
            .view()
            .get("draw-segment-preview")
            .expect("segment preview present");
        assert!((strip.transform.scale.x - 5.0).abs() < 1e-4);
        assert!((strip.transform.scale.y - 0.1).abs() < 1e-4);
        // Local +X endpoint transforms to (3, 4) and -X endpoint to (0, 0) at lift z = 0.05.
        let p0 = strip.transform.transform_point(Vec3::new(-0.5, 0.0, 0.0));
        let p1 = strip.transform.transform_point(Vec3::new(0.5, 0.0, 0.0));
        assert!(p0.truncate().distance(Vec2::ZERO) < 1e-4, "{p0:?}");
        assert!(p1.truncate().distance(Vec2::new(3.0, 4.0)) < 1e-4, "{p1:?}");

        model.drop_drag();
        assert_eq!(model.state().segments.len(), 1);
        assert!(model.state().segments[0].0.distance(Vec2::ZERO) < 1e-4);
        assert!(model.state().segments[0].1.distance(Vec2::new(3.0, 4.0)) < 1e-4);
        assert!(model.view().get("draw-segment-preview").is_none());
    }

    #[cfg(feature = "gradmesh")]
    mod ecs_tests {
        use std::time::Duration;

        use bevy::camera::RenderTarget;
        use bevy::input::ButtonState;
        use bevy::input::keyboard::{Key, KeyboardInput};
        use bevy::log::LogPlugin;
        use bevy::picking::pointer::{Location, PointerAction, PointerButton, PointerId, PointerInput};
        use bevy::prelude::*;
        use bevy::render::RenderPlugin;
        use bevy::render::settings::{RenderCreation, WgpuSettings};
        use bevy::time::TimeUpdateStrategy;
        use bevy::window::{PrimaryWindow, WindowRef};
        use bevy::winit::WinitPlugin;

        use super::*;
        use crate::{DraggablePlugin, NodeEntities};

        fn canvas_app(view_fn: fn(&Sketch) -> View<Sketch>) -> App {
            let mut app = App::new();
            app.add_plugins(
                DefaultPlugins
                    .set(RenderPlugin {
                        render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
                            backends: None,
                            ..default()
                        })),
                        ..default()
                    })
                    .disable::<WinitPlugin>()
                    .disable::<LogPlugin>(),
            )
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                16,
            )))
            .add_plugins(
                DraggablePlugin::new(Sketch::default(), view_fn).with_transition_duration(0.0),
            );
            app.world_mut()
                .spawn((Camera3d::default(), Transform::from_xyz(0.0, 0.0, 12.0)));
            app.finish();
            app.cleanup();
            for _ in 0..4 {
                app.update();
            }
            app
        }

        fn screen_pos(app: &mut App, world: Vec3) -> Vec2 {
            let mut cams = app.world_mut().query::<(&Camera, &GlobalTransform)>();
            let (cam, tf) = cams.single(app.world()).expect("camera");
            cam.world_to_viewport(tf, world).expect("on screen")
        }

        fn send_mouse(app: &mut App, pos: Vec2, action: PointerAction) {
            let window = app
                .world_mut()
                .query_filtered::<Entity, With<PrimaryWindow>>()
                .single(app.world())
                .expect("primary window");
            let target = RenderTarget::Window(WindowRef::Entity(window))
                .normalize(Some(window))
                .expect("window target");
            app.world_mut().write_message(PointerInput::new(
                PointerId::Mouse,
                Location {
                    target,
                    position: pos,
                },
                action,
            ));
            app.update();
        }

        fn press_escape(app: &mut App) {
            let window = app
                .world_mut()
                .query_filtered::<Entity, With<PrimaryWindow>>()
                .single(app.world())
                .expect("primary window");
            app.world_mut().write_message(KeyboardInput {
                key_code: KeyCode::Escape,
                logical_key: Key::Escape,
                state: ButtonState::Pressed,
                text: None,
                repeat: false,
                window,
            });
            app.update();
            app.world_mut().write_message(KeyboardInput {
                key_code: KeyCode::Escape,
                logical_key: Key::Escape,
                state: ButtonState::Released,
                text: None,
                repeat: false,
                window,
            });
            app.update();
        }

        #[test]
        fn ecs_draw_rect_live_preview_small_drag_reject_escape_cancel_and_commit() {
            let mut app = canvas_app(rect_canvas_view);
            let p_start = screen_pos(&mut app, Vec3::new(-2.0, -1.0, 0.0));
            let p_tiny = screen_pos(&mut app, Vec3::new(-1.85, -0.9, 0.0));
            let p_mid = screen_pos(&mut app, Vec3::new(0.5, 1.0, 0.0));
            let p_end = screen_pos(&mut app, Vec3::new(2.0, 2.0, 0.0));

            // 1) Small drag below min_drag (0.5): rejected on drop with no preview entity.
            send_mouse(&mut app, p_start, PointerAction::Move { delta: p_start });
            send_mouse(&mut app, p_start, PointerAction::Press(PointerButton::Primary));
            send_mouse(
                &mut app,
                p_tiny,
                PointerAction::Move {
                    delta: p_tiny - p_start,
                },
            );
            assert!(
                app.world()
                    .resource::<NodeEntities<Sketch>>()
                    .get("draw-rect-preview")
                    .is_none()
            );
            send_mouse(
                &mut app,
                p_tiny,
                PointerAction::Release(PointerButton::Primary),
            );
            assert_eq!(
                app.world().resource::<DragModel<Sketch>>().state().rects,
                Vec::new()
            );

            // 2) Live rubber-band preview updates across moves, then Escape cancels cleanly.
            send_mouse(
                &mut app,
                p_start,
                PointerAction::Move {
                    delta: p_start - p_tiny,
                },
            );
            send_mouse(&mut app, p_start, PointerAction::Press(PointerButton::Primary));
            send_mouse(
                &mut app,
                p_mid,
                PointerAction::Move {
                    delta: p_mid - p_start,
                },
            );
            let preview_ent = app
                .world()
                .resource::<NodeEntities<Sketch>>()
                .get("draw-rect-preview")
                .expect("rubber-band preview entity spawned");
            let mid_scale = app
                .world()
                .entity(preview_ent)
                .get::<Transform>()
                .unwrap()
                .scale
                .truncate();
            assert!((mid_scale - Vec2::new(2.5, 2.0)).length() < 0.25, "{mid_scale:?}");

            press_escape(&mut app);
            assert!(!app.world().resource::<DragModel<Sketch>>().is_dragging());
            assert_eq!(
                app.world().resource::<DragModel<Sketch>>().state().rects,
                Vec::new()
            );
            assert!(
                app.world()
                    .resource::<NodeEntities<Sketch>>()
                    .get("draw-rect-preview")
                    .is_none(),
                "preview entity must vanish after Escape cancel"
            );
            send_mouse(
                &mut app,
                p_mid,
                PointerAction::Release(PointerButton::Primary),
            );

            // 3) Full drag and drop commits rectangle and removes preview overlay.
            send_mouse(
                &mut app,
                p_start,
                PointerAction::Move {
                    delta: p_start - p_mid,
                },
            );
            send_mouse(&mut app, p_start, PointerAction::Press(PointerButton::Primary));
            send_mouse(
                &mut app,
                p_end,
                PointerAction::Move {
                    delta: p_end - p_start,
                },
            );
            assert!(
                app.world()
                    .resource::<NodeEntities<Sketch>>()
                    .get("draw-rect-preview")
                    .is_some()
            );
            send_mouse(
                &mut app,
                p_end,
                PointerAction::Release(PointerButton::Primary),
            );
            assert_eq!(app.world().resource::<DragModel<Sketch>>().state().rects.len(), 1);
            assert!(
                app.world()
                    .resource::<NodeEntities<Sketch>>()
                    .get("draw-rect-preview")
                    .is_none()
            );
            assert!(
                app.world()
                    .resource::<NodeEntities<Sketch>>()
                    .get("rect-0")
                    .is_some()
            );
        }

        #[test]
        fn ecs_draw_segment_live_preview_escape_cancel_and_commit() {
            let mut app = canvas_app(segment_canvas_view);
            let p0 = screen_pos(&mut app, Vec3::new(-2.0, 0.0, 0.0));
            let p1 = screen_pos(&mut app, Vec3::new(2.0, 1.5, 0.0));

            send_mouse(&mut app, p0, PointerAction::Move { delta: p0 });
            send_mouse(&mut app, p0, PointerAction::Press(PointerButton::Primary));
            send_mouse(&mut app, p1, PointerAction::Move { delta: p1 - p0 });
            assert!(
                app.world()
                    .resource::<NodeEntities<Sketch>>()
                    .get("draw-segment-preview")
                    .is_some()
            );
            press_escape(&mut app);
            assert_eq!(
                app.world().resource::<DragModel<Sketch>>().state().segments,
                Vec::new()
            );
            assert!(
                app.world()
                    .resource::<NodeEntities<Sketch>>()
                    .get("draw-segment-preview")
                    .is_none()
            );
            send_mouse(&mut app, p1, PointerAction::Release(PointerButton::Primary));

            send_mouse(&mut app, p0, PointerAction::Move { delta: p0 - p1 });
            send_mouse(&mut app, p0, PointerAction::Press(PointerButton::Primary));
            send_mouse(&mut app, p1, PointerAction::Move { delta: p1 - p0 });
            send_mouse(&mut app, p1, PointerAction::Release(PointerButton::Primary));
            assert_eq!(
                app.world().resource::<DragModel<Sketch>>().state().segments.len(),
                1
            );
            assert!(
                app.world()
                    .resource::<NodeEntities<Sketch>>()
                    .get("seg-0")
                    .is_some()
            );
        }
    }
}
