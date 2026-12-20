//! Declarative, composable dragging for Bevy.
//!
//! The crate is a port of Dragology (*Declarative Dragging*). Describe the interface as a pure
//! function from state to a [`View`] and attach [`DragSpec`]s to the nodes that can be dragged.
//! The engine renders the target states speculatively, finds the dragged node by id, and
//! synthesizes the preview while dragging and the drop state on release.

mod behavior;
mod blend;
pub mod constraint;
mod easing;
mod geometry;
#[cfg(feature = "gradmesh")]
pub mod gizmo;
#[cfg(feature = "shared-graph")]
pub mod graph;
#[cfg(feature = "gradmesh")]
pub mod handles;
#[cfg(feature = "basic-terrain")]
pub mod heightmap;
pub mod history;
#[cfg(feature = "gradmesh")]
pub mod hud;
#[cfg(feature = "pbr")]
mod input;
#[cfg(feature = "gradmesh")]
pub mod label;
mod lerp;
mod model;
pub mod ops;
mod owned;
mod param;
#[cfg(feature = "pbr")]
mod plugin;
#[cfg(feature = "gradmesh")]
pub mod radial;
#[cfg(feature = "pbr")]
mod render;
mod rendering;
#[cfg(feature = "gradmesh")]
mod sdf;
#[cfg(feature = "pbr")]
mod shapes;
#[cfg(feature = "gradmesh")]
pub mod snapping;
mod solver;
mod space;
mod spec;
mod transition;
mod view;
#[cfg(feature = "gradmesh")]
pub mod widgets;

pub use behavior::{Chaining, DragBehavior, DragContext, Frame, ViewFn};
#[cfg(feature = "gradmesh")]
pub use bevy_gradmesh::SdfMaterial2d;
pub use blend::{Blend, Presence};
pub use constraint::Constraint;
#[cfg(feature = "pbr")]
pub use geometry::MeshGeometry;
pub use history::{DragHistory, DragHistoryPlugin};
#[cfg(feature = "gradmesh")]
pub use geometry::RenderConfig;
pub use geometry::{Bounds, Geometry};
#[cfg(feature = "pbr")]
pub use input::{DragPlane, TouchConfig};
pub use lerp::{blend_views, lerp_transform, lerp_views};
pub use model::{DragLifecycleEvent, DragModel};
pub use param::Param;
#[cfg(feature = "pbr")]
pub use plugin::{DraggableActive, DraggablePlugin};
#[cfg(feature = "pbr")]
pub use render::{DragNode, NodeEntities};
pub use rendering::Rendering;
#[cfg(feature = "gradmesh")]
pub use sdf::SdfShape;
pub use space::{DragSpace, Pointer, SurfaceSpace};
pub use spec::DragSpec;
pub use view::{DragFactory, GIZMO_LAYER, Hit, NodeId, View, ViewNode};

/// Internal leaf helpers for headless-safe and asset-preserving Bevy `App` setup.
#[cfg(feature = "pbr")]
pub(crate) mod app_support {
    use bevy::app::App;
    use bevy::asset::{Asset, AssetApp, AssetServer, Assets};

    /// Ensures `Assets<A>` exists without overwriting a pre-populated store.
    ///
    /// - If `Assets<A>` is already registered, leaves it untouched.
    /// - Otherwise, if `AssetServer` is present, calls `app.init_asset::<A>()`.
    /// - Otherwise, initializes a bare `Assets<A>` resource with no I/O or threads.
    pub(crate) fn ensure_asset<A: Asset>(app: &mut App) {
        if app.world().contains_resource::<Assets<A>>() {
            return;
        }
        if app.world().contains_resource::<AssetServer>() {
            app.init_asset::<A>();
        } else {
            app.init_resource::<Assets<A>>();
        }
    }

    pub(crate) fn has_asset_server(app: &App) -> bool {
        app.world().contains_resource::<AssetServer>()
    }

    pub(crate) fn has_window_events(app: &App) -> bool {
        app.world()
            .contains_resource::<bevy::ecs::message::Messages<bevy::window::WindowEvent>>()
    }
}
