//! Pass-trace tests for [`EvalPass`] (`#46`), running with zero optional features.

use std::sync::atomic::{AtomicUsize, Ordering};

use bevy::math::{Vec2, Vec3};
use bevy_composable_dragging::ops::{Lens, closest, drop_target, state, substate, vary};
use bevy_composable_dragging::{
    DragContext, DragModel, EvalPass, Pointer, View, ViewFn, ViewNode, param,
};

struct PassCounters([AtomicUsize; 3]);

impl PassCounters {
    const fn new() -> Self {
        Self([AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)])
    }

    fn reset(&self) {
        for c in &self.0 {
            c.store(0, Ordering::Relaxed);
        }
    }

    fn record(&self, pass: EvalPass) {
        self.0[pass as usize].fetch_add(1, Ordering::Relaxed);
    }

    fn counts(&self) -> (usize, usize, usize) {
        (
            self.0[0].load(Ordering::Relaxed),
            self.0[1].load(Ordering::Relaxed),
            self.0[2].load(Ordering::Relaxed),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Slot(usize);

fn tag_pass<S>(mut view: View<S>, pass: EvalPass) -> View<S> {
    match pass {
        EvalPass::Probe => {}
        EvalPass::InteractiveDrag => view.push(ViewNode::rectangle("draft", Vec2::ONE)),
        EvalPass::Settled => view.push(ViewNode::rectangle("final", Vec2::ONE)),
    }
    view
}

#[test]
fn closest_candidates_probe_without_interactive_and_settle_only_on_commit() {
    static COUNTERS: [PassCounters; 5] = [const { PassCounters::new() }; 5];
    COUNTERS.iter().for_each(PassCounters::reset);

    let mut model = DragModel::new_with_pass(Slot(0), |slot: &Slot, pass| {
        COUNTERS[slot.0].record(pass);
        let view = View::new().with(
            ViewNode::circle("item", 1.0)
                .at_xy(Vec2::new(slot.0 as f32 * 10.0, 0.0))
                .draggable(|| closest((0..5).map(|i| state(Slot(i))))),
        );
        tag_pass(view, pass)
    });
    model.set_transition_duration(0.0);

    assert_eq!(COUNTERS[0].counts(), (0, 0, 1));
    assert!(model.view().get("final").is_some());

    assert!(model.begin_drag("item", Vec3::ZERO));
    for (i, c) in COUNTERS.iter().enumerate() {
        assert_eq!(c.counts().0, 1, "slot {i} probed once");
        assert_eq!(c.counts().2, usize::from(i == 0));
    }

    assert!(model.update_drag(Vec3::new(20.0, 0.0, 0.0)));
    assert_eq!(model.preview_drop_state(), Some(&Slot(2)));
    assert!(model.view().get("draft").is_some() && model.view().get("final").is_none());
    let slot2_interactive = COUNTERS[2].counts().1;
    assert!(slot2_interactive >= 1);
    for i in [1, 3, 4] {
        assert_eq!(COUNTERS[i].counts(), (1, 0, 0));
    }

    // Jittering inside slot 2 hits the cached InteractiveDrag view.
    assert!(model.update_drag(Vec3::new(20.4, 0.2, 0.0)));
    assert_eq!(COUNTERS[2].counts().1, slot2_interactive);

    assert!(model.update_drag(Vec3::new(40.0, 0.0, 0.0)));
    assert!(COUNTERS[4].counts().1 >= 1);
    for i in [1, 3] {
        assert_eq!(COUNTERS[i].counts(), (1, 0, 0));
    }
    for (i, c) in COUNTERS.iter().enumerate() {
        assert_eq!(c.counts().2, usize::from(i == 0));
    }

    assert_eq!(model.commit_drag(), Some((Slot(0), Slot(4))));
    assert_eq!(COUNTERS[4].counts().2, 1);
    assert!(model.view().get("final").is_some() && model.view().get("draft").is_none());
}

#[derive(Clone, Debug, PartialEq)]
struct Slider {
    value: f32,
}

#[test]
fn vary_probes_during_minimization_previews_interactive_and_cancels_settled() {
    static COUNTS: PassCounters = PassCounters::new();
    COUNTS.reset();

    let mut model = DragModel::new_with_pass(Slider { value: 0.2 }, |s: &Slider, pass| {
        COUNTS.record(pass);
        let view = View::new().with(
            ViewNode::circle("knob", 2.0)
                .at_xy(Vec2::new(s.value * 100.0, 0.0))
                .draggable_by(|s: &Slider| vary(s.clone(), [param!(Slider, value)])),
        );
        tag_pass(view, pass)
    });
    model.set_transition_duration(0.0);

    assert!(model.begin_drag("knob", Vec3::new(20.0, 0.0, 0.0)));
    assert!(model.update_drag(Vec3::new(65.0, 0.0, 0.0)));
    assert!(model.update_drag(Vec3::new(80.0, 0.0, 0.0)));
    let (probe, interactive, settled) = COUNTS.counts();
    assert!(probe >= 10 && interactive >= 2 && settled == 1);
    assert!(model.view().get("draft").is_some() && model.view().get("final").is_none());

    assert!(model.cancel_drag());
    assert_eq!(COUNTS.counts().2, 2);
    assert!((model.state().value - 0.2).abs() < 1e-6);
    assert!(model.view().get("final").is_some());
}

#[derive(Clone, Debug, PartialEq)]
struct Workspace {
    slot: usize,
    pinned_note: usize,
}

#[test]
fn eval_pass_propagates_through_substate_drop_target_and_modifiers() {
    static COUNTS: PassCounters = PassCounters::new();
    COUNTS.reset();

    let mut model = DragModel::new_with_pass(
        Workspace { slot: 0, pinned_note: 7 },
        |ws: &Workspace, pass| {
            COUNTS.record(pass);
            let view = View::new()
                .with(
                    ViewNode::circle("card", 2.0)
                        .at_xy(Vec2::new(ws.slot as f32 * 10.0, 0.0))
                        .draggable(|| {
                            let lens = Lens::new(
                                |w: &Workspace| w.slot,
                                |w: &Workspace, slot| Workspace { slot, ..w.clone() },
                            );
                            substate(
                                lens,
                                closest([drop_target("bin", 99usize), state(0), state(1)])
                                    .with_floating()
                                    .with_overlay(|_| vec![ViewNode::circle("badge", 1.0)]),
                            )
                        }),
                )
                .with(ViewNode::rectangle("bin", Vec2::splat(10.0)).at_xy(Vec2::new(100.0, 0.0)));
            tag_pass(view, pass)
        },
    );
    model.set_transition_duration(0.0);

    assert!(model.begin_drag("card", Vec3::ZERO));
    assert!(model.update_drag(Vec3::new(11.0, 0.0, 0.0)));
    assert_eq!(model.preview_drop_state(), Some(&Workspace { slot: 1, pinned_note: 7 }));
    assert!(model.view().get("draft").is_some() && model.view().get("final").is_none());
    assert!(COUNTS.counts().0 >= 3 && COUNTS.counts().2 == 1);

    assert!(model.update_drag(Vec3::new(100.0, 0.0, 0.0)));
    assert_eq!(model.commit_drag().unwrap().1.slot, 99);
    assert_eq!(COUNTS.counts().2, 2);
    assert!(model.view().get("final").is_some());
}

#[test]
fn legacy_view_fn_constructors_compile_and_preserve_semantics() {
    let build = |slot: &Slot| {
        View::new().with(ViewNode::circle("dot", 1.0).at_xy(Vec2::new(slot.0 as f32, 0.0)))
    };
    let vf = ViewFn::new(build);
    assert!(!vf.is_pass_aware());
    assert_eq!(
        vf.call(&Slot(3)).world_position("dot"),
        vf.call_in(&Slot(3), EvalPass::Probe).world_position("dot")
    );

    let ctx = DragContext::new(build, "dot".into(), Slot(0));
    let frame = state(Slot(2)).compile(&ctx)(Pointer::from(Vec2::new(2.0, 0.0)));
    assert_eq!(frame.drop_state, Slot(2));
    assert!(frame.gap < 1e-4);
}
