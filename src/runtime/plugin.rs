//! The Bevy plugin that wires everything together.

use std::marker::PhantomData;

use bevy::picking::input::PointerInputPlugin;
use bevy::picking::mesh_picking::MeshPickingPlugin;
use bevy::picking::{PickingPlugin, PickingSystems};
use bevy::prelude::*;
use bevy::scene::ScenePlugin;

use crate::core::{EvalPass, View, ViewFn};
#[cfg(feature = "gradmesh")]
use crate::geometry::RenderConfig;
use crate::rendering::Rendering;
use crate::runtime::config::{
    DragPlane, DraggableActive, DraggableConfig, PointerHitSlop, TouchConfig, is_plugin_active,
    is_plugin_inactive,
};
use crate::runtime::input::{
    DragInputState, clear_frame_capture, deactivate_if_inactive, drive_click_lock,
    finish_pointer_input, on_click, on_drag, on_drag_end, on_drag_start, on_press,
};
use crate::runtime::model::{DragModel, DragModelConfig};
use crate::runtime::render::{NodeEntities, sync_nodes};
use crate::runtime::shapes::{MaterialCache, ShapeMeshes};

/// Advances the running transition of the model, if any.
fn advance_transitions<S: Clone + Send + Sync + 'static>(
    time: Option<Res<Time>>,
    mut model: ResMut<DragModel<S>>,
) {
    if let Some(time) = time
        && model.is_transitioning()
    {
        model.advance_transition(time.delta_secs());
    }
}

/// Makes the interface described by a view function over the state `S` draggable.
///
/// The plugin inserts a [`DragModel<S>`] resource, renders its view as mesh entities, and turns
/// pointer events on the nodes that carry a drag spec into drags. The scene needs a camera; the
/// drag plane defaults to the XY plane at `z = 0` (see [`DragPlane`]). Nodes are drawn as `Mesh3d`
/// entities for a `Camera3d`, or as flat `Mesh2d` entities for a `Camera2d` with
/// [`with_rendering`](Self::with_rendering).
pub struct DraggablePlugin<S> {
    initial: S,
    view_fn: ViewFn<S>,
    transition_duration: Option<f32>,
    max_chains: Option<usize>,
    click_lock: bool,
    escape_cancel: bool,
    active: bool,
    drag_plane: Option<DragPlane>,
    touch_config: Option<TouchConfig>,
    pointer_hit_slop: Option<PointerHitSlop>,
    #[cfg(feature = "gradmesh")]
    render_config: Option<RenderConfig>,
    max_pooled_entities: Option<usize>,
    rendering: Rendering,
}

impl<S> DraggablePlugin<S> {
    /// Creates the plugin for an interface that starts in `initial` and is drawn by `view_fn`.
    pub fn new(
        initial: S,
        view_fn: impl Fn(&S) -> View<S> + Clone + Send + Sync + 'static,
    ) -> Self {
        Self::with_view_fn(initial, ViewFn::new(view_fn))
    }

    /// Creates the plugin for an interface that starts in `initial` and is drawn by a pass-aware
    /// `view_fn`.
    pub fn new_with_pass(
        initial: S,
        view_fn: impl Fn(&S, EvalPass) -> View<S> + Clone + Send + Sync + 'static,
    ) -> Self {
        Self::with_view_fn(initial, ViewFn::with_pass(view_fn))
    }

    /// Creates the plugin for an interface that starts in `initial` and is drawn by a pre-built
    /// [`ViewFn`].
    pub fn with_view_fn(initial: S, view_fn: ViewFn<S>) -> Self {
        Self {
            initial,
            view_fn,
            transition_duration: None,
            max_chains: None,
            click_lock: false,
            escape_cancel: true,
            active: true,
            drag_plane: None,
            touch_config: None,
            pointer_hit_slop: None,
            #[cfg(feature = "gradmesh")]
            render_config: None,
            max_pooled_entities: None,
            rendering: Rendering::default(),
        }
    }

    /// Chooses between `Mesh3d` entities for a `Camera3d` (the default) and flat `Mesh2d`
    /// entities for a `Camera2d`. Single nodes override it with `ViewNode::flat` and
    /// `ViewNode::spatial`. See [`Rendering`].
    #[must_use]
    pub fn with_rendering(mut self, rendering: Rendering) -> Self {
        self.rendering = rendering;
        self
    }

    /// Sets how long the animation after a drop takes, in seconds. Zero snaps instantly.
    #[must_use]
    pub fn with_transition_duration(mut self, seconds: f32) -> Self {
        self.transition_duration = Some(seconds);
        self
    }

    /// Sets how many times one pointer position may chain into a new drag before the engine stops.
    /// The default is 16, which covers deeply nested chaining without looping indefinitely.
    #[must_use]
    pub fn with_max_chains(mut self, max: usize) -> Self {
        self.max_chains = Some(max.max(1));
        self
    }

    /// Enables or disables optional-hold (click-lock) dragging by default (click-to-grab → move →
    /// click-to-drop). Disabled (`false`) by default; individual nodes may override it with
    /// [`ViewNode::with_click_lock`](crate::ViewNode::with_click_lock).
    #[must_use]
    pub fn with_click_lock(mut self, enabled: bool) -> Self {
        self.click_lock = enabled;
        self
    }

    /// Enables or disables cancelling an active drag when `KeyCode::Escape` is pressed. Enabled
    /// (`true`) by default.
    #[must_use]
    pub fn with_escape_cancel(mut self, enabled: bool) -> Self {
        self.escape_cancel = enabled;
        self
    }

    /// Sets whether this plugin starts active (`true` by default). Toggle at runtime through the
    /// [`DraggableActive<S>`] resource.
    #[must_use]
    pub fn with_active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Sets the default drag plane for state `S` via [`DragPlane`] without overwriting other
    /// mounted plugins' planes.
    #[must_use]
    pub fn with_drag_plane(mut self, plane: DragPlane) -> Self {
        self.drag_plane = Some(plane);
        self
    }

    /// Configures touch hit-slop inflation and multi-touch camera handoff via [`TouchConfig`].
    #[must_use]
    pub fn with_touch_config(mut self, config: TouchConfig) -> Self {
        self.touch_config = Some(config);
        self
    }

    /// Configures screen-space hit-slop radii for mouse and touch pointers via
    /// [`PointerHitSlop`].
    #[must_use]
    pub fn with_pointer_hit_slop(mut self, slop: PointerHitSlop) -> Self {
        self.pointer_hit_slop = Some(slop);
        self
    }

    /// Sets render configuration for gradient shapes: morph steps, alpha steps, and gradient shade.
    #[cfg(feature = "gradmesh")]
    #[must_use]
    pub fn with_render_config(mut self, config: RenderConfig) -> Self {
        self.render_config = Some(config);
        self
    }

    /// Sets the maximum number of idle, scene-free entities retained in
    /// [`NodeEntities`](crate::NodeEntities)'s recycle pool (default `256`).
    #[must_use]
    pub fn with_max_pooled_entities(mut self, max: usize) -> Self {
        self.max_pooled_entities = Some(max);
        self
    }
}

#[derive(Resource)]
struct DraggablePluginRegistered<S: 'static>(PhantomData<fn() -> S>);

impl<S: Clone + Send + Sync + 'static> Plugin for DraggablePlugin<S> {
    fn is_unique(&self) -> bool {
        false
    }

    fn build(&self, app: &mut App) {
        if app
            .world()
            .contains_resource::<DraggablePluginRegistered<S>>()
        {
            return;
        }
        app.insert_resource(DraggablePluginRegistered::<S>(PhantomData));

        // `DefaultPlugins` already contains the pointer input and picking plugins, but not the
        // mesh backend this crate relies on, so each plugin is checked on its own.
        // In bare headless apps without `WindowPlugin` or `AssetPlugin`, skip plugins that
        // require `WindowEvent` or `AssetServer` so `app.update()` never panics.
        if !app.is_plugin_added::<PointerInputPlugin>() && crate::runtime::app_support::has_window_events(app)
        {
            app.add_plugins(PointerInputPlugin);
        }
        if !app.is_plugin_added::<PickingPlugin>() {
            app.add_plugins(PickingPlugin);
        }
        crate::runtime::app_support::ensure_asset::<Mesh>(app);
        crate::runtime::app_support::ensure_asset::<StandardMaterial>(app);
        if !app.is_plugin_added::<MeshPickingPlugin>() {
            app.add_plugins(MeshPickingPlugin);
        }
        if !app.is_plugin_added::<ScenePlugin>() && crate::runtime::app_support::has_asset_server(app) {
            app.add_plugins(ScenePlugin);
        }
        #[cfg(feature = "gradmesh")]
        {
            app.add_plugins(bevy_gradmesh::GradMeshPlugin);
            crate::runtime::app_support::ensure_asset::<bevy::sprite_render::ColorMaterial>(app);
            crate::runtime::app_support::ensure_asset::<crate::geometry::BatchInstances>(app);
        }
        let model = DragModel::from_view_fn_with_config(
            self.initial.clone(),
            self.view_fn.clone(),
            DragModelConfig {
                click_lock: self.click_lock,
                transition_duration: self.transition_duration,
                max_chains: self.max_chains,
            },
        );
        let mut config = DraggableConfig::<S>::new().with_rendering(self.rendering);
        if let Some(plane) = self.drag_plane {
            config = config.with_drag_plane(plane);
        }
        if let Some(touch) = self.touch_config {
            config = config.with_touch_config(touch);
        }
        if let Some(slop) = self.pointer_hit_slop {
            config = config.with_pointer_hit_slop(slop);
        }
        #[cfg(feature = "gradmesh")]
        if let Some(render_cfg) = self.render_config {
            config = config.with_render_config(render_cfg);
        }
        if let Some(max_pooled) = self.max_pooled_entities {
            config = config.with_max_pooled_entities(max_pooled);
        }
        #[cfg(feature = "gradmesh")]
        app.init_resource::<RenderConfig>();
        app.init_resource::<TouchConfig>()
            .init_resource::<PointerHitSlop>()
            .init_resource::<DragPlane>()
            .insert_resource(model)
            .insert_resource(config)
            .insert_resource(DragInputState::<S>::new(self.escape_cancel))
            .insert_resource(DraggableActive::<S>::new(self.active))
            .init_resource::<ShapeMeshes>()
            .init_resource::<MaterialCache>()
            .init_resource::<NodeEntities<S>>()
            .add_observer(on_press::<S>)
            .add_observer(on_click::<S>)
            .add_observer(on_drag_start::<S>)
            .add_observer(on_drag::<S>)
            .add_observer(on_drag_end::<S>)
            .add_systems(
                PreUpdate,
                (
                    deactivate_if_inactive::<S>.run_if(is_plugin_inactive::<S>),
                    drive_click_lock::<S>
                        .in_set(PickingSystems::Hover)
                        .after(bevy::picking::hover::generate_hovermap)
                        .before(bevy::picking::events::pointer_events)
                        .run_if(is_plugin_active::<S>),
                    finish_pointer_input::<S>
                        .after(PickingSystems::Hover)
                        .after(bevy::input::InputSystems)
                        .run_if(is_plugin_active::<S>),
                ),
            )
            .add_systems(
                Update,
                (advance_transitions::<S>, sync_nodes::<S>)
                    .chain()
                    .run_if(is_plugin_active::<S>),
            )
            .add_systems(Last, clear_frame_capture::<S>);
    }
}
