//! Verification suites for `graspable_math`: algebraic invariants, exhaustive reachable-state
//! non-terminality and rational equivalence, softlock mutant checks, 60 Hz headless ECS transition
//! checks, and real-picking tour execution.

use bevy::asset::AssetPlugin;
use bevy::prelude::*;
use bevy::scene::ScenePlugin;
use bevy::sprite_render::{ColorMaterial, MeshMaterial2d};
use bevy_composable_dragging::graph::{Graph, Id};
use bevy_composable_dragging::{
    DragContext, DragModel, DragNode, DragSpec, DraggablePlugin, Frame, Pointer, RenderConfig,
    Rendering, SdfMaterial2d,
};
use bevy_gradmesh::{GradMeshMaterial, GradMeshMaterial2d, GradMeshMaterialPool};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Duration;

use crate::algebra::{Expr, can_divide_by};
use crate::common;
use crate::equation::Equation;
use crate::layout::{ADVANCE, EM, VIEWPORT_HEIGHT, view};
use crate::sync_glyph_opacity;

fn show(eq: &Equation) -> String {
    eq.canonical_key()
}

fn pick(candidates: Vec<Equation>, wanted: &str) -> Equation {
    candidates
        .into_iter()
        .find(|eq| show(eq) == wanted)
        .unwrap_or_else(|| panic!("expected {wanted}"))
}

fn merged(pairs: Vec<(usize, Equation)>) -> Vec<Equation> {
    pairs.into_iter().map(|(_, eq)| eq).collect()
}

fn drag(eq: &Equation, node: &str, spec: DragSpec<Equation>, pointer: Vec2) -> Frame<Equation> {
    spec.compile(&DragContext::new(view, node.to_owned().into(), eq.clone()))(Pointer::from(
        pointer,
    ))
}

/// Exact reduced rational `(num, den)` with `den > 0`.
fn rat(num: i128, den: i128) -> Option<(i128, i128)> {
    if den == 0 {
        return None;
    }
    let (mut num, mut den) = if den < 0 { (-num, -den) } else { (num, den) };
    let (mut lhs, mut rhs) = (num.abs(), den.abs());
    while rhs != 0 {
        (lhs, rhs) = (rhs, lhs % rhs);
    }
    if lhs > 1 {
        num /= lhs;
        den /= lhs;
    }
    Some((num, den))
}

fn eval_rat(graph: &Graph<Expr>, id: Id, x_val: i128) -> Option<(i128, i128)> {
    match graph.node(id) {
        Expr::Num(n) => Some((i128::from(*n), 1)),
        Expr::Var('x') => Some((x_val, 1)),
        Expr::Var(_) => None,
        Expr::Neg(x) => eval_rat(graph, *x, x_val).and_then(|(n, d)| rat(n.checked_neg()?, d)),
        Expr::Sum(ts) => ts.iter().try_fold((0_i128, 1_i128), |(an, ad), &t| {
            let (bn, bd) = eval_rat(graph, t, x_val)?;
            rat(
                an.checked_mul(bd)?.checked_add(bn.checked_mul(ad)?)?,
                ad.checked_mul(bd)?,
            )
        }),
        Expr::Mul(fs) => fs.iter().try_fold((1_i128, 1_i128), |(an, ad), &f| {
            let (bn, bd) = eval_rat(graph, f, x_val)?;
            rat(an.checked_mul(bn)?, ad.checked_mul(bd)?)
        }),
        Expr::Frac(n, d) => {
            let ((an, ad), (bn, bd)) = (eval_rat(graph, *n, x_val)?, eval_rat(graph, *d, x_val)?);
            rat(an.checked_mul(bd)?, ad.checked_mul(bn)?)
        }
    }
}

fn assert_algebraic_equivalence(eq: &Equation) {
    let sides = eq.sides();
    let lhs2 = eval_rat(eq.graph(), sides[0], 2).unwrap_or_else(|| panic!("undef at x=2: {}", show(eq)));
    let rhs2 = eval_rat(eq.graph(), sides[1], 2).unwrap_or_else(|| panic!("undef at x=2: {}", show(eq)));
    assert_eq!(lhs2, rhs2, "violated x=2 root in {}", show(eq));
    assert!(
        [-2, 1, 3]
            .into_iter()
            .any(|x| eval_rat(eq.graph(), sides[0], x) != eval_rat(eq.graph(), sides[1], x)),
        "degenerated into tautology: {}",
        show(eq)
    );
}

/// Real UI successors reachable from `eq` through `view`, `hit_test`, and compiled `DragSpec`s.
fn ui_successors(eq: &Equation, allow_neg_frac_factors: bool) -> Vec<Equation> {
    let v = view(eq);
    let mut out: HashMap<String, Equation> = HashMap::new();
    let mut sample = |owner: &str, moves: Vec<Equation>, merges: Vec<String>| {
        let spec = v.get(owner).and_then(|n| n.drag_spec(eq)).expect("DragSpec");
        let mut behavior = spec.compile(&DragContext::new(view, owner.to_owned().into(), eq.clone()));
        let mut count = 0usize;
        for pt in moves
            .iter()
            .filter_map(|c| view(c).world_position(owner))
            .chain(merges.iter().filter_map(|b| v.world_position(b)))
        {
            let frame = behavior(Pointer::from(pt.truncate()));
            let key = show(&frame.drop_state);
            if key != show(eq) {
                count += 1;
                out.entry(key).or_insert(frame.drop_state);
            }
        }
        assert!(count > 0, "draggable {owner} in {} has zero state-changing UI drags", show(eq));
    };

    for (side, &side_root) in eq.sides().iter().enumerate() {
        if !eq.is_zero(side) {
            for idx in 0..eq.terms(side).len() {
                let owner = eq.term_node_id(side, idx);
                let box_id = format!("box-{owner}");
                let pos = v.world_position(&box_id).expect("term box position");
                let hit = v.hit_test(Ray3d::new(Vec3::new(pos.x, pos.y, 10.0), Dir3::NEG_Z));
                assert!(hit.is_some(), "term box {box_id} unpickable in {}", show(eq));
                let merges = eq
                    .term_merges(side, idx)
                    .into_iter()
                    .map(|(at, _)| format!("box-{}", eq.term_node_id(side, at)))
                    .collect();
                sample(&owner, eq.term_moves(side, idx), merges);
            }
        }
        let is_neg_frac = matches!(
            eq.graph().node(side_root),
            Expr::Neg(inner) if matches!(eq.graph().node(*inner), Expr::Frac(..))
        );
        if eq.terms(side).len() == 1
            && !eq.factors(side).is_empty()
            && (allow_neg_frac_factors || !is_neg_frac)
        {
            for idx in 0..eq.factors(side).len() {
                let owner = eq.factor_node_id(side, idx);
                let box_id = format!("box-{owner}");
                let pos = v.world_position(&box_id).expect("factor box position");
                let hit = v.hit_test(Ray3d::new(Vec3::new(pos.x, pos.y, 10.0), Dir3::NEG_Z));
                assert_eq!(
                    hit.as_ref().map(|h| h.id.as_ref()),
                    Some(box_id.as_str()),
                    "factor {box_id} occluded in {}",
                    show(eq)
                );
                let merges = eq
                    .factor_merges(side, idx)
                    .into_iter()
                    .map(|(at, _)| format!("box-{}", eq.factor_node_id(side, at)))
                    .collect();
                sample(&owner, eq.factor_moves(side, idx), merges);
            }
        }
    }
    out.into_values().collect()
}

type StateGraph = (HashMap<String, Equation>, Vec<String>);

fn explore_state_graph(
    start: Equation,
    max_states: usize,
    allow_neg_frac_factors: bool,
) -> StateGraph {
    let (mut states, mut rev, mut queue) = (
        HashMap::from([(show(&start), start.clone())]),
        HashMap::<String, Vec<String>>::new(),
        VecDeque::from([show(&start)]),
    );
    while let Some(key) = queue.pop_front() {
        let eq = states[&key].clone();
        assert_algebraic_equivalence(&eq);
        for next in ui_successors(&eq, allow_neg_frac_factors) {
            let nkey = show(&next);
            rev.entry(nkey.clone()).or_default().push(key.clone());
            if !states.contains_key(&nkey) && states.len() < max_states {
                states.insert(nkey.clone(), next);
                queue.push_back(nkey);
            }
        }
    }
    let mut can_solve: HashSet<String> = ["x=2", "2=x"]
        .into_iter()
        .filter(|g| states.contains_key(*g))
        .map(str::to_owned)
        .collect();
    let mut rqueue: VecDeque<String> = can_solve.iter().cloned().collect();
    while let Some(cur) = rqueue.pop_front() {
        if let Some(preds) = rev.get(&cur) {
            for pred in preds {
                if can_solve.insert(pred.clone()) {
                    rqueue.push_back(pred.clone());
                }
            }
        }
    }
    let softlocked = states
        .keys()
        .filter(|k| !can_solve.contains(*k))
        .cloned()
        .collect();
    (states, softlocked)
}

#[test]
fn exhaustive_reachable_state_graph_is_sound_and_has_zero_softlocks() {
    let (states, softlocked) = explore_state_graph(Equation::initial(), 4000, true);
    assert!(states.len() >= 100 && states.len() < 4000, "explored {}", states.len());
    assert!(
        softlocked.is_empty(),
        "softlocked states: {:?}",
        &softlocked[..softlocked.len().min(10)]
    );
    for expected in [
        "x=2",
        "-2=-x",
        "-8=-4x",
        "-(8/x)=-4",
        "x=(8-2x)/2",
        "2=(8-2x)/x",
        "-((8-2x)/x)=-2",
    ] {
        assert!(states.contains_key(expected), "missing reachable state {expected}");
    }

    // Opposite sign-parity component (`-4x=-8` -> `2=x`, `-4=-(8/x)`).
    let mut g = Graph::new();
    let (four, eight, x) = (
        g.intern(Expr::Num(4)),
        g.intern(Expr::Num(8)),
        g.intern(Expr::Var('x')),
    );
    let mul_4x = g.intern(Expr::Mul(vec![four, x]));
    let neg_4x = g.intern(Expr::Neg(mul_4x));
    let neg_8 = g.intern(Expr::Neg(eight));
    let (neg_states, neg_softlocked) =
        explore_state_graph(Equation::from_graph(g, [neg_4x, neg_8]), 400, true);
    assert!(neg_softlocked.is_empty(), "softlocked negative states: {neg_softlocked:?}");
    for expected in ["2=x", "-4=-(8/x)"] {
        assert!(neg_states.contains_key(expected), "missing {expected}");
    }
}

#[test]
fn non_terminality_oracle_catches_softlock_mutant() {
    let mut eq = Equation::initial();
    for (side, idx, target, is_merge) in [
        (0, 1, "2x=12-2x-4", false),
        (1, 2, "2x=8-2x", true),
        (1, 1, "2x+2x=8", false),
        (0, 1, "4x=8", true),
        (1, 0, "4x-8=0", false),
        (0, 0, "-8=-4x", false),
    ] {
        let cands = if is_merge {
            merged(eq.term_merges(side, idx))
        } else {
            eq.term_moves(side, idx)
        };
        eq = pick(cands, target).settled();
    }
    let neg_frac = pick(eq.factor_moves(1, 1), "-(8/x)=-4").settled();
    let (mut seen, mut queue) = (HashSet::from([show(&neg_frac)]), VecDeque::from([neg_frac]));
    while let Some(cur) = queue.pop_front() {
        for side in 0..2 {
            for idx in 0..cur.terms(side).len() {
                for next in cur.term_moves(side, idx) {
                    let settled = next.settled();
                    if seen.insert(show(&settled)) && seen.len() < 120 {
                        queue.push_back(settled);
                    }
                }
            }
        }
    }
    assert!(!seen.contains("x=2") && !seen.contains("2=x"));
}

#[test]
fn algebra_invariants_compact_duplicates_far_drag_and_zero_guards() {
    let start = Equation::initial();
    assert_eq!(show(&start), "2x+4=12-2x");

    // Cancelling like terms leaves non-draggable bare `0`; reordered `x*2` combines with `2x`.
    let (l, r) = (start.terms(0), start.terms(1));
    let cancelled = pick(
        merged(
            start
                .with_side_expr(0, |g| g.intern(Expr::Sum(vec![l[0], r[1]])))
                .term_merges(0, 1),
        ),
        "0=12-2x",
    )
    .settled();
    assert!(view(&cancelled).get("box-zero-0").is_none());
    let reordered = start.with_side_expr(0, |g| {
        let (two, x) = (g.intern(Expr::Num(2)), g.intern(Expr::Var('x')));
        let x_two = g.intern(Expr::Mul(vec![x, two]));
        g.intern(Expr::Sum(vec![x_two, l[0]]))
    });
    assert_eq!(
        show(&pick(merged(reordered.term_merges(0, 0)), "4x=12-2x").settled()),
        "4x=12-2x"
    );

    // Graph::compact preserves all visual slot IDs.
    let across = pick(start.term_moves(0, 1), "2x=12-2x-4");
    let ids = |eq: &Equation| -> Vec<String> {
        (0..2)
            .flat_map(|s| (0..eq.terms(s).len()).map(move |i| (s, i)))
            .map(|(s, i)| eq.term_node_id(s, i))
            .collect()
    };
    let settled = across.settled();
    assert_eq!(ids(&across), ids(&settled));
    assert_eq!(settled.graph().len(), settled.graph().reachable(&settled.sides()));

    // Duplicate `2x` crossing onto `-2x` preserves dragged vs stationary slot IDs.
    let dup_id = start.term_node_id(0, 0);
    let stat_id = start.term_node_id(1, 1);
    let dups: Vec<Equation> = start
        .term_moves(0, 0)
        .into_iter()
        .filter(|e| show(e) == "4=12-2x-2x")
        .collect();
    assert_eq!(dups.len(), 2);
    assert_eq!(
        (dups[0].term_node_id(1, 1), dups[0].term_node_id(1, 2)),
        (dup_id.clone(), stat_id.clone())
    );
    assert_eq!(
        (dups[1].term_node_id(1, 1), dups[1].term_node_id(1, 2)),
        (stat_id, dup_id)
    );

    // Far drag floats with pointer and does not commit.
    let name = start.term_node_id(0, 1);
    let far = Vec2::new(0.0, -2.8);
    let frame = drag(&start, &name, start.term_spec(0, 1), far);
    assert_eq!(show(&frame.drop_state), show(&start));
    assert!(frame.view.world_position(&name).unwrap().truncate().distance(far) < 0.3);

    // Zero and sums never divide.
    let mut g = Graph::new();
    let (zero, x, two) = (
        g.intern(Expr::Num(0)),
        g.intern(Expr::Var('x')),
        g.intern(Expr::Num(2)),
    );
    let neg_two = g.intern(Expr::Neg(two));
    let sum = g.intern(Expr::Sum(vec![x, neg_two]));
    assert!(!can_divide_by(&g, zero) && !can_divide_by(&g, sum));
}

// ---------------------------------------------------------------------------------------------
// 60 Hz Headless ECS Frame-by-Frame Transition Oracle
// ---------------------------------------------------------------------------------------------

fn headless_app(eq: Equation) -> App {
    let mut app = App::new();
    app.add_plugins((AssetPlugin::default(), ScenePlugin))
        .init_resource::<Time>()
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<GradMeshMaterial>()
        .init_asset::<ColorMaterial>()
        .init_asset::<GradMeshMaterial2d>()
        .init_asset::<SdfMaterial2d>()
        .init_resource::<GradMeshMaterialPool>()
        .init_resource::<RenderConfig>()
        .add_plugins(DraggablePlugin::new(eq, view).with_rendering(Rendering::Flat))
        .add_systems(PostUpdate, sync_glyph_opacity);
    app.update();
    app
}

fn tick_60hz(app: &mut App) {
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs_f32(1.0 / 60.0));
    app.update();
}

fn assert_frame_clean(
    app: &mut App,
    label: &str,
    dragged: Option<(&str, bool)>,
    prev_drag_pos: &mut Option<Vec2>,
    prev_sdf: &mut HashMap<String, (SdfMaterial2d, f32, AssetId<SdfMaterial2d>)>,
) {
    let (view_snap, opacities, is_trans) = {
        let model = app.world().resource::<DragModel<Equation>>();
        let v = model.view().clone();
        let op: HashMap<String, f32> = v
            .effective_opacities()
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
        (v, op, model.is_transitioning())
    };
    let eq_pos = view_snap.world_position("equation/equals").expect("equals present");
    assert!(eq_pos.x.abs() < 1e-4, "{label}: `=` drifted to x={}", eq_pos.x);

    let mut opaque_glyphs = Vec::new();
    for (node, text, color) in app
        .world_mut()
        .query::<(&DragNode<Equation>, &Text2d, Option<&TextColor>)>()
        .iter(app.world())
    {
        let id = node.id();
        if view_snap.get(id).is_none() {
            continue;
        }
        let expected = opacities.get(id).copied().unwrap_or(1.0);
        let actual = color.map_or(1.0, |c| c.0.alpha());
        assert!((actual - expected).abs() < 1e-4, "{label}: {id} alpha {actual} != {expected}");
        if expected > 0.55
            && let Some(pos) = view_snap.world_position(id)
        {
            let size = Vec2::new(
                text.0.chars().count().max(1) as f32 * ADVANCE * 0.80,
                EM * 0.65,
            );
            opaque_glyphs.push((id.to_owned(), text.0.clone(), pos, size));
        }
    }
    for i in 0..opaque_glyphs.len() {
        for j in (i + 1)..opaque_glyphs.len() {
            let (ia, ta, pa, sa) = &opaque_glyphs[i];
            let (ib, tb, pb, sb) = &opaque_glyphs[j];
            if (dragged.is_some() || is_trans) && (pa.z - pb.z).abs() >= 0.08 {
                continue;
            }
            let ox = f32::midpoint(sa.x, sb.x) - (pa.x - pb.x).abs();
            let oy = f32::midpoint(sa.y, sb.y) - (pa.y - pb.y).abs();
            assert!(
                !(ox > 0.04 && oy > 0.04),
                "{label}: overlap {ia}({ta:?}) vs {ib}({tb:?})"
            );
        }
    }
    for node in view_snap.nodes() {
        if node.id.contains("/sign-") {
            let parent = node.parent.as_deref().expect("sign parent");
            let (sp, pp) = (
                view_snap.world_position(&node.id).unwrap(),
                view_snap.world_position(parent).unwrap(),
            );
            assert!(
                (sp.x - pp.x).abs() < 2.2 * EM && (sp.y - pp.y).abs() < 1.2 * EM,
                "{label}: detached {}",
                node.id
            );
        }
    }
    if let Some((drag_id, may_merge_away)) = dragged {
        if let Some(pos) = view_snap.world_position(drag_id).map(Vec3::truncate) {
            if let Some(prev) = *prev_drag_pos {
                assert!(
                    pos.distance(prev) < 0.45,
                    "{label}: {drag_id} jumped {:.3}",
                    pos.distance(prev)
                );
            }
            *prev_drag_pos = Some(pos);
        } else {
            assert!(may_merge_away, "{label}: dragged node {drag_id} vanished");
        }
    }
    for (node, mat) in app
        .world_mut()
        .query::<(&DragNode<Equation>, &MeshMaterial2d<SdfMaterial2d>)>()
        .iter(app.world())
    {
        let id = node.id();
        let Some(vn) = view_snap.get(id) else {
            continue;
        };
        if let bevy_composable_dragging::Geometry::Sdf(sdf) = &vn.geometry {
            let op = opacities.get(id).copied().unwrap_or(1.0);
            if let Some((ps, po, pid)) = prev_sdf.get(id)
                && ps.uniform == sdf.uniform
                && (po - op).abs() <= f32::EPSILON
            {
                assert_eq!(mat.0.id(), *pid, "{label}: spurious SDF churn on {id}");
            }
            prev_sdf.insert(id.to_owned(), (sdf.clone(), op, mat.0.id()));
        }
    }
}

fn drive_drag(
    app: &mut App,
    drag_id: &str,
    to: Vec2,
    may_merge_away: bool,
    expected: &str,
    label: &str,
) {
    let from = app
        .world()
        .resource::<DragModel<Equation>>()
        .view()
        .world_position(drag_id)
        .expect("start")
        .truncate();
    let mut prev_pos = None;
    let mut prev_sdf = HashMap::new();
    assert!(
        app.world_mut()
            .resource_mut::<DragModel<Equation>>()
            .begin_drag(drag_id, from.extend(0.0))
    );
    tick_60hz(app);
    assert_frame_clean(
        app,
        label,
        Some((drag_id, may_merge_away)),
        &mut prev_pos,
        &mut prev_sdf,
    );
    for step in 1..=28 {
        let t = step as f32 / 28.0;
        let pt = from.lerp(to, t * t * (3.0 - 2.0 * t));
        assert!(
            app.world_mut()
                .resource_mut::<DragModel<Equation>>()
                .update_drag(pt.extend(0.0))
        );
        tick_60hz(app);
        assert_frame_clean(
            app,
            &format!("{label}[drag {step}]"),
            Some((drag_id, may_merge_away)),
            &mut prev_pos,
            &mut prev_sdf,
        );
    }
    assert!(
        app.world_mut()
            .resource_mut::<DragModel<Equation>>()
            .commit_drag()
            .is_some()
    );
    for step in 0..=28 {
        tick_60hz(app);
        assert_frame_clean(
            app,
            &format!("{label}[settle {step}]"),
            None,
            &mut prev_pos,
            &mut prev_sdf,
        );
    }
    let model = app.world().resource::<DragModel<Equation>>();
    assert!(!model.is_transitioning());
    assert_eq!(show(model.state()), expected, "{label}: final state mismatch");
}

#[test]
fn sixty_hz_transition_oracle_covers_tour_duplicates_merges_and_neg_frac() {
    // 1. Full 5-step `solve_tour` sequence to `x=2`.
    let mut app = headless_app(Equation::initial());
    let tour_steps: &[(&str, &str, Vec2, bool, &str)] = &[
        ("term-4", "term-8", Vec2::X * 2.0 * EM, false, "2x=12-2x-4"),
        ("term-4", "term-6", Vec2::ZERO, true, "2x=8-2x"),
        ("term-8", "term-1", Vec2::NEG_X * 1.1 * EM, false, "2x+2x=8"),
        ("term-8", "term-1", Vec2::ZERO, true, "4x=8"),
        ("fac-2", "term-6", Vec2::NEG_Y * 0.8 * EM, false, "x=2"),
    ];
    for (idx, &(drag_id, anchor_id, offset, may_merge, expected)) in tour_steps.iter().enumerate() {
        let target = app
            .world()
            .resource::<DragModel<Equation>>()
            .view()
            .world_position(anchor_id)
            .unwrap()
            .truncate()
            + offset;
        drive_drag(&mut app, drag_id, target, may_merge, expected, &format!("tour_{idx}"));
    }
    let mut glyphs: Vec<String> = app
        .world_mut()
        .query::<(&DragNode<Equation>, &Text2d)>()
        .iter(app.world())
        .filter(|(n, _)| app.world().resource::<DragModel<Equation>>().view().get(n.id()).is_some())
        .map(|(_, t)| t.0.clone())
        .collect();
    glyphs.sort();
    assert_eq!(glyphs, vec!["2", "=", "x"]);

    // 2. Duplicate-term crossing (`2x` past `-2x` -> `4=12-2x-2x`).
    let mut dup_app = headless_app(Equation::initial());
    let past_neg_2x =
        view(&Equation::initial()).world_position("term-8").unwrap().truncate() + Vec2::X * 1.3 * EM;
    drive_drag(&mut dup_app, "term-1", past_neg_2x, false, "4=12-2x-2x", "dup_2x");

    // 3. Speculative `Neg(Frac)` forward (`-8=-4x -> -(8/x)=-4`), reverse (`-8=-4x`), and
    //    signed fraction settle (`-(8/4)=-x -> -2=-x`).
    let mut eq = Equation::initial();
    for (side, idx, target, is_merge) in [
        (0, 1, "2x=12-2x-4", false),
        (1, 2, "2x=8-2x", true),
        (1, 1, "2x+2x=8", false),
        (0, 1, "4x=8", true),
        (1, 0, "4x-8=0", false),
        (0, 0, "-8=-4x", false),
    ] {
        let cands = if is_merge {
            merged(eq.term_merges(side, idx))
        } else {
            eq.term_moves(side, idx)
        };
        eq = pick(cands, target).settled();
    }
    let mut neg_app = headless_app(eq.clone());
    let under_neg8 =
        view(&eq).world_position(&eq.term_node_id(0, 0)).unwrap().truncate() + Vec2::NEG_Y * 0.9 * EM;
    drive_drag(
        &mut neg_app,
        &eq.factor_node_id(1, 1),
        under_neg8,
        false,
        "-(8/x)=-4",
        "neg_frac_fwd",
    );

    let cur = neg_app.world().resource::<DragModel<Equation>>().state().clone();
    let right_neg4 =
        view(&cur).world_position(&cur.term_node_id(1, 0)).unwrap().truncate() + Vec2::X * 0.9 * EM;
    drive_drag(
        &mut neg_app,
        &cur.factor_node_id(0, 0),
        right_neg4,
        false,
        "-8=-4x",
        "neg_frac_rev",
    );

    let cur2 = neg_app.world().resource::<DragModel<Equation>>().state().clone();
    let under_neg8_b = view(&cur2)
        .world_position(&cur2.term_node_id(0, 0))
        .unwrap()
        .truncate()
        + Vec2::NEG_Y * 0.9 * EM;
    drive_drag(
        &mut neg_app,
        &cur2.factor_node_id(1, 0),
        under_neg8_b,
        false,
        "-2=-x",
        "neg_frac_settle",
    );

    // 4. Speculative `Neg(Frac(Sum, x))` reversal (`-((8-2x)/x)=-2 -> -8+2x=-2x`).
    let eq2 = pick(
        merged(
            pick(Equation::initial().term_moves(0, 1), "2x=12-2x-4")
                .settled()
                .term_merges(1, 2),
        ),
        "2x=8-2x",
    )
    .settled();
    let neg_sum = pick(
        pick(
            pick(eq2.factor_moves(0, 1), "2=(8-2x)/x")
                .settled()
                .term_moves(0, 0),
            "0=(8-2x)/x-2",
        )
        .settled()
        .term_moves(1, 0),
        "-((8-2x)/x)=-2",
    )
    .settled();
    let mut sum_app = headless_app(neg_sum.clone());
    let right_neg2 = view(&neg_sum)
        .world_position(&neg_sum.term_node_id(1, 0))
        .unwrap()
        .truncate()
        + Vec2::X * 0.9 * EM;
    drive_drag(
        &mut sum_app,
        &neg_sum.factor_node_id(0, 0),
        right_neg2,
        false,
        "-8+2x=-2x",
        "neg_frac_sum_rev",
    );
}

#[test]
fn solve_tour_reaches_x_equals_2_through_real_picking() {
    let mut mouse = common::mouse::Mouse::<Equation, common::SceneCamera>::new(|app| {
        app.add_plugins(DraggablePlugin::new(Equation::initial(), view).with_rendering(Rendering::Flat))
            .add_systems(Startup, |mut commands: Commands| {
                common::spawn_cameras_2d(&mut commands, VIEWPORT_HEIGHT);
            });
    });
    let steps: &[(&str, &str, Vec2, &str)] = &[
        ("term-4", "term-8", Vec2::X * 2.0 * EM, "2x=12-2x-4"),
        ("term-4", "term-6", Vec2::ZERO, "2x=8-2x"),
        ("term-8", "term-1", Vec2::NEG_X * 1.1 * EM, "2x+2x=8"),
        ("term-8", "term-1", Vec2::ZERO, "4x=8"),
        ("fac-2", "term-6", Vec2::NEG_Y * 0.8 * EM, "x=2"),
    ];
    for (idx, &(drag_id, anchor_id, offset, expected)) in steps.iter().enumerate() {
        let from = mouse.scene_position_of(drag_id);
        let target_world = mouse
            .app
            .world()
            .resource::<DragModel<Equation>>()
            .view()
            .world_position(anchor_id)
            .unwrap_or_else(|| panic!("step {idx}: missing anchor {anchor_id}"))
            + offset.extend(0.0);
        let to = mouse.scene_point(target_world);
        mouse.move_to(from + Vec2::X);
        mouse.move_to(from);
        let hovered = mouse.hovered();
        assert_eq!(
            hovered.first().map(String::as_str),
            Some(format!("box-{drag_id}").as_str()),
            "step {idx}: expected box-{drag_id} on top, got {hovered:?}"
        );
        mouse.press();
        for step in 1..=20 {
            let t = step as f32 / 20.0;
            mouse.move_to(from.lerp(to, t * t * (3.0 - 2.0 * t)));
        }
        // Hold past the 0.25s transition so merged-away child boxes retire mid-drag.
        for _ in 0..25 {
            mouse.app.update();
        }
        if idx == 1 {
            // Verify dragging back away after the child retired still un-merges cleanly,
            // then re-enter the merge target before releasing.
            for step in 1..=10 {
                mouse.move_to(to.lerp(from, step as f32 / 10.0));
            }
            assert_eq!(
                show(
                    mouse
                        .app
                        .world()
                        .resource::<DragModel<Equation>>()
                        .preview_drop_state()
                        .unwrap_or_else(|| mouse.state())
                ),
                "2x=12-2x-4",
                "dragging back after child retirement must un-merge"
            );
            for step in 1..=10 {
                mouse.move_to(from.lerp(to, step as f32 / 10.0));
            }
            for _ in 0..25 {
                mouse.app.update();
            }
        }
        mouse.release();
        mouse.settle();
        assert_eq!(
            show(mouse.state()),
            expected,
            "step {idx} ({drag_id} -> {anchor_id}): hovered={hovered:?}"
        );
    }
}
