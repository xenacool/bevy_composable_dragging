//! Per-state plugin configuration, activation gating, drag plane, and touch settings.

use std::marker::PhantomData;

use bevy::picking::pointer::PointerId;
use bevy::prelude::*;

#[cfg(feature = "gradmesh")]
use crate::geometry::RenderConfig;
use crate::rendering::Rendering;
use crate::space::DragSpace;

/// Controls whether a [`DraggablePlugin<S>`](crate::DraggablePlugin)'s picking observers,
/// update systems, and [`LabelPlugin<S>`](crate::label::LabelPlugin) labels are active.
///
/// Insert or mutate this resource (`active.set_active(false)`) to pause one draggable interface
/// while another mode or screen is active without depending on `bevy_state`. Deactivating mid-drag
/// cleanly cancels any pending press or active drag session and hides managed labels for `S`.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct DraggableActive<S: 'static> {
    active: bool,
    marker: PhantomData<fn() -> S>,
}

impl<S: 'static> Default for DraggableActive<S> {
    fn default() -> Self {
        Self::new(true)
    }
}

impl<S: 'static> DraggableActive<S> {
    /// Creates an activation resource with the given initial state.
    #[must_use]
    pub fn new(active: bool) -> Self {
        Self {
            active,
            marker: PhantomData,
        }
    }

    /// Whether [`DraggablePlugin<S>`](crate::DraggablePlugin) is currently active.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Enables or pauses [`DraggablePlugin<S>`](crate::DraggablePlugin).
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }
}

pub(crate) fn is_plugin_active<S: 'static>(active: Option<Res<DraggableActive<S>>>) -> bool {
    active.is_none_or(|a| a.is_active())
}

pub(crate) fn is_plugin_inactive<S: 'static>(active: Option<Res<DraggableActive<S>>>) -> bool {
    active.is_some_and(|a| !a.is_active())
}

/// Touch and mobile ergonomics configuration for [`DraggablePlugin`](crate::DraggablePlugin).
///
/// Configures hit-slop inflation for `PointerId::Touch(_)` pointers and automatic cancellation
/// when a second touch pointer lands so multi-touch camera pan/pinch gestures can take over
/// cleanly.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct TouchConfig {
    /// Extra world-space hit radius (in world units) added around draggable nodes for touch
    /// pointers when exact mesh picking misses. Default is `0.0` (disabled).
    pub hit_slop: f32,
    /// Extra screen-space hit radius (in logical viewport pixels) converted at each camera and
    /// node depth for touch pointers when exact mesh picking misses. Default is `0.0` (disabled).
    pub hit_slop_px: f32,
    /// When `true` (default), pressing a second touch pointer while a touch press or drag is
    /// active cancels the drag (restoring the pre-drag state) and suppresses touch grabs until
    /// all touch pointers lift, allowing multi-touch camera controllers to take over cleanly.
    pub cancel_on_multi_touch: bool,
}

impl Default for TouchConfig {
    fn default() -> Self {
        Self {
            hit_slop: 0.0,
            hit_slop_px: 0.0,
            cancel_on_multi_touch: true,
        }
    }
}

impl TouchConfig {
    /// Creates a default touch configuration (`hit_slop: 0.0`, `hit_slop_px: 0.0`,
    /// `cancel_on_multi_touch: true`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the world-space touch hit-slop radius (clamped to `>= 0.0`).
    #[must_use]
    pub fn with_hit_slop(mut self, world_units: f32) -> Self {
        self.hit_slop = if world_units.is_finite() {
            world_units.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Sets the screen-space touch hit-slop radius in logical pixels (clamped to `>= 0.0`).
    #[must_use]
    pub fn with_hit_slop_px(mut self, logical_px: f32) -> Self {
        self.hit_slop_px = if logical_px.is_finite() {
            logical_px.max(0.0)
        } else {
            0.0
        };
        self
    }

    /// Sets whether a second touch pointer cancels an active touch drag for camera pan/pinch
    /// handoff.
    #[must_use]
    pub fn with_cancel_on_multi_touch(mut self, enabled: bool) -> Self {
        self.cancel_on_multi_touch = enabled;
        self
    }
}

fn sanitize_non_negative(value: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

/// Screen-space hit-slop configuration for mouse and touch pointers.
///
/// Adds a logical viewport-pixel pick margin around draggable nodes when exact mesh picking
/// misses, making thin handles, divider lines, and wireframe edges easier to grab. Both radii
/// default to `0.0` so mouse picking stays pixel-exact unless enabled here or per node via
/// [`ViewNode::with_hit_slop_px`](crate::ViewNode::with_hit_slop_px).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerHitSlop {
    /// Extra screen-space hit radius (in logical viewport pixels) for `PointerId::Mouse`.
    pub mouse_px: f32,
    /// Extra screen-space hit radius (in logical viewport pixels) for `PointerId::Touch(_)`.
    pub touch_px: f32,
}

impl PointerHitSlop {
    /// Creates a default screen-space hit-slop configuration (`mouse_px: 0.0`, `touch_px: 0.0`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the logical-pixel hit-slop radius for mouse pointers (clamped to `>= 0.0`).
    #[must_use]
    pub fn with_mouse_px(mut self, logical_px: f32) -> Self {
        self.mouse_px = sanitize_non_negative(logical_px);
        self
    }

    /// Sets the logical-pixel hit-slop radius for touch pointers (clamped to `>= 0.0`).
    #[must_use]
    pub fn with_touch_px(mut self, logical_px: f32) -> Self {
        self.touch_px = sanitize_non_negative(logical_px);
        self
    }

    /// Sets the same logical-pixel hit-slop radius for both mouse and touch pointers.
    #[must_use]
    pub fn with_all_px(mut self, logical_px: f32) -> Self {
        let px = sanitize_non_negative(logical_px);
        self.mouse_px = px;
        self.touch_px = px;
        self
    }

    pub(crate) fn px_for(self, pointer: PointerId, touch_cfg: TouchConfig) -> f32 {
        match pointer {
            PointerId::Mouse => sanitize_non_negative(self.mouse_px),
            PointerId::Touch(_) => {
                sanitize_non_negative(self.touch_px).max(sanitize_non_negative(touch_cfg.hit_slop_px))
            }
            PointerId::Custom(_) => 0.0,
        }
    }
}

/// The space that drags happen in when a node does not choose one with
/// [`ViewNode::draggable_in`](crate::ViewNode::draggable_in): the XY plane at depth `z`.
///
/// Drag specs work with positions in that plane. For 2D-style scenes the default of `z = 0` is
/// what you want; scenes with a perspective camera can move the plane to the depth of the
/// objects being dragged.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct DragPlane {
    /// The depth of the plane.
    pub z: f32,
}

impl DragPlane {
    /// The drag space of the plane.
    #[must_use]
    pub fn space(self) -> DragSpace {
        DragSpace::world_plane(self.z)
    }
}

/// Default maximum number of idle, scene-free entities kept warm in [`NodeEntities`](crate::NodeEntities)'s
/// recycle pool.
pub(crate) const DEFAULT_MAX_POOLED_ENTITIES: usize = 256;

/// Per-state runtime configuration inserted by [`DraggablePlugin<S>`](crate::DraggablePlugin).
///
/// Scoping [`Rendering`], [`DragPlane`], [`TouchConfig`], and (with `gradmesh`)
/// [`RenderConfig`] by `S` lets multiple [`DraggablePlugin`] instances coexist in one Bevy `App`
/// (for example, a 3D `Rendering::Spatial` viewport alongside a 2D `Rendering::Flat` minimap)
/// without overwriting each other's settings.
///
/// Fields left unset (`None`) inherit the corresponding global resource if present, keeping
/// single-plugin apps that insert global [`DragPlane`], [`TouchConfig`], or [`RenderConfig`]
/// resources backwards-compatible.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct DraggableConfig<S: 'static> {
    rendering: Rendering,
    drag_plane: Option<DragPlane>,
    touch_config: Option<TouchConfig>,
    pointer_hit_slop: Option<PointerHitSlop>,
    #[cfg(feature = "gradmesh")]
    render_config: Option<RenderConfig>,
    max_pooled_entities: usize,
    marker: PhantomData<fn() -> S>,
}

impl<S: 'static> Default for DraggableConfig<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: 'static> DraggableConfig<S> {
    /// Creates a per-state configuration with default [`Rendering::Spatial`], pool cap `256`,
    /// and unset overrides.
    #[must_use]
    pub fn new() -> Self {
        Self {
            rendering: Rendering::default(),
            drag_plane: None,
            touch_config: None,
            pointer_hit_slop: None,
            #[cfg(feature = "gradmesh")]
            render_config: None,
            max_pooled_entities: DEFAULT_MAX_POOLED_ENTITIES,
            marker: PhantomData,
        }
    }

    /// The default rendering mode for nodes of state `S`.
    #[must_use]
    pub fn rendering(&self) -> Rendering {
        self.rendering
    }

    /// Sets the default rendering mode for state `S` (builder form).
    #[must_use]
    pub fn with_rendering(mut self, rendering: Rendering) -> Self {
        self.rendering = rendering;
        self
    }

    /// Updates the default rendering mode for state `S` at runtime.
    pub fn set_rendering(&mut self, rendering: Rendering) {
        self.rendering = rendering;
    }

    /// The per-state drag plane override for `S`, if set.
    #[must_use]
    pub fn drag_plane(&self) -> Option<DragPlane> {
        self.drag_plane
    }

    /// Sets the per-state drag plane for `S` (builder form).
    #[must_use]
    pub fn with_drag_plane(mut self, plane: DragPlane) -> Self {
        self.drag_plane = Some(plane);
        self
    }

    /// Updates the per-state drag plane for `S` at runtime.
    pub fn set_drag_plane(&mut self, plane: DragPlane) {
        self.drag_plane = Some(plane);
    }

    /// The per-state touch configuration override for `S`, if set.
    #[must_use]
    pub fn touch_config(&self) -> Option<TouchConfig> {
        self.touch_config
    }

    /// Sets the per-state touch configuration for `S` (builder form).
    #[must_use]
    pub fn with_touch_config(mut self, config: TouchConfig) -> Self {
        self.touch_config = Some(config);
        self
    }

    /// Updates the per-state touch configuration for `S` at runtime.
    pub fn set_touch_config(&mut self, config: TouchConfig) {
        self.touch_config = Some(config);
    }

    /// The per-state pointer hit-slop override for `S`, if set.
    #[must_use]
    pub fn pointer_hit_slop(&self) -> Option<PointerHitSlop> {
        self.pointer_hit_slop
    }

    /// Sets the per-state screen-space hit-slop configuration for `S` (builder form).
    #[must_use]
    pub fn with_pointer_hit_slop(mut self, slop: PointerHitSlop) -> Self {
        self.pointer_hit_slop = Some(slop);
        self
    }

    /// Updates the per-state screen-space hit-slop configuration for `S` at runtime.
    pub fn set_pointer_hit_slop(&mut self, slop: PointerHitSlop) {
        self.pointer_hit_slop = Some(slop);
    }

    /// The per-state gradient render configuration override for `S`, if set.
    #[cfg(feature = "gradmesh")]
    #[must_use]
    pub fn render_config(&self) -> Option<RenderConfig> {
        self.render_config
    }

    /// Sets the per-state gradient render configuration for `S` (builder form).
    #[cfg(feature = "gradmesh")]
    #[must_use]
    pub fn with_render_config(mut self, config: RenderConfig) -> Self {
        self.render_config = Some(config);
        self
    }

    /// Updates the per-state gradient render configuration for `S` at runtime.
    #[cfg(feature = "gradmesh")]
    pub fn set_render_config(&mut self, config: RenderConfig) {
        self.render_config = Some(config);
    }

    /// Maximum number of idle, scene-free entities kept warm in [`NodeEntities`](crate::NodeEntities)'s
    /// recycle pool. Default is `256`.
    #[must_use]
    pub fn max_pooled_entities(&self) -> usize {
        self.max_pooled_entities
    }

    /// Sets the maximum recycle pool capacity for state `S` (builder form). Setting `0` disables
    /// entity pooling so removed nodes despawn immediately.
    #[must_use]
    pub fn with_max_pooled_entities(mut self, max: usize) -> Self {
        self.max_pooled_entities = max;
        self
    }

    /// Updates the maximum recycle pool capacity for state `S` at runtime.
    pub fn set_max_pooled_entities(&mut self, max: usize) {
        self.max_pooled_entities = max;
    }

    /// Resolves the effective recycle pool cap for `S`, defaulting to `256`.
    #[must_use]
    pub(crate) fn resolve_max_pooled_entities(config: Option<&Self>) -> usize {
        config.map_or(DEFAULT_MAX_POOLED_ENTITIES, Self::max_pooled_entities)
    }

    /// Resolves the effective [`DragPlane`] for `S`, falling back to `global` then default.
    #[must_use]
    pub(crate) fn resolve_drag_plane(
        config: Option<&Self>,
        global: Option<&DragPlane>,
    ) -> DragPlane {
        config
            .and_then(Self::drag_plane)
            .or_else(|| global.copied())
            .unwrap_or_default()
    }

    /// Resolves the effective [`TouchConfig`] for `S`, falling back to `global` then default.
    #[must_use]
    pub(crate) fn resolve_touch_config(
        config: Option<&Self>,
        global: Option<&TouchConfig>,
    ) -> TouchConfig {
        config
            .and_then(Self::touch_config)
            .or_else(|| global.copied())
            .unwrap_or_default()
    }

    /// Resolves the effective [`PointerHitSlop`] for `S`, falling back to `global` then default.
    #[must_use]
    pub(crate) fn resolve_pointer_hit_slop(
        config: Option<&Self>,
        global: Option<&PointerHitSlop>,
    ) -> PointerHitSlop {
        config
            .and_then(Self::pointer_hit_slop)
            .or_else(|| global.copied())
            .unwrap_or_default()
    }

    /// Resolves the effective default [`Rendering`] for `S`, falling back to `global` then default.
    #[must_use]
    pub(crate) fn resolve_rendering(
        config: Option<&Self>,
        global: Option<&Rendering>,
    ) -> Rendering {
        config
            .map(Self::rendering)
            .or_else(|| global.copied())
            .unwrap_or_default()
    }

    /// Resolves the effective [`RenderConfig`] for `S`, falling back to `global` then default.
    #[cfg(feature = "gradmesh")]
    #[must_use]
    pub(crate) fn resolve_render_config(
        config: Option<&Self>,
        global: Option<&RenderConfig>,
    ) -> RenderConfig {
        config
            .and_then(Self::render_config)
            .or_else(|| global.copied())
            .unwrap_or_default()
    }
}

/// System parameter bundling per-state [`DraggableConfig<S>`] with legacy global fallbacks.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct ResolvedInputConfig<'w, S: 'static> {
    config: Option<Res<'w, DraggableConfig<S>>>,
    plane: Option<Res<'w, DragPlane>>,
    touch_config: Option<Res<'w, TouchConfig>>,
    pointer_hit_slop: Option<Res<'w, PointerHitSlop>>,
}

impl<S: 'static> ResolvedInputConfig<'_, S> {
    pub(crate) fn drag_plane(&self) -> DragPlane {
        DraggableConfig::resolve_drag_plane(self.config.as_deref(), self.plane.as_deref())
    }

    pub(crate) fn touch_config(&self) -> TouchConfig {
        DraggableConfig::resolve_touch_config(self.config.as_deref(), self.touch_config.as_deref())
    }

    pub(crate) fn pointer_hit_slop(&self) -> PointerHitSlop {
        DraggableConfig::resolve_pointer_hit_slop(
            self.config.as_deref(),
            self.pointer_hit_slop.as_deref(),
        )
    }
}
