//! Animated transitions between views.

use crate::core::View;
use crate::anim::lerp::animate_views;

/// How long the default drop animation takes, in seconds.
pub(crate) const DEFAULT_DURATION: f32 = 0.2;

/// An animation from one view to another.
#[cfg_attr(not(feature = "pbr"), allow(dead_code))]
pub(crate) struct Transition<S> {
    from: View<S>,
    to: View<S>,
    elapsed: f32,
    duration: f32,
}

impl<S: Clone> Transition<S> {
    /// Starts a transition that takes `duration` seconds.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn new(from: View<S>, to: View<S>, duration: f32) -> Self {
        Self {
            from,
            to,
            elapsed: 0.0,
            duration,
        }
    }

    /// Returns the active transition's target view when running, otherwise `fallback`.
    pub(crate) fn resolve_target<'a>(
        transition: Option<&'a Self>,
        fallback: &'a View<S>,
    ) -> &'a View<S> {
        match transition {
            Some(running) => &running.to,
            None => fallback,
        }
    }

    /// Replaces the target view while keeping the elapsed time, returning the updated view.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn retarget_view(&mut self, to: View<S>) -> View<S> {
        self.to = to;
        self.current()
    }

    /// Replaces the target view while keeping `dragged` pinned to its target position.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn retarget_pinned(&mut self, to: View<S>, dragged: &str) -> View<S> {
        self.to = to;
        self.current_pinned(dragged)
    }

    /// The view to show right now.
    pub(crate) fn current(&self) -> View<S> {
        animate_views(&self.from, &self.to, self.elapsed / self.duration)
    }

    /// The view to show right now with `dragged` pinned to its target position so it never lags
    /// behind the pointer while the rest of the preview animates.
    pub(crate) fn current_pinned(&self, dragged: &str) -> View<S> {
        pinned(self.current(), &self.to, dragged)
    }

    /// Advances a branch transition by `seconds`, returning `(shown_view, finished)`.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn step_pinned(&mut self, seconds: f32, dragged: &str) -> (View<S>, bool) {
        self.elapsed += seconds;
        if self.elapsed >= self.duration {
            (self.to.clone(), true)
        } else {
            (self.current_pinned(dragged), false)
        }
    }

    /// Advances a drop transition by `seconds`, calling `on_finish` when the transition settles.
    #[cfg_attr(not(feature = "pbr"), allow(dead_code))]
    pub(crate) fn step_view(
        &mut self,
        seconds: f32,
        on_finish: impl FnOnce() -> View<S>,
    ) -> (View<S>, bool) {
        self.elapsed += seconds;
        if self.elapsed >= self.duration {
            (on_finish(), true)
        } else {
            (self.current(), false)
        }
    }
}

/// The blended `view` with the dragged node taken straight from `latest`, so it never lags
/// behind the pointer while the rest of the preview animates.
pub(crate) fn pinned<S>(mut view: View<S>, latest: &View<S>, dragged: &str) -> View<S> {
    if let (Some(latest), Some(mut world)) = (
        latest.world_transform(dragged),
        view.world_transform(dragged),
    ) {
        world.translation = latest.translation;
        view.set_world_transform(dragged, world);
    }
    view
}

#[cfg(test)]
mod tests {
    use bevy::math::Vec2;

    use super::*;
    use crate::core::ViewNode;

    fn at(x: f32) -> View<()> {
        View::new().with(ViewNode::circle("n", 1.0).at_xy(Vec2::new(x, 0.0)))
    }

    #[test]
    fn eases_from_start_to_target() {
        let mut transition = Transition::new(at(0.0), at(10.0), 1.0);
        assert!(transition.current().world_position("n").unwrap().x.abs() < 1e-5);
        let (mid, finished) = transition.step_view(0.5, || at(10.0));
        let halfway = mid.world_position("n").unwrap().x;
        assert!(
            halfway > 5.0 && halfway < 10.0,
            "ease-out is ahead: {halfway}"
        );
        assert!(!finished);
        let (done, finished) = transition.step_view(0.5, || at(10.0));
        assert!(finished);
        assert!((done.world_position("n").unwrap().x - 10.0).abs() < 1e-5);
    }

    #[test]
    fn pinning_a_dragged_parent_keeps_fading_children_at_their_local_offset() {
        let from: View<()> = View::new()
            .with(ViewNode::circle("term", 1.0).at_xy(Vec2::new(0.0, 0.0)))
            .with(
                ViewNode::circle("plus", 0.5)
                    .with_parent("term")
                    .at_xy(Vec2::new(-0.5, 0.0)),
            );
        let to: View<()> = View::new()
            .with(ViewNode::circle("term", 1.0).at_xy(Vec2::new(6.0, 0.0)))
            .with(
                ViewNode::circle("minus", 0.5)
                    .with_parent("term")
                    .at_xy(Vec2::new(-0.5, 0.0)),
            );
        let mut transition = Transition::new(from, to, 1.0);
        let (mid, finished) = transition.step_pinned(0.25, "term");
        assert!(!finished);
        assert!((mid.world_position("term").unwrap().x - 6.0).abs() < 1e-4);
        assert!(
            (mid.world_position("plus").unwrap().x - 5.5).abs() < 1e-4,
            "leaving child must not overshoot or lag when parent is pinned"
        );
        assert!(
            (mid.world_position("minus").unwrap().x - 5.5).abs() < 1e-4,
            "entering child must not overshoot past parent when parent is pinned"
        );
    }
}
