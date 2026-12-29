//! Equation state, stable per-term/per-part visual slot identities, algebraic drag moves and
//! merges, and declarative [`DragSpec`] builders.

use bevy_composable_dragging::DragSpec;
use bevy_composable_dragging::graph::{Graph, Id};
use bevy_composable_dragging::ops::{closest, drop_target, state};
use std::collections::HashSet;

use crate::algebra::{
    Expr, can_divide_by, combined, evaluate, from_coefficient, maybe_neg, negate, normalize,
    split_neg,
};

/// World-space distance beyond which a drag floats back to the starting equation instead of
/// snapping to a candidate move.
const FAR: f32 = 2.2;

/// Stable visual identity for one top-level term (`term-{tag}`) and its immediate movable parts
/// (`fac-{part_tag}`), decoupled from `Graph::compact` arena numbering.
#[derive(Clone, Debug)]
struct Slot {
    tag: u32,
    parts: Vec<u32>,
}

impl Slot {
    fn part_count(graph: &Graph<Expr>, term: Id) -> usize {
        match graph.node(split_neg(graph, term).1) {
            Expr::Mul(factors) => factors.len(),
            Expr::Num(_) | Expr::Var(_) | Expr::Frac(_, _) => 1,
            Expr::Sum(_) | Expr::Neg(_) => 0,
        }
    }

    fn alloc(graph: &Graph<Expr>, term: Id, next: &mut u32) -> Self {
        let mut take = || {
            let tag = *next;
            *next += 1;
            tag
        };
        let tag = take();
        let parts = (0..Self::part_count(graph, term)).map(|_| take()).collect();
        Self { tag, parts }
    }

    fn reconcile(
        &mut self,
        graph: &Graph<Expr>,
        term: Id,
        used: &mut HashSet<u32>,
        next: &mut u32,
    ) {
        let mut take = |cand: Option<u32>| {
            if let Some(tag) = cand.filter(|t| *t > 0 && used.insert(*t)) {
                return tag;
            }
            loop {
                let tag = *next;
                *next += 1;
                if used.insert(tag) {
                    return tag;
                }
            }
        };
        self.tag = take(Some(self.tag));
        let count = Self::part_count(graph, term);
        let old = std::mem::take(&mut self.parts);
        let mut iter = old.into_iter();
        self.parts = (0..count).map(|_| take(iter.next())).collect();
    }
}

/// An equation `sides[0] = sides[1]` backed by a shared expression graph and stable visual slot
/// identities for smooth drag transitions.
#[derive(Clone, Debug)]
pub(crate) struct Equation {
    graph: Graph<Expr>,
    sides: [Id; 2],
    slots: [Vec<Slot>; 2],
    next_tag: u32,
}

impl Equation {
    /// Builds the starting equation `2x + 4 = 12 - 2x`.
    pub(crate) fn initial() -> Self {
        let mut graph = Graph::new();
        let (two, four, twelve, x) = (
            graph.intern(Expr::Num(2)),
            graph.intern(Expr::Num(4)),
            graph.intern(Expr::Num(12)),
            graph.intern(Expr::Var('x')),
        );
        let two_x = graph.intern(Expr::Mul(vec![two, x]));
        let neg_two_x = graph.intern(Expr::Neg(two_x));
        let left = graph.intern(Expr::Sum(vec![two_x, four]));
        let right = graph.intern(Expr::Sum(vec![twelve, neg_two_x]));
        Self::from_graph(graph, [left, right])
    }

    /// Normalizes both sides and allocates fresh unique visual slot tags for every term and part.
    pub(crate) fn from_graph(mut graph: Graph<Expr>, mut sides: [Id; 2]) -> Self {
        for side in &mut sides {
            *side = graph.rewrite(*side, &mut normalize);
        }
        let mut next_tag = 1_u32;
        let mut eq = Self {
            graph,
            sides,
            slots: [Vec::new(), Vec::new()],
            next_tag: 1,
        };
        for side in 0..2 {
            eq.slots[side] = eq
                .terms(side)
                .into_iter()
                .map(|term| Slot::alloc(&eq.graph, term, &mut next_tag))
                .collect();
        }
        eq.next_tag = next_tag;
        eq
    }

    #[cfg(test)]
    pub(crate) fn graph(&self) -> &Graph<Expr> {
        &self.graph
    }

    pub(crate) fn expr(&self, id: Id) -> &Expr {
        self.graph.node(id)
    }

    pub(crate) fn unwrap_neg(&self, id: Id) -> Id {
        split_neg(&self.graph, id).1
    }

    #[cfg(test)]
    pub(crate) fn sides(&self) -> [Id; 2] {
        self.sides
    }

    pub(crate) fn terms(&self, side: usize) -> Vec<Id> {
        match self.graph.node(self.sides[side]) {
            Expr::Sum(terms) => terms.clone(),
            _ => vec![self.sides[side]],
        }
    }

    pub(crate) fn is_zero(&self, side: usize) -> bool {
        *self.graph.node(self.sides[side]) == Expr::Num(0)
    }

    pub(crate) fn factors(&self, side: usize) -> Vec<Id> {
        match self.graph.node(split_neg(&self.graph, self.sides[side]).1) {
            Expr::Mul(factors) => factors.clone(),
            Expr::Frac(_, divisor) => vec![*divisor],
            _ => vec![],
        }
    }

    pub(crate) fn slot_tag(&self, side: usize, index: usize) -> u32 {
        self.slots[side][index].tag
    }

    pub(crate) fn slot_parts(&self, side: usize, index: usize) -> &[u32] {
        &self.slots[side][index].parts
    }

    pub(crate) fn term_spec(&self, side: usize, index: usize) -> DragSpec<Self> {
        let merges = self
            .term_merges(side, index)
            .into_iter()
            .map(|(at, merged)| (self.term_node_id(side, at), merged))
            .collect();
        self.part_spec(self.term_moves(side, index), merges)
    }

    pub(crate) fn factor_spec(&self, side: usize, index: usize) -> DragSpec<Self> {
        let merges = self
            .factor_merges(side, index)
            .into_iter()
            .map(|(at, merged)| (self.factor_node_id(side, at), merged))
            .collect();
        self.part_spec(self.factor_moves(side, index), merges)
    }

    #[cfg(test)]
    pub(crate) fn canonical_key(&self) -> String {
        use crate::algebra::expr_text;
        format!(
            "{}={}",
            expr_text(&self.graph, self.sides[0]),
            expr_text(&self.graph, self.sides[1])
        )
    }

    #[cfg(test)]
    pub(crate) fn with_side_expr(
        &self,
        side: usize,
        build: impl FnOnce(&mut Graph<Expr>) -> Id,
    ) -> Self {
        self.edited(|next| {
            next.sides[side] = build(&mut next.graph);
        })
    }

    pub(crate) fn term_node_id(&self, side: usize, index: usize) -> String {
        format!("term-{}", self.slots[side][index].tag)
    }

    pub(crate) fn factor_node_id(&self, side: usize, index: usize) -> String {
        format!("fac-{}", self.slots[side][0].parts[index])
    }

    pub(crate) fn settled(&self) -> Self {
        let mut next = self.clone();
        for side in &mut next.sides {
            *side = next.graph.rewrite(*side, &mut evaluate);
            *side = next.graph.rewrite(*side, &mut normalize);
        }
        let (graph, roots) = next.graph.compact(&next.sides);
        next.graph = graph;
        next.sides = [roots[0], roots[1]];
        next.reconcile_slots();
        next
    }

    pub(crate) fn term_moves(&self, side: usize, index: usize) -> Vec<Self> {
        if self.is_zero(side) {
            return vec![];
        }
        let (terms, other) = (self.terms(side), 1 - side);
        let (term, rest) = (terms[index], without(&terms, index));
        let (slot, rest_slots) = (
            self.slots[side][index].clone(),
            without(&self.slots[side], index),
        );
        let there = if self.is_zero(other) {
            vec![]
        } else {
            self.terms(other)
        };
        let there_slots = if self.is_zero(other) {
            vec![]
        } else {
            self.slots[other].clone()
        };

        let reordered = (0..=rest.len()).map(|at| {
            self.edited(|next| {
                next.sides[side] = next.graph.intern(Expr::Sum(inserted(&rest, at, term)));
                next.slots[side] = inserted(&rest_slots, at, slot.clone());
            })
        });
        let across = (0..=there.len()).map(|at| {
            self.edited(|next| {
                let flipped = negate(&mut next.graph, term);
                next.sides[side] = next.graph.intern(Expr::Sum(rest.clone()));
                next.slots[side].clone_from(&rest_slots);
                next.sides[other] = next.graph.intern(Expr::Sum(inserted(&there, at, flipped)));
                next.slots[other] = inserted(&there_slots, at, slot.clone());
            })
        });
        reordered.chain(across).collect()
    }

    pub(crate) fn term_merges(&self, side: usize, index: usize) -> Vec<(usize, Self)> {
        if self.is_zero(side) {
            return vec![];
        }
        let terms = self.terms(side);
        (0..terms.len())
            .filter(|&at| at != index)
            .filter_map(|at| {
                let (number, rest) = combined(&self.graph, terms[index], terms[at])?;
                let merged = self.edited(|next| {
                    let mut kept = terms.clone();
                    let mut kept_slots = next.slots[side].clone();
                    let drop_at = if let Some(sum) = from_coefficient(&mut next.graph, number, rest)
                    {
                        kept[at] = sum;
                        index
                    } else {
                        kept.remove(at);
                        kept_slots.remove(at);
                        if at < index { index - 1 } else { index }
                    };
                    kept.remove(drop_at);
                    kept_slots.remove(drop_at);
                    next.sides[side] = next.graph.intern(Expr::Sum(kept));
                    next.slots[side] = kept_slots;
                });
                Some((at, merged))
            })
            .collect()
    }

    pub(crate) fn factor_moves(&self, side: usize, index: usize) -> Vec<Self> {
        let (is_neg, inner) = split_neg(&self.graph, self.sides[side]);
        let other = 1 - side;
        let parts = &self.slots[side][0].parts;
        match self.graph.node(inner).clone() {
            Expr::Mul(factors) => {
                self.mul_factor_moves(side, other, is_neg, &factors, parts, index)
            }
            Expr::Frac(numerator, divisor) => {
                vec![
                    self.clone(),
                    self.frac_divisor_move(side, other, is_neg, numerator, divisor, parts[0]),
                ]
            }
            _ => vec![],
        }
    }

    pub(crate) fn factor_merges(&self, side: usize, index: usize) -> Vec<(usize, Self)> {
        let (is_neg, inner) = split_neg(&self.graph, self.sides[side]);
        let Expr::Mul(factors) = self.graph.node(inner).clone() else {
            return vec![];
        };
        let Expr::Num(lhs_val) = *self.graph.node(factors[index]) else {
            return vec![];
        };
        let parts = &self.slots[side][0].parts;
        (0..factors.len())
            .filter(|&at| at != index)
            .filter_map(|at| {
                let Expr::Num(rhs_val) = *self.graph.node(factors[at]) else {
                    return None;
                };
                let prod = lhs_val.checked_mul(rhs_val)?;
                let merged = self.edited(|next| {
                    let mut kept = factors.clone();
                    kept[at] = next.graph.intern(Expr::Num(prod));
                    let mul = next.graph.intern(Expr::Mul(without(&kept, index)));
                    next.sides[side] = maybe_neg(&mut next.graph, is_neg, mul);
                    next.slots[side][0].parts = without(parts, index);
                });
                Some((at, merged))
            })
            .collect()
    }

    // -----------------------------------------------------------------------------------------
    // Internal edit & move helpers
    // -----------------------------------------------------------------------------------------

    fn reconcile_slots(&mut self) {
        let mut used = HashSet::new();
        for side in 0..2 {
            let terms = self.terms(side);
            let mut iter = std::mem::take(&mut self.slots[side]).into_iter();
            self.slots[side] = terms
                .into_iter()
                .map(|term| {
                    let mut slot = iter.next().unwrap_or(Slot {
                        tag: 0,
                        parts: Vec::new(),
                    });
                    slot.reconcile(&self.graph, term, &mut used, &mut self.next_tag);
                    slot
                })
                .collect();
        }
    }

    fn edited(&self, change: impl FnOnce(&mut Self)) -> Self {
        let mut next = self.clone();
        change(&mut next);
        for side in &mut next.sides {
            *side = next.graph.rewrite(*side, &mut normalize);
        }
        next.reconcile_slots();
        next
    }

    fn mul_factor_moves(
        &self,
        side: usize,
        other: usize,
        is_neg: bool,
        factors: &[Id],
        parts: &[u32],
        index: usize,
    ) -> Vec<Self> {
        let (factor, rest) = (factors[index], without(factors, index));
        let (ftag, rest_tags) = (parts[index], without(parts, index));
        let reordered = (0..=rest.len()).map(|at| {
            self.edited(|next| {
                let prod = next.graph.intern(Expr::Mul(inserted(&rest, at, factor)));
                next.sides[side] = maybe_neg(&mut next.graph, is_neg, prod);
                next.slots[side][0].parts = inserted(&rest_tags, at, ftag);
            })
        });
        let across = (can_divide_by(&self.graph, factor) && !self.is_zero(other)).then(|| {
            self.edited(|next| {
                let rem = next.graph.intern(Expr::Mul(rest.clone()));
                next.sides[side] = maybe_neg(&mut next.graph, is_neg, rem);
                next.slots[side][0].parts.clone_from(&rest_tags);
                let other_raw = next.sides[other];
                next.sides[other] = next.graph.intern(Expr::Frac(other_raw, factor));
                if next.slots[other].len() == 1 {
                    next.slots[other][0].parts = vec![ftag];
                } else {
                    next.slots[other] = vec![Slot {
                        tag: 0,
                        parts: vec![ftag],
                    }];
                }
            })
        });
        reordered.chain(across).collect()
    }

    fn frac_divisor_move(
        &self,
        side: usize,
        other: usize,
        is_neg: bool,
        numerator: Id,
        divisor: Id,
        ftag: u32,
    ) -> Self {
        self.edited(|next| {
            let divisor_is_num = matches!(next.graph.node(divisor), Expr::Num(_));
            next.sides[side] = maybe_neg(&mut next.graph, is_neg, numerator);
            if matches!(next.graph.node(next.sides[side]), Expr::Sum(_)) {
                next.slots[side].clear();
            } else {
                next.slots[side][0].parts.clear();
            }
            let other_raw = next.sides[other];
            let prod = if divisor_is_num {
                vec![divisor, other_raw]
            } else {
                vec![other_raw, divisor]
            };
            next.sides[other] = next.graph.intern(Expr::Mul(prod));
            let single_non_frac = next.slots[other].len() == 1
                && !matches!(
                    next.graph.node(split_neg(&next.graph, other_raw).1),
                    Expr::Frac(_, _)
                );
            if single_non_frac {
                let other_parts = &mut next.slots[other][0].parts;
                if divisor_is_num {
                    other_parts.insert(0, ftag);
                } else {
                    other_parts.push(ftag);
                }
            } else {
                let parts = if divisor_is_num {
                    vec![ftag, 0]
                } else {
                    vec![0, ftag]
                };
                next.slots[other] = vec![Slot { tag: 0, parts }];
            }
        })
    }

    fn part_spec(&self, moves: Vec<Self>, merges: Vec<(String, Self)>) -> DragSpec<Self> {
        // Merges precede moves so a bullseye drop on a like term combines instead of reordering.
        let targets = merges
            .into_iter()
            .map(|(on, merged)| drop_target(format!("box-{on}"), merged))
            .chain(moves.into_iter().map(state));
        closest(targets)
            .when_far(state(self.clone()), FAR)
            .with_floating()
            .on_drop_with(Self::settled)
    }
}

fn without<T: Clone>(items: &[T], at: usize) -> Vec<T> {
    let mut copy = items.to_vec();
    copy.remove(at);
    copy
}

fn inserted<T: Clone>(items: &[T], at: usize, item: T) -> Vec<T> {
    let mut copy = items.to_vec();
    copy.insert(at, item);
    copy
}
