//! Spatial gizmos, curve handles, face-to-face snapping, and shared scene graphs.

#[cfg(feature = "gradmesh")]
pub mod gizmo;
#[cfg(feature = "shared-graph")]
pub mod graph;
#[cfg(feature = "gradmesh")]
pub mod handles;
#[cfg(feature = "gradmesh")]
pub mod snapping;
pub mod snapping2d;
