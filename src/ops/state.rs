//! The `state` and `custom` leaf operators.

use crate::core::{DragBehavior, DragContext, DragSpec};

/// A single target: the preview always shows `target`, and dropping switches to it.
///
/// This is the leaf operator that the others combine.
pub fn state<S: Clone + Send + Sync + 'static>(target: S) -> DragSpec<S> {
    DragSpec::new(move |context| {
        let probe_view = context.probe(&target);
        let anchor = context.projected_anchor(&probe_view);
        let mut make_frame = context.static_target_frame(target.clone(), probe_view);
        Box::new(move |pointer| {
            let gap = anchor.map_or(f32::INFINITY, |anchor| anchor.distance(pointer.point));
            make_frame(gap)
        })
    })
}

/// Defines a drag from scratch: `compile` turns the [`DragContext`] into the behavior of one
/// drag. This is the escape hatch for behaviors the other operators cannot express, and the
/// counterpart of Dragology's `custom`; it is the same as [`DragSpec::new`].
pub fn custom<S>(
    compile: impl Fn(&DragContext<S>) -> DragBehavior<S> + Clone + Send + Sync + 'static,
) -> DragSpec<S> {
    DragSpec::new(compile)
}
