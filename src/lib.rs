//! Declarative, composable dragging for Bevy.
//!
//! The crate is a port of Dragology (*Declarative Dragging*). Describe the interface as a pure
//! function from state to a [`View`] and attach [`DragSpec`]s to the nodes that can be dragged.
//! The engine renders the target states speculatively, finds the dragged node by id, and
//! synthesizes the preview while dragging and the drop state on release.

mod anim;
pub mod constraint;
mod core;
mod geometry;
#[cfg(feature = "basic-terrain")]
pub mod heightmap;
pub mod ops;
mod owned;
mod param;
mod rendering;
mod runtime;
mod solver;
mod space;
mod tools;
mod ui;

pub use anim::blend::Blend;
pub use anim::lerp::{blend_views, lerp_transform, lerp_views};
#[cfg(feature = "gradmesh")]
pub use bevy_gradmesh::SdfMaterial2d;
pub use constraint::Constraint;
pub use core::{
    Chaining, DragBehavior, DragContext, DragSpec, EvalPass, Frame, GIZMO_LAYER, Hit, NodeId,
    Presence, View, ViewFn, ViewNode,
};
#[cfg(feature = "pbr")]
pub use geometry::MeshGeometry;
#[cfg(feature = "gradmesh")]
pub use geometry::{BatchInstance, BatchInstances, InstancedBatch, InstancedMesh, RenderConfig};
pub use geometry::{Bounds, Geometry};
pub use param::Param;
pub use rendering::Rendering;
pub use runtime::history;
pub use runtime::history::{DragHistory, DragHistoryPlugin};
#[cfg(feature = "pbr")]
pub use runtime::config::{
    DragPlane, DraggableActive, DraggableConfig, PointerHitSlop, TouchConfig,
};
pub use runtime::model::{DragLifecycleEvent, DragLifecycleKind, DragModel};
#[cfg(feature = "pbr")]
pub use runtime::plugin::DraggablePlugin;
#[cfg(feature = "pbr")]
pub use runtime::render::{DragNode, NodeEntities};
pub use space::{DragSpace, Pointer, SurfaceSpace};
#[cfg(feature = "gradmesh")]
pub use tools::{gizmo, handles, snapping};
pub use tools::snapping2d;
#[cfg(feature = "shared-graph")]
pub use tools::graph;
#[cfg(feature = "gradmesh")]
pub use ui::sdf::SdfShape;
#[cfg(feature = "gradmesh")]
pub use ui::{hud, label, radial, widgets};
