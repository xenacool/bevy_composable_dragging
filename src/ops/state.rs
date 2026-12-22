//! The `state` and `custom` leaf operators.

use crate::core::{DragBehavior, DragContext, DragSpec, Frame};

/// A single target: the preview always shows `target`, and dropping switches to it.
///
/// This is the leaf operator that the others combine.
pub fn state<S: Clone + Send + Sync + 'static>(target: S) -> DragSpec<S> {
    DragSpec::new(move |context| {
        let view = context.render(&target);
        let anchor = context.projected_anchor(&view);
        let target = target.clone();
        Box::new(move |pointer| {
            Frame::new(
                view.clone(),
                target.clone(),
                anchor.map_or(f32::INFINITY, |anchor| anchor.distance(pointer.point)),
            )
            .with_preview_state(target.clone())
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
