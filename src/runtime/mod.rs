//! Drag state machine, undo history, ECS rendering, pointer input, and plugin wiring.

#[cfg(feature = "pbr")]
pub(crate) mod config;
pub mod history;
#[cfg(feature = "pbr")]
pub(crate) mod input;
pub(crate) mod model;
#[cfg(feature = "pbr")]
pub(crate) mod plugin;
#[cfg(feature = "pbr")]
pub(crate) mod render;
#[cfg(feature = "pbr")]
pub(crate) mod shapes;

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
