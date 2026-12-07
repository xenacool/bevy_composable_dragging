//! The Bevy plugin that wires everything together.

use bevy::picking::input::PointerInputPlugin;
use bevy::picking::mesh_picking::MeshPickingPlugin;
use bevy::picking::{PickingPlugin, PickingSystems};
use bevy::prelude::*;
use bevy::scene::ScenePlugin;

use crate::behavior::ViewFn;
#[cfg(feature = "gradmesh")]
use crate::geometry::RenderConfig;
use crate::input::{
    DragInputState, DragPlane, clear_frame_capture, drive_click_lock, finish_pointer_input,
    on_click, on_drag, on_drag_end, on_drag_start, on_press,
};
use crate::model::DragModel;
use crate::render::{NodeEntities, sync_nodes};
use crate::rendering::Rendering;
use crate::shapes::ShapeMeshes;
use crate::transition::advance_transitions;
use crate::view::View;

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
    #[cfg(feature = "gradmesh")]
    render_config: Option<RenderConfig>,
    rendering: Rendering,
}

impl<S> DraggablePlugin<S> {
    /// Creates the plugin for an interface that starts in `initial` and is drawn by `view_fn`.
    pub fn new(
        initial: S,
        view_fn: impl Fn(&S) -> View<S> + Clone + Send + Sync + 'static,
    ) -> Self {
        Self {
            initial,
            view_fn: ViewFn::new(view_fn),
            transition_duration: None,
            max_chains: None,
            click_lock: false,
            escape_cancel: true,
            #[cfg(feature = "gradmesh")]
            render_config: None,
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

    /// Sets render configuration for gradient shapes: morph steps, alpha steps, and gradient shade.
    #[cfg(feature = "gradmesh")]
    #[must_use]
    pub fn with_render_config(mut self, config: RenderConfig) -> Self {
        self.render_config = Some(config);
        self
    }
}

/// Registers what the nodes need from `bevy_gradmesh` in an app without a renderer, such as a
/// test app without a GPU: the material assets and their pool, but none of the GPU pipelines.
#[cfg(feature = "gradmesh")]
fn add_headless_assets(app: &mut App) {
    use bevy::sprite_render::ColorMaterial;
    use bevy_gradmesh::{
        GradMeshMaterial, GradMeshMaterial2d, GradMeshMaterialPool, SdfMaterial2d,
    };

    app.init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<ColorMaterial>()
        .init_asset::<GradMeshMaterial>()
        .init_asset::<GradMeshMaterial2d>()
        .init_asset::<SdfMaterial2d>()
        .init_resource::<GradMeshMaterialPool>();
}

impl<S: Clone + Send + Sync + 'static> Plugin for DraggablePlugin<S> {
    fn build(&self, app: &mut App) {
        // `DefaultPlugins` already contains the pointer input and picking plugins, but not the
        // mesh backend this crate relies on, so each plugin is checked on its own.
        if !app.is_plugin_added::<PointerInputPlugin>() {
            app.add_plugins(PointerInputPlugin);
        }
        if !app.is_plugin_added::<PickingPlugin>() {
            app.add_plugins(PickingPlugin);
        }
        if !app.is_plugin_added::<MeshPickingPlugin>() {
            app.add_plugins(MeshPickingPlugin);
        }
        if !app.is_plugin_added::<ScenePlugin>() {
            app.add_plugins(ScenePlugin);
        }
        if app.get_sub_app(bevy::render::RenderApp).is_none() {
            app.init_asset::<Mesh>().init_asset::<StandardMaterial>();
        }
        #[cfg(feature = "gradmesh")]
        if !app.is_plugin_added::<bevy_gradmesh::GradMeshPlugin>() {
            if app.get_sub_app(bevy::render::RenderApp).is_some() {
                app.add_plugins(bevy_gradmesh::GradMeshPlugin);
            } else {
                add_headless_assets(app);
            }
        }
        let mut model = DragModel::from_view_fn(self.initial.clone(), self.view_fn.clone());
        model.set_click_lock(self.click_lock);
        if let Some(seconds) = self.transition_duration {
            model.set_transition_duration(seconds);
        }
        if let Some(max) = self.max_chains {
            model.set_max_chains(max);
        }
        #[cfg(feature = "gradmesh")]
        if let Some(config) = self.render_config {
            app.insert_resource(config);
        } else {
            app.init_resource::<RenderConfig>();
        }
        app.insert_resource(model)
            .insert_resource(DragInputState::<S>::new(self.escape_cancel))
            .insert_resource(self.rendering)
            .init_resource::<DragPlane>()
            .init_resource::<ShapeMeshes>()
            .init_resource::<NodeEntities<S>>()
            .add_observer(on_press::<S>)
            .add_observer(on_click::<S>)
            .add_observer(on_drag_start::<S>)
            .add_observer(on_drag::<S>)
            .add_observer(on_drag_end::<S>)
            .add_systems(
                PreUpdate,
                (
                    drive_click_lock::<S>.before(PickingSystems::Hover),
                    finish_pointer_input::<S>
                        .after(PickingSystems::Hover)
                        .after(bevy::input::InputSystems),
                ),
            )
            .add_systems(Update, (advance_transitions::<S>, sync_nodes::<S>).chain())
            .add_systems(Last, clear_frame_capture::<S>);
    }
}
