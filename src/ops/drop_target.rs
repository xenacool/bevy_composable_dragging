//! The `drop_target` operator.

use crate::core::Frame;
use crate::core::DragSpec;
use crate::core::NodeId;

/// Drops into `state` when the pointer is over the node `target`, for example a trash bin.
///
/// The gap is zero while the pointer is inside the target and infinite outside, so inside
/// [`closest`](super::closest) the target wins whenever the pointer is over it. The target's
/// bounds are taken from the state the drag started in, which keeps them stable even when
/// dropping removes or moves the target. Dragology measures them in `state` instead; see
/// [`drop_target_with_bounds`] for that.
pub fn drop_target<S: Clone + Send + Sync + 'static>(
    target: impl Into<NodeId>,
    state: S,
) -> DragSpec<S> {
    drop_target_measured(target, state, None)
}

/// Like [`drop_target`], but the bounds of `target` are measured in the view of `bounds_state`.
/// Passing `state` itself gives Dragology's default; another state helps when the target moves
/// or vanishes in `state`.
pub fn drop_target_with_bounds<S: Clone + Send + Sync + 'static>(
    target: impl Into<NodeId>,
    state: S,
    bounds_state: S,
) -> DragSpec<S> {
    drop_target_measured(target, state, Some(bounds_state))
}

fn drop_target_measured<S: Clone + Send + Sync + 'static>(
    target: impl Into<NodeId>,
    state: S,
    bounds_state: Option<S>,
) -> DragSpec<S> {
    let target: NodeId = target.into();
    DragSpec::new(move |context| {
        let bounds = context.render(
            bounds_state
                .as_ref()
                .unwrap_or_else(|| context.start_state()),
        );
        let view = context.render(&state);
        let state = state.clone();
        let target = target.clone();
        Box::new(move |pointer| {
            let inside = bounds.is_hit(&target, pointer.ray);
            let gap = if inside { 0.0 } else { f32::INFINITY };
            Frame::new(view.clone(), state.clone(), gap).with_preview_state(state.clone())
        })
    })
}

#[cfg(test)]
mod tests {
    use crate::space::Pointer;
    use bevy::math::{Vec2, Vec3};

    use super::*;
    use crate::ops::testing::{Slot, context};
    use crate::ops::{closest, state};
    #[test]
    fn the_gap_is_zero_inside_the_target_and_infinite_outside() {
        let mut behavior = drop_target("bin", Slot(2)).compile(&context());
        let inside = behavior(Pointer::from(Vec2::new(105.0, 5.0)));
        assert_eq!(inside.gap, 0.0);
        assert_eq!(inside.drop_state, Slot(2));
        assert!(
            behavior(Pointer::from(Vec2::new(50.0, 0.0)))
                .gap
                .is_infinite()
        );
    }

    #[test]
    fn the_pointer_not_the_node_origin_is_tested() {
        // The node was grabbed 10 units left of its origin, so the pointer is 10 to the right
        // of the position the behavior receives.
        let context = context().with_grab_offset(Vec3::new(10.0, 0.0, 0.0));
        let mut behavior = drop_target("bin", Slot(2)).compile(&context);
        let grabbed = |real: f32| {
            Pointer::at(Vec3::new(real, 0.0, 0.0)).moved_to(Vec3::new(real - 10.0, 0.0, 0.0))
        };
        assert_eq!(behavior(grabbed(105.0)).gap, 0.0);
        assert!(behavior(grabbed(111.0)).gap.is_infinite());
    }

    #[test]
    fn the_bounds_can_be_measured_in_another_state() {
        use crate::core::DragContext;
        use crate::core::{View, ViewNode};
        // The bin sits at x = 100 in slot 0 and has moved to x = 200 in slot 2.
        let view = |slot: &Slot| {
            let x = if slot.0 == 2 { 200.0 } else { 100.0 };
            View::new()
                .with(ViewNode::circle("item", 1.0))
                .with(ViewNode::rectangle("bin", Vec2::new(20.0, 20.0)).at_xy(Vec2::new(x, 0.0)))
        };
        let context = DragContext::new(view, "item".into(), Slot(0));
        let mut at_start = drop_target("bin", Slot(2)).compile(&context);
        assert_eq!(at_start(Pointer::from(Vec2::new(100.0, 0.0))).gap, 0.0);
        let mut in_target_state =
            drop_target_with_bounds("bin", Slot(2), Slot(2)).compile(&context);
        assert_eq!(
            in_target_state(Pointer::from(Vec2::new(200.0, 0.0))).gap,
            0.0
        );
        assert!(
            in_target_state(Pointer::from(Vec2::new(100.0, 0.0)))
                .gap
                .is_infinite()
        );
    }

    #[test]
    fn wins_a_closest_when_the_pointer_is_over_it() {
        let spec = closest([drop_target("bin", Slot(2)), state(Slot(1))]);
        let mut behavior = spec.compile(&context());
        assert_eq!(
            behavior(Pointer::from(Vec2::new(100.0, 0.0))).drop_state,
            Slot(2)
        );
        assert_eq!(
            behavior(Pointer::from(Vec2::new(12.0, 0.0))).drop_state,
            Slot(1)
        );
    }
}
