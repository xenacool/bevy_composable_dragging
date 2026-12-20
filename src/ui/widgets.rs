//! Composable 2D control widget kit built purely on [`View`], [`Lens`], [`SdfShape`], and
//! [`SdfMaterial2d`].
//!
//! Every widget returns plain [`ViewNode<S>`] values (or appends them via `push_into`), so
//! controls participate automatically in speculative previews, branch blending, undo/redo via
//! [`DragHistory`](crate::DragHistory), HUD-layer labels ([`LabelSpace::HudLayer`](crate::label::LabelSpace::HudLayer)),
//! and [`MaterialCache`](crate::shapes) pooling with zero extra ECS systems.
//!
//! Provided controls:
//! - [`slider`] (`Horizontal` or `Vertical` bounded `f32` track + fill + draggable thumb).
//! - [`range_slider`] (two bounded thumbs + optional draggable active span over `(f32, f32)`).
//! - [`pill_button`] (clickable SDF rounded pill button with active/inactive styling).
//! - [`xy_pad`] (2D bounded `Vec2` pad using [`across_plane`](crate::ops::across_plane)).
//! - [`wire`] (anti-aliased SDF line segment or quadratic Bézier curve + optional directional arrow).

use std::f32::consts::FRAC_PI_2;

use bevy::color::{Alpha, Color};
use bevy::math::{Dir3, Vec2, Vec3};
use bevy_gradmesh::SdfMaterial2d;

use crate::hud::{DEFAULT_LAYER, PETAL_DEPTH, Theme};
use crate::ops::{Lens, Snap, across_plane, along_axis, button};
use crate::ui::sdf::{PADDING, SdfShape};
use crate::space::DragSpace;
use crate::core::{View, ViewNode};

/// Axis orientation for [`Slider`] and [`RangeSlider`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Orientation {
    /// Increases left to right (`+X`).
    #[default]
    Horizontal,
    /// Increases bottom to top (`+Y`).
    Vertical,
}

impl Orientation {
    fn dir(self) -> Dir3 {
        match self {
            Self::Horizontal => Dir3::X,
            Self::Vertical => Dir3::Y,
        }
    }

    fn unit_2d(self) -> Vec2 {
        match self {
            Self::Horizontal => Vec2::X,
            Self::Vertical => Vec2::Y,
        }
    }
}

/// Visual styling and layer placement shared by widgets in this module.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidgetStyle {
    /// Background color of tracks, pads, and wells.
    pub track_color: Color,
    /// Accent color for active fills, active pill buttons, and wires.
    pub accent_color: Color,
    /// Fill color for draggable thumbs and pucks.
    pub thumb_color: Color,
    /// Fill color for inactive pill buttons.
    pub inactive_color: Color,
    /// Border color drawn around interactive pills, pads, and thumbs.
    pub border_color: Color,
    /// Anti-aliased single-pass SDF border thickness (in HUD/world units).
    pub border_width: f32,
    /// Render layer the widget nodes sit on (defaults to [`DEFAULT_LAYER`]).
    pub layer: usize,
    /// Base Z depth of the widget (defaults to [`PETAL_DEPTH`]).
    pub depth: f32,
    /// Subtle spring overshoot when switching states (`0.0` disables overshoot).
    pub overshoot: f32,
}

impl Default for WidgetStyle {
    fn default() -> Self {
        Self {
            track_color: Color::srgba(0.14, 0.17, 0.23, 0.94),
            accent_color: Color::srgb(0.24, 0.62, 0.96),
            thumb_color: Color::srgb(0.95, 0.97, 1.0),
            inactive_color: Color::srgba(0.22, 0.26, 0.34, 0.94),
            border_color: Color::srgba(0.78, 0.86, 0.98, 0.85),
            border_width: 1.75,
            layer: DEFAULT_LAYER,
            depth: PETAL_DEPTH,
            overshoot: 0.08,
        }
    }
}

impl WidgetStyle {
    /// Derives a widget palette aligned with a [`hud::Theme`](Theme).
    #[must_use]
    pub fn from_theme(theme: &Theme, accent: Color) -> Self {
        Self {
            track_color: theme.fill,
            accent_color: accent,
            thumb_color: Color::srgb(0.96, 0.98, 1.0),
            inactive_color: theme.fill,
            border_color: theme.border,
            border_width: theme.border_width.max(1.0),
            layer: theme.layer,
            depth: PETAL_DEPTH,
            overshoot: theme.overshoot,
        }
    }

    /// Overrides the accent color.
    #[must_use]
    pub fn with_accent(mut self, color: Color) -> Self {
        self.accent_color = color;
        self
    }

    /// Sets the render layer of all nodes produced by this widget.
    #[must_use]
    pub fn on_layer(mut self, layer: usize) -> Self {
        self.layer = layer;
        self
    }

    /// Sets the base Z depth of the widget.
    #[must_use]
    pub fn at_depth(mut self, depth: f32) -> Self {
        self.depth = depth;
        self
    }

    /// Sets the transition overshoot (`0.0` for none).
    #[must_use]
    pub fn with_overshoot(mut self, overshoot: f32) -> Self {
        self.overshoot = overshoot.max(0.0);
        self
    }
}

fn ordered_range(range: (f32, f32)) -> (f32, f32) {
    let a = if range.0.is_finite() { range.0 } else { 0.0 };
    let b = if range.1.is_finite() { range.1 } else { 1.0 };
    if a <= b { (a, b) } else { (b, a) }
}

fn snap_value(value: f32, step: Option<f32>, min: f32, max: f32) -> f32 {
    let v = match step {
        Some(s) if s.is_finite() && s > 0.0 => min + ((value - min) / s).round() * s,
        _ => value,
    };
    v.clamp(min, max)
}

fn normalized_fraction(value: f32, min: f32, span: f32, fallback: f32) -> f32 {
    if span > f32::EPSILON {
        (value - min) / span
    } else {
        fallback
    }
}

fn oriented_size(orientation: Orientation, along: f32, across: f32) -> Vec2 {
    match orientation {
        Orientation::Horizontal => Vec2::new(along, across),
        Orientation::Vertical => Vec2::new(across, along),
    }
}

fn build_track_node<S>(
    id: &str,
    center: Vec2,
    track_size: Vec2,
    thickness: f32,
    style: WidgetStyle,
) -> ViewNode<S> {
    let track_mat = SdfShape::rect(track_size)
        .with_corner_radius(thickness * 0.5)
        .with_color(style.track_color)
        .with_border(style.border_width * 0.6, style.border_color);
    style_node(
        ViewNode::sdf(format!("{id}-track"), track_mat)
            .at_xy(center)
            .pickable(false),
        style,
        style.depth,
    )
}

fn thumb_material(thumb_radius: f32, style: WidgetStyle) -> SdfMaterial2d {
    SdfShape::ellipse(Vec2::splat(thumb_radius * 2.0))
        .with_shade(0.16)
        .with_color(style.thumb_color)
        .with_border(style.border_width, style.accent_color)
}

fn style_node<S>(node: ViewNode<S>, style: WidgetStyle, z: f32) -> ViewNode<S> {
    node.with_z(z)
        .on_layer(style.layer)
        .with_overshoot(style.overshoot)
        .casts_shadow(false)
}

/// Bounded 1D slider widget (horizontal or vertical track + fill + draggable thumb).
pub struct Slider<S> {
    id: String,
    center: Vec2,
    length: f32,
    range: (f32, f32),
    lens: Lens<S, f32>,
    orientation: Orientation,
    thickness: f32,
    thumb_radius: f32,
    step: Option<f32>,
    style: WidgetStyle,
}

/// Creates a bounded 1D [`Slider`] centered at `center` with track length `length`, operating on
/// `lens` over `range = (min, max)`.
#[must_use]
pub fn slider<S: Clone + Send + Sync + 'static>(
    id: impl Into<String>,
    center: Vec2,
    length: f32,
    range: (f32, f32),
    lens: Lens<S, f32>,
) -> Slider<S> {
    Slider {
        id: id.into(),
        center,
        length: length.abs().max(1.0),
        range: ordered_range(range),
        lens,
        orientation: Orientation::Horizontal,
        thickness: 8.0,
        thumb_radius: 11.0,
        step: None,
        style: WidgetStyle::default(),
    }
}

impl<S: Clone + Send + Sync + 'static> Slider<S> {
    /// Sets the slider orientation ([`Orientation::Horizontal`] or [`Orientation::Vertical`]).
    #[must_use]
    pub fn orientation(mut self, orientation: Orientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// Makes this slider vertical (increases bottom to top).
    #[must_use]
    pub fn vertical(self) -> Self {
        self.orientation(Orientation::Vertical)
    }

    /// Sets the track thickness in HUD/world units.
    #[must_use]
    pub fn thickness(mut self, thickness: f32) -> Self {
        self.thickness = thickness.max(1.0);
        self
    }

    /// Sets the draggable thumb radius in HUD/world units.
    #[must_use]
    pub fn thumb_radius(mut self, radius: f32) -> Self {
        self.thumb_radius = radius.max(2.0);
        self
    }

    /// Snaps dragged values to multiples of `step` from the lower bound.
    #[must_use]
    pub fn with_step(mut self, step: f32) -> Self {
        self.step = (step.is_finite() && step > 0.0).then_some(step);
        self
    }

    /// Applies a [`WidgetStyle`].
    #[must_use]
    pub fn with_style(mut self, style: WidgetStyle) -> Self {
        self.style = style;
        self
    }

    /// Overrides the render layer of all nodes built by this slider.
    #[must_use]
    pub fn on_layer(mut self, layer: usize) -> Self {
        self.style.layer = layer;
        self
    }

    /// Builds the `ViewNode`s for this slider in `state`.
    #[must_use]
    pub fn build(&self, state: &S) -> Vec<ViewNode<S>> {
        let (min, max) = self.range;
        let span = max - min;
        let current = self.lens.get(state).clamp(min, max);
        let t = normalized_fraction(current, min, span, 0.0);
        let axis_2d = self.orientation.unit_2d();
        let start = self.center - axis_2d * (self.length * 0.5);
        let thumb_xy = start + axis_2d * (t * self.length);
        let fill_len = (t * self.length).max(self.thickness * 0.5);
        let fill_center = start + axis_2d * (fill_len * 0.5);

        let track = build_track_node(
            &self.id,
            self.center,
            oriented_size(self.orientation, self.length, self.thickness),
            self.thickness,
            self.style,
        );
        let fill_mat = SdfShape::rect(oriented_size(self.orientation, fill_len, self.thickness))
            .with_corner_radius(self.thickness * 0.5)
            .with_color(self.style.accent_color);
        let fill = style_node(
            ViewNode::sdf(format!("{}-fill", self.id), fill_mat)
                .at_xy(fill_center)
                .pickable(false),
            self.style,
            self.style.depth + 0.04,
        );
        let thumb = self.build_thumb(t, thumb_xy);
        vec![track, fill, thumb]
    }

    fn build_thumb(&self, t: f32, thumb_xy: Vec2) -> ViewNode<S> {
        let (min, max) = self.range;
        let span = max - min;
        let lens = self.lens.clone();
        let length = self.length;
        let step = self.step;
        let min_delta = -t * length;
        let max_delta = (1.0 - t) * length;
        let thumb_pos = thumb_xy.extend(self.style.depth + 0.12);
        let axis = self.orientation.dir();
        style_node(
            ViewNode::sdf(
                format!("{}-thumb", self.id),
                thumb_material(self.thumb_radius, self.style),
            )
            .at_xy(thumb_xy)
            .draggable_in(DragSpace::axis(thumb_pos, axis), move || {
                let lens = lens.clone();
                let mut tracked = along_axis(move |s: &S, delta: f32| {
                    let base = lens.get(s).clamp(min, max);
                    let raw = if span > f32::EPSILON {
                        base + (delta / length) * span
                    } else {
                        min
                    };
                    lens.set(s, snap_value(raw, step, min, max))
                })
                .clamp(min_delta, max_delta);
                if let Some(domain_step) = step
                    && span > f32::EPSILON
                {
                    let world_step = (domain_step / span) * length;
                    if world_step > f32::EPSILON {
                        tracked = tracked.snap(Snap::step(world_step));
                    }
                }
                tracked.into()
            }),
            self.style,
            self.style.depth + 0.12,
        )
    }

    /// Appends this slider's nodes directly into `view`.
    pub fn push_into(&self, state: &S, view: &mut View<S>) {
        for node in self.build(state) {
            view.push(node);
        }
    }
}

/// Bounded 1D range slider with two non-crossing thumbs (`min <= lo <= hi <= max`) and an
/// optional draggable active span bar that shifts `(lo, hi)` together while conserving span width.
pub struct RangeSlider<S> {
    id: String,
    center: Vec2,
    length: f32,
    range: (f32, f32),
    min_gap: f32,
    lens: Lens<S, (f32, f32)>,
    orientation: Orientation,
    thickness: f32,
    thumb_radius: f32,
    draggable_span: bool,
    style: WidgetStyle,
}

/// Creates a bounded [`RangeSlider`] operating on `lens: Lens<S, (f32, f32)>` over
/// `range = (min, max)`.
#[must_use]
pub fn range_slider<S: Clone + Send + Sync + 'static>(
    id: impl Into<String>,
    center: Vec2,
    length: f32,
    range: (f32, f32),
    lens: Lens<S, (f32, f32)>,
) -> RangeSlider<S> {
    RangeSlider {
        id: id.into(),
        center,
        length: length.abs().max(1.0),
        range: ordered_range(range),
        min_gap: 0.0,
        lens,
        orientation: Orientation::Horizontal,
        thickness: 8.0,
        thumb_radius: 11.0,
        draggable_span: true,
        style: WidgetStyle::default(),
    }
}

impl<S: Clone + Send + Sync + 'static> RangeSlider<S> {
    /// Sets the orientation ([`Orientation::Horizontal`] or [`Orientation::Vertical`]).
    #[must_use]
    pub fn orientation(mut self, orientation: Orientation) -> Self {
        self.orientation = orientation;
        self
    }

    /// Makes this range slider vertical.
    #[must_use]
    pub fn vertical(self) -> Self {
        self.orientation(Orientation::Vertical)
    }

    /// Sets the minimum separation `hi - lo` enforced between the two thumbs.
    #[must_use]
    pub fn with_min_gap(mut self, gap: f32) -> Self {
        self.min_gap = if gap.is_finite() { gap.max(0.0) } else { 0.0 };
        self
    }

    /// Enables or disables dragging the filled span bar between the two thumbs (`true` by default).
    #[must_use]
    pub fn with_draggable_span(mut self, enabled: bool) -> Self {
        self.draggable_span = enabled;
        self
    }

    /// Sets track thickness in HUD/world units.
    #[must_use]
    pub fn thickness(mut self, thickness: f32) -> Self {
        self.thickness = thickness.max(1.0);
        self
    }

    /// Sets thumb radius in HUD/world units.
    #[must_use]
    pub fn thumb_radius(mut self, radius: f32) -> Self {
        self.thumb_radius = radius.max(2.0);
        self
    }

    /// Applies a [`WidgetStyle`].
    #[must_use]
    pub fn with_style(mut self, style: WidgetStyle) -> Self {
        self.style = style;
        self
    }

    /// Overrides the render layer of all nodes built by this range slider.
    #[must_use]
    pub fn on_layer(mut self, layer: usize) -> Self {
        self.style.layer = layer;
        self
    }

    fn clamp_pair(&self, raw: (f32, f32)) -> (f32, f32) {
        let (min, max) = self.range;
        let span = max - min;
        let gap = self.min_gap.min(span);
        let a = if raw.0.is_finite() { raw.0 } else { min }.clamp(min, max);
        let b = if raw.1.is_finite() { raw.1 } else { max }.clamp(min, max);
        let (mut lo, mut hi) = if a <= b { (a, b) } else { (b, a) };
        if hi - lo < gap {
            hi = (lo + gap).min(max);
            lo = (hi - gap).max(min);
        }
        (lo, hi)
    }

    /// Builds the `ViewNode`s for this range slider in `state`.
    #[must_use]
    pub fn build(&self, state: &S) -> Vec<ViewNode<S>> {
        let (min, max) = self.range;
        let span = max - min;
        let (lo, hi) = self.clamp_pair(self.lens.get(state));
        let t_lo = normalized_fraction(lo, min, span, 0.0);
        let t_hi = normalized_fraction(hi, min, span, 0.0);

        let axis_2d = self.orientation.unit_2d();
        let start = self.center - axis_2d * (self.length * 0.5);
        let lo_xy = start + axis_2d * (t_lo * self.length);
        let hi_xy = start + axis_2d * (t_hi * self.length);
        let span_xy = lo_xy.midpoint(hi_xy);
        let span_len = ((t_hi - t_lo) * self.length).max(self.thickness * 0.5);

        let track = build_track_node(
            &self.id,
            self.center,
            oriented_size(self.orientation, self.length, self.thickness),
            self.thickness,
            self.style,
        );
        let span_node = self.build_span_node(span_xy, span_len, t_lo, t_hi);
        let thumb_mat = thumb_material(self.thumb_radius, self.style);
        let lo_thumb = self.build_lo_thumb(lo_xy, lo, hi, t_lo, thumb_mat.clone());
        let hi_thumb = self.build_hi_thumb(hi_xy, lo, hi, t_hi, thumb_mat);
        vec![track, span_node, lo_thumb, hi_thumb]
    }

    fn build_span_node(&self, span_xy: Vec2, span_len: f32, t_lo: f32, t_hi: f32) -> ViewNode<S> {
        let (min, max) = self.range;
        let span = max - min;
        let span_mat = SdfShape::rect(oriented_size(self.orientation, span_len, self.thickness))
            .with_corner_radius(self.thickness * 0.5)
            .with_color(self.style.accent_color);
        let mut span_node = style_node(
            ViewNode::sdf(format!("{}-span", self.id), span_mat).at_xy(span_xy),
            self.style,
            self.style.depth + 0.05,
        );
        if !self.draggable_span {
            return span_node.pickable(false);
        }
        let lens = self.lens.clone();
        let length = self.length;
        let span_pos = span_xy.extend(self.style.depth + 0.05);
        let axis = self.orientation.dir();
        span_node = span_node.draggable_in(DragSpace::axis(span_pos, axis), move || {
            let lens = lens.clone();
            along_axis(move |s: &S, delta: f32| {
                let (cur_lo, cur_hi) = lens.get(s);
                let cur_lo = cur_lo.clamp(min, max);
                let cur_hi = cur_hi.clamp(cur_lo, max);
                let domain_delta = if span > f32::EPSILON {
                    (delta / length) * span
                } else {
                    0.0
                };
                // Clamp shift so the active span width `(cur_hi - cur_lo)` is conserved exactly.
                let clamped_shift = domain_delta.clamp(min - cur_lo, max - cur_hi);
                lens.set(
                    s,
                    (
                        (cur_lo + clamped_shift).clamp(min, max),
                        (cur_hi + clamped_shift).clamp(min, max),
                    ),
                )
            })
            .clamp(-t_lo * length, (1.0 - t_hi) * length)
            .into()
        });
        span_node
    }

    fn build_lo_thumb(
        &self,
        lo_xy: Vec2,
        lo: f32,
        hi: f32,
        t_lo: f32,
        thumb_mat: SdfMaterial2d,
    ) -> ViewNode<S> {
        let (min, max) = self.range;
        let span = max - min;
        let gap = self.min_gap.min(span);
        let lens = self.lens.clone();
        let length = self.length;
        let lo_min_delta = -t_lo * length;
        let lo_max_delta = ((hi - gap - lo).max(0.0) / span.max(f32::EPSILON)) * length;
        let lo_pos = lo_xy.extend(self.style.depth + 0.14);
        style_node(
            ViewNode::sdf(format!("{}-lo", self.id), thumb_mat)
                .at_xy(lo_xy)
                .draggable_in(DragSpace::axis(lo_pos, self.orientation.dir()), move || {
                    let lens = lens.clone();
                    along_axis(move |s: &S, delta: f32| {
                        let (cur_lo, cur_hi) = lens.get(s);
                        let cur_hi = cur_hi.clamp(min + gap, max);
                        let cur_lo = cur_lo.clamp(min, cur_hi - gap);
                        let next_lo = if span > f32::EPSILON {
                            (cur_lo + (delta / length) * span).clamp(min, cur_hi - gap)
                        } else {
                            min
                        };
                        lens.set(s, (next_lo, cur_hi))
                    })
                    .clamp(lo_min_delta, lo_max_delta)
                    .into()
                }),
            self.style,
            self.style.depth + 0.14,
        )
    }

    fn build_hi_thumb(
        &self,
        hi_xy: Vec2,
        lo: f32,
        hi: f32,
        t_hi: f32,
        thumb_mat: SdfMaterial2d,
    ) -> ViewNode<S> {
        let (min, max) = self.range;
        let span = max - min;
        let gap = self.min_gap.min(span);
        let lens = self.lens.clone();
        let length = self.length;
        let hi_min_delta = -((hi - (lo + gap)).max(0.0) / span.max(f32::EPSILON)) * length;
        let hi_max_delta = (1.0 - t_hi) * length;
        let hi_pos = hi_xy.extend(self.style.depth + 0.16);
        style_node(
            ViewNode::sdf(format!("{}-hi", self.id), thumb_mat)
                .at_xy(hi_xy)
                .draggable_in(DragSpace::axis(hi_pos, self.orientation.dir()), move || {
                    let lens = lens.clone();
                    along_axis(move |s: &S, delta: f32| {
                        let (cur_lo, cur_hi) = lens.get(s);
                        let cur_lo = cur_lo.clamp(min, max - gap);
                        let cur_hi = cur_hi.clamp(cur_lo + gap, max);
                        let next_hi = if span > f32::EPSILON {
                            (cur_hi + (delta / length) * span).clamp(cur_lo + gap, max)
                        } else {
                            max
                        };
                        lens.set(s, (cur_lo, next_hi))
                    })
                    .clamp(hi_min_delta, hi_max_delta)
                    .into()
                }),
            self.style,
            self.style.depth + 0.16,
        )
    }

    /// Appends this range slider's nodes directly into `view`.
    pub fn push_into(&self, state: &S, view: &mut View<S>) {
        for node in self.build(state) {
            view.push(node);
        }
    }
}

/// Clickable SDF rounded pill button with active/inactive styling.
pub struct PillButton<S> {
    id: String,
    center: Vec2,
    size: Vec2,
    active: bool,
    target: S,
    cancel_radius: Option<f32>,
    style: WidgetStyle,
}

/// Creates a clickable rounded [`PillButton`] with node id `id` (so a HUD label can attach
/// directly with `Label::new(key, text, id)`).
#[must_use]
pub fn pill_button<S: Clone + Send + Sync + 'static>(
    id: impl Into<String>,
    center: Vec2,
    size: Vec2,
    active: bool,
    target: S,
) -> PillButton<S> {
    PillButton {
        id: id.into(),
        center,
        size: size.abs().max(Vec2::splat(4.0)),
        active,
        target,
        cancel_radius: None,
        style: WidgetStyle::default(),
    }
}

impl<S: Clone + Send + Sync + 'static> PillButton<S> {
    /// Sets how far the pointer may move from the press before the click cancels (defaults to
    /// half the button's diagonal).
    #[must_use]
    pub fn with_cancel_radius(mut self, radius: f32) -> Self {
        self.cancel_radius = Some(radius.max(0.0));
        self
    }

    /// Applies a [`WidgetStyle`].
    #[must_use]
    pub fn with_style(mut self, style: WidgetStyle) -> Self {
        self.style = style;
        self
    }

    /// Overrides the render layer.
    #[must_use]
    pub fn on_layer(mut self, layer: usize) -> Self {
        self.style.layer = layer;
        self
    }

    /// Builds the pill button `ViewNode`.
    #[must_use]
    pub fn build(self) -> ViewNode<S> {
        let fill = if self.active {
            self.style.accent_color
        } else {
            self.style.inactive_color
        };
        let border = if self.active {
            self.style.thumb_color
        } else {
            self.style.border_color
        };
        let mat = SdfShape::rect(self.size)
            .with_corner_radius(self.size.y * 0.5)
            .with_shade(0.18)
            .with_color(fill)
            .with_border(self.style.border_width, border);
        let cancel_radius = self
            .cancel_radius
            .unwrap_or_else(|| self.size.length() * 0.5);
        let target = self.target;
        style_node(
            ViewNode::sdf(self.id, mat)
                .at_xy(self.center)
                .draggable_in(DragSpace::world_plane(self.style.depth), move || {
                    button(target.clone(), cancel_radius)
                }),
            self.style,
            self.style.depth,
        )
    }

    /// Appends this pill button directly into `view`.
    pub fn push_into(self, view: &mut View<S>) {
        view.push(self.build());
    }
}

/// 2D bounded `Vec2` pad using [`across_plane`].
pub struct XyPad<S> {
    id: String,
    center: Vec2,
    size: Vec2,
    x_range: (f32, f32),
    y_range: (f32, f32),
    lens: Lens<S, Vec2>,
    thumb_radius: f32,
    corner_radius: f32,
    step: Option<Vec2>,
    style: WidgetStyle,
}

/// Creates a bounded 2D [`XyPad`] operating on `lens: Lens<S, Vec2>` over `x_range` and `y_range`.
#[must_use]
pub fn xy_pad<S: Clone + Send + Sync + 'static>(
    id: impl Into<String>,
    center: Vec2,
    size: Vec2,
    x_range: (f32, f32),
    y_range: (f32, f32),
    lens: Lens<S, Vec2>,
) -> XyPad<S> {
    XyPad {
        id: id.into(),
        center,
        size: size.abs().max(Vec2::splat(8.0)),
        x_range: ordered_range(x_range),
        y_range: ordered_range(y_range),
        lens,
        thumb_radius: 10.0,
        corner_radius: 10.0,
        step: None,
        style: WidgetStyle::default(),
    }
}

impl<S: Clone + Send + Sync + 'static> XyPad<S> {
    /// Sets the draggable puck radius.
    #[must_use]
    pub fn thumb_radius(mut self, radius: f32) -> Self {
        self.thumb_radius = radius.max(2.0);
        self
    }

    /// Sets the pad corner radius.
    #[must_use]
    pub fn corner_radius(mut self, radius: f32) -> Self {
        self.corner_radius = radius.max(0.0);
        self
    }

    /// Snaps dragged `(x, y)` coordinates to grid steps in domain units.
    #[must_use]
    pub fn with_step(mut self, step: Vec2) -> Self {
        self.step = Some(step);
        self
    }

    /// Applies a [`WidgetStyle`].
    #[must_use]
    pub fn with_style(mut self, style: WidgetStyle) -> Self {
        self.style = style;
        self
    }

    /// Overrides the render layer.
    #[must_use]
    pub fn on_layer(mut self, layer: usize) -> Self {
        self.style.layer = layer;
        self
    }

    /// Builds the `ViewNode`s for this XY pad in `state`.
    #[must_use]
    pub fn build(&self, state: &S) -> Vec<ViewNode<S>> {
        let (x_min, x_max) = self.x_range;
        let (y_min, y_max) = self.y_range;
        let raw = self.lens.get(state);
        let cur = Vec2::new(raw.x.clamp(x_min, x_max), raw.y.clamp(y_min, y_max));
        let tx = normalized_fraction(cur.x, x_min, x_max - x_min, 0.5);
        let ty = normalized_fraction(cur.y, y_min, y_max - y_min, 0.5);

        let inset = self.thumb_radius.min(self.size.min_element() * 0.4);
        let usable = (self.size - Vec2::splat(inset * 2.0)).max(Vec2::splat(1.0));
        let origin = self.center - usable * 0.5;
        let thumb_xy = origin + Vec2::new(tx * usable.x, ty * usable.y);

        let bg_mat = SdfShape::rect(self.size)
            .with_corner_radius(self.corner_radius)
            .with_color(self.style.track_color)
            .with_border(self.style.border_width, self.style.border_color);
        let bg = style_node(
            ViewNode::sdf(format!("{}-bg", self.id), bg_mat)
                .at_xy(self.center)
                .pickable(false),
            self.style,
            self.style.depth,
        );
        let (guide_h, guide_v) = self.build_guides(usable, thumb_xy);
        let thumb = self.build_thumb(usable, thumb_xy);
        vec![bg, guide_h, guide_v, thumb]
    }

    fn build_guides(&self, usable: Vec2, thumb_xy: Vec2) -> (ViewNode<S>, ViewNode<S>) {
        let guide_color = self.style.accent_color.with_alpha(0.32);
        let guide_h = style_node(
            ViewNode::sdf(
                format!("{}-cross-h", self.id),
                SdfShape::rect(Vec2::new(usable.x, 1.5)).with_color(guide_color),
            )
            .at_xy(Vec2::new(self.center.x, thumb_xy.y))
            .pickable(false),
            self.style,
            self.style.depth + 0.04,
        );
        let guide_v = style_node(
            ViewNode::sdf(
                format!("{}-cross-v", self.id),
                SdfShape::rect(Vec2::new(1.5, usable.y)).with_color(guide_color),
            )
            .at_xy(Vec2::new(thumb_xy.x, self.center.y))
            .pickable(false),
            self.style,
            self.style.depth + 0.04,
        );
        (guide_h, guide_v)
    }

    fn build_thumb(&self, usable: Vec2, thumb_xy: Vec2) -> ViewNode<S> {
        let (x_min, x_max) = self.x_range;
        let (y_min, y_max) = self.y_range;
        let (x_span, y_span) = (x_max - x_min, y_max - y_min);
        let lens = self.lens.clone();
        let step = self.step;
        style_node(
            ViewNode::sdf(
                format!("{}-thumb", self.id),
                thumb_material(self.thumb_radius, self.style),
            )
            .at_xy(thumb_xy)
            .draggable_in(DragSpace::world_plane(self.style.depth + 0.12), move || {
                let lens = lens.clone();
                across_plane(move |s: &S, delta: Vec3| {
                    let base = lens.get(s);
                    let bx = base.x.clamp(x_min, x_max);
                    let by = base.y.clamp(y_min, y_max);
                    let nx = if x_span > f32::EPSILON {
                        bx + (delta.x / usable.x) * x_span
                    } else {
                        x_min
                    };
                    let ny = if y_span > f32::EPSILON {
                        by + (delta.y / usable.y) * y_span
                    } else {
                        y_min
                    };
                    let next = Vec2::new(
                        snap_value(nx, step.map(|st| st.x), x_min, x_max),
                        snap_value(ny, step.map(|st| st.y), y_min, y_max),
                    );
                    lens.set(s, next)
                })
                .with_measured_gap()
                .into()
            }),
            self.style,
            self.style.depth + 0.12,
        )
    }

    /// Appends this XY pad's nodes directly into `view`.
    pub fn push_into(&self, state: &S, view: &mut View<S>) {
        for node in self.build(state) {
            view.push(node);
        }
    }
}

/// Anti-aliased SDF wire connecting two 2D points (straight capsule or quadratic Bézier curve)
/// with an optional directional SDF arrowhead indicator.
#[derive(Clone, Debug)]
pub struct Wire {
    id: String,
    from: Vec2,
    to: Vec2,
    control: Option<Vec2>,
    thickness: f32,
    color: Color,
    arrow_radius: Option<f32>,
    arrow_t: f32,
    layer: usize,
    depth: f32,
}

/// Creates a straight anti-aliased SDF [`Wire`] connecting `from` to `to`.
#[must_use]
pub fn wire(id: impl Into<String>, from: Vec2, to: Vec2) -> Wire {
    Wire {
        id: id.into(),
        from,
        to,
        control: None,
        thickness: 3.0,
        color: WidgetStyle::default().accent_color,
        arrow_radius: None,
        arrow_t: 0.55,
        layer: DEFAULT_LAYER,
        depth: PETAL_DEPTH - 0.1,
    }
}

impl Wire {
    /// Curves the wire into a quadratic Bézier through control point `control`.
    #[must_use]
    pub fn curved(mut self, control: Vec2) -> Self {
        self.control = Some(control);
        self
    }

    /// Curves the wire automatically with a midpoint bow offset perpendicular to `to - from`.
    #[must_use]
    pub fn bowed(mut self, offset: f32) -> Self {
        let mid = self.from.midpoint(self.to);
        let dir = (self.to - self.from).normalize_or_zero();
        let perp = Vec2::new(-dir.y, dir.x);
        self.control = Some(mid + perp * offset);
        self
    }

    /// Sets the stroke thickness in HUD/world units.
    #[must_use]
    pub fn with_thickness(mut self, thickness: f32) -> Self {
        self.thickness = if thickness.is_finite() {
            thickness.max(0.5)
        } else {
            3.0
        };
        self
    }

    /// Sets the wire color.
    #[must_use]
    pub fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Adds a directional SDF triangle arrow of circumradius `radius` along the wire.
    #[must_use]
    pub fn with_arrow(mut self, radius: f32) -> Self {
        self.arrow_radius = (radius.is_finite() && radius > 0.0).then_some(radius);
        self
    }

    /// Places the directional arrow at parameter `t` in `[0.0, 1.0]` along the wire (default `0.55`).
    #[must_use]
    pub fn with_arrow_t(mut self, t: f32) -> Self {
        self.arrow_t = t.clamp(0.0, 1.0);
        self
    }

    /// Sets the render layer of the wire nodes.
    #[must_use]
    pub fn on_layer(mut self, layer: usize) -> Self {
        self.layer = layer;
        self
    }

    /// Sets the Z depth of the wire.
    #[must_use]
    pub fn at_depth(mut self, depth: f32) -> Self {
        self.depth = depth;
        self
    }

    /// Builds the `ViewNode`s for this wire (1 node without arrow, 2 nodes with directional arrow).
    #[must_use]
    pub fn build<S>(&self) -> Vec<ViewNode<S>> {
        let radius = self.thickness * 0.5;
        let (mat, center, arrow_pos, tangent) = if let Some(control) = self.control {
            let min = self.from.min(control).min(self.to) - Vec2::splat(radius);
            let max = self.from.max(control).max(self.to) + Vec2::splat(radius);
            let center = min.midpoint(max);
            let t = self.arrow_t;
            let inv = 1.0 - t;
            let pos = self.from * (inv * inv) + control * (2.0 * inv * t) + self.to * (t * t);
            let deriv = (control - self.from) * (2.0 * inv) + (self.to - control) * (2.0 * t);
            let mat = SdfMaterial2d::quadratic_bezier(self.from, control, self.to, radius)
                .with_padding(PADDING)
                .with_color(self.color);
            (mat, center, pos, deriv.normalize_or_zero())
        } else {
            let center = self.from.midpoint(self.to);
            let pos = self.from.lerp(self.to, self.arrow_t);
            let tangent = (self.to - self.from).normalize_or_zero();
            let mat = SdfMaterial2d::segment(self.from, self.to, radius)
                .with_padding(PADDING)
                .with_color(self.color);
            (mat, center, pos, tangent)
        };

        let mut nodes = vec![
            ViewNode::sdf(self.id.clone(), mat)
                .at_xy(center)
                .with_z(self.depth)
                .on_layer(self.layer)
                .pickable(false)
                .casts_shadow(false),
        ];

        if let Some(arrow_r) = self.arrow_radius
            && tangent.length_squared() > 0.5
        {
            let arrow_mat = SdfMaterial2d::polygon(3, arrow_r)
                .with_padding(PADDING)
                .with_color(self.color);
            nodes.push(
                ViewNode::sdf(format!("{}-arrow", self.id), arrow_mat)
                    .at_xy(arrow_pos)
                    .with_z(self.depth + 0.02)
                    .with_rotation_xy(tangent.to_angle() - FRAC_PI_2)
                    .on_layer(self.layer)
                    .pickable(false)
                    .casts_shadow(false),
            );
        }
        nodes
    }

    /// Appends this wire's nodes directly into `view`.
    pub fn push_into<S>(&self, view: &mut View<S>) {
        for node in self.build() {
            view.push(node);
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::runtime::model::DragModel;

    #[derive(Clone, Debug, PartialEq)]
    struct Panel {
        gain: f32,
        trim: (f32, f32),
        enabled: bool,
        xy: Vec2,
    }

    impl Default for Panel {
        fn default() -> Self {
            Self {
                gain: 0.5,
                trim: (2.0, 6.0),
                enabled: false,
                xy: Vec2::new(0.0, 0.0),
            }
        }
    }

    fn panel_view(state: &Panel) -> View<Panel> {
        let mut view = View::new();
        slider(
            "gain",
            Vec2::new(0.0, 100.0),
            200.0,
            (0.0, 1.0),
            Lens::new(
                |p: &Panel| p.gain,
                |p: &Panel, v| Panel { gain: v, ..*p },
            ),
        )
        .push_into(state, &mut view);

        range_slider(
            "trim",
            Vec2::new(0.0, 40.0),
            200.0,
            (0.0, 10.0),
            Lens::new(
                |p: &Panel| p.trim,
                |p: &Panel, v| Panel { trim: v, ..*p },
            ),
        )
        .with_min_gap(1.0)
        .push_into(state, &mut view);

        pill_button(
            "toggle",
            Vec2::new(0.0, -20.0),
            Vec2::new(110.0, 32.0),
            state.enabled,
            Panel {
                enabled: !state.enabled,
                ..*state
            },
        )
        .push_into(&mut view);

        xy_pad(
            "pad",
            Vec2::new(0.0, -140.0),
            Vec2::new(140.0, 140.0),
            (-1.0, 1.0),
            (-1.0, 1.0),
            Lens::new(|p: &Panel| p.xy, |p: &Panel, v| Panel { xy: v, ..*p }),
        )
        .push_into(state, &mut view);

        wire("link", Vec2::new(-80.0, -240.0), Vec2::new(80.0, -220.0))
            .bowed(24.0)
            .with_arrow(7.0)
            .push_into(&mut view);

        view
    }

    #[test]
    fn slider_pill_button_xy_pad_and_wire_round_trip_and_clamp() {
        let mut model = DragModel::new(Panel::default(), panel_view);

        // Slider starts at 0.5 -> center x = 0.0; drag +50 on length 200 -> 0.75.
        let thumb_pos = model.view().world_position("gain-thumb").unwrap();
        assert!(thumb_pos.x.abs() < 1e-3);
        assert!(model.begin_drag("gain-thumb", thumb_pos));
        assert!(model.update_drag(thumb_pos + Vec3::X * 50.0));
        model.drop_drag();
        assert!((model.state().gain - 0.75).abs() < 1e-3);

        // Drag far past upper bound clamps to 1.0.
        let thumb_pos = model.view().world_position("gain-thumb").unwrap();
        assert!(model.begin_drag("gain-thumb", thumb_pos));
        assert!(model.update_drag(thumb_pos + Vec3::X * 500.0));
        model.drop_drag();
        assert!((model.state().gain - 1.0).abs() < 1e-4);

        // Pill button toggles `enabled` on click and cancels if dragged far away.
        let btn_pos = model.view().world_position("toggle").unwrap();
        assert!(model.begin_drag("toggle", btn_pos));
        assert!(model.update_drag(btn_pos + Vec3::X * 400.0));
        model.drop_drag();
        assert!(!model.state().enabled, "drag far off button cancels click");

        assert!(model.begin_drag("toggle", btn_pos));
        assert!(model.update_drag(btn_pos));
        model.drop_drag();
        assert!(model.state().enabled);

        // XY pad drags within bounds and clamps extreme overshoots to corners.
        let pad_thumb = model.view().world_position("pad-thumb").unwrap();
        assert!(model.begin_drag("pad-thumb", pad_thumb));
        assert!(model.update_drag(pad_thumb + Vec3::new(300.0, -300.0, 0.0)));
        model.drop_drag();
        assert!((model.state().xy.x - 1.0).abs() < 1e-4);
        assert!((model.state().xy.y - (-1.0)).abs() < 1e-4);

        // Curved wire + directional arrow nodes exist and are non-pickable.
        assert!(model.view().get("link").is_some());
        assert!(model.view().get("link-arrow").is_some());
        assert!(!model.view().get("link").unwrap().pickable);
    }

    #[test]
    fn range_slider_span_drag_conserves_width_against_walls() {
        let mut model = DragModel::new(Panel::default(), panel_view);
        // Initial trim is (2.0, 6.0) (width 4.0) on [0.0, 10.0].
        let span_pos = model.view().world_position("trim-span").unwrap();
        assert!(model.begin_drag("trim-span", span_pos));
        assert!(model.update_drag(span_pos + Vec3::X * 500.0));
        model.drop_drag();
        assert!((model.state().trim.0 - 6.0).abs() < 1e-3);
        assert!((model.state().trim.1 - 10.0).abs() < 1e-3);

        let span_pos = model.view().world_position("trim-span").unwrap();
        assert!(model.begin_drag("trim-span", span_pos));
        assert!(model.update_drag(span_pos - Vec3::X * 500.0));
        model.drop_drag();
        assert!((model.state().trim.0 - 0.0).abs() < 1e-3);
        assert!((model.state().trim.1 - 4.0).abs() < 1e-3);
    }

    proptest! {
        #[test]
        fn range_slider_always_preserves_ordering_bounds_and_min_gap(
            ops in prop::collection::vec((0_u8..3, -300.0_f32..300.0), 1..25),
        ) {
            let mut model = DragModel::new(Panel::default(), panel_view);
            for (kind, delta) in ops {
                let (node_id, prev_width) = match kind {
                    0 => ("trim-lo", None),
                    1 => ("trim-hi", None),
                    _ => ("trim-span", Some(model.state().trim.1 - model.state().trim.0)),
                };
                let start = model.view().world_position(node_id).unwrap();
                prop_assert!(model.begin_drag(node_id, start));
                prop_assert!(model.update_drag(start + Vec3::X * delta));
                model.drop_drag();
                let (lo, hi) = model.state().trim;
                prop_assert!((-1e-4..=10.0 + 1e-4).contains(&lo), "lo={lo}");
                prop_assert!((-1e-4..=10.0 + 1e-4).contains(&hi), "hi={hi}");
                prop_assert!(lo <= hi + 1e-4, "lo={lo} > hi={hi}");
                prop_assert!(hi - lo >= 1.0 - 1e-3, "min_gap violated: lo={lo}, hi={hi}");
                if let Some(w) = prev_width {
                    prop_assert!(
                        ((hi - lo) - w).abs() < 1e-3,
                        "span drag must conserve width {w}, got {}",
                        hi - lo
                    );
                }
            }
        }
    }
}
