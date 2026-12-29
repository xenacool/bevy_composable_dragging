//! Pure expression AST, canonical normalization, arithmetic evaluation, and signed-coefficient
//! helpers for `graspable_math`.

use bevy_composable_dragging::graph::{Graph, Id, Node};

/// One node in the shared expression graph.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Expr {
    Num(i64),
    Var(char),
    Neg(Id),
    Sum(Vec<Id>),
    Mul(Vec<Id>),
    Frac(Id, Id),
}

impl Node for Expr {
    fn children(&self) -> Vec<Id> {
        match self {
            Self::Num(_) | Self::Var(_) => vec![],
            Self::Neg(x) => vec![*x],
            Self::Sum(parts) | Self::Mul(parts) => parts.clone(),
            Self::Frac(num, den) => vec![*num, *den],
        }
    }

    fn with_children(&self, children: &[Id]) -> Self {
        match self {
            Self::Num(_) | Self::Var(_) => self.clone(),
            Self::Neg(_) => Self::Neg(children[0]),
            Self::Sum(_) => Self::Sum(children.to_vec()),
            Self::Mul(_) => Self::Mul(children.to_vec()),
            Self::Frac(..) => Self::Frac(children[0], children[1]),
        }
    }
}

/// Splits an optional outer [`Expr::Neg`] wrapper into `(is_negated, inner_id)`.
pub(crate) fn split_neg(graph: &Graph<Expr>, id: Id) -> (bool, Id) {
    match *graph.node(id) {
        Expr::Neg(inner) => (true, inner),
        _ => (false, id),
    }
}

/// Negates `term` and normalizes the result (cancelling double negation and distributing across
/// sums).
pub(crate) fn negate(graph: &mut Graph<Expr>, term: Id) -> Id {
    let neg = normalize(graph, Expr::Neg(term));
    graph.intern(neg)
}

/// Applies [`negate`] when `is_neg` is true, otherwise returns `id` unchanged.
pub(crate) fn maybe_neg(graph: &mut Graph<Expr>, is_neg: bool, id: Id) -> Id {
    if is_neg { negate(graph, id) } else { id }
}

/// Returns true when adjacent factors in a product need an explicit multiplication dot (`2 * 3`,
/// `x * 2`, or `x * x`), as opposed to juxtaposition (`2x`).
pub(crate) fn needs_mul_dot(prev: &Expr, next: &Expr) -> bool {
    matches!(next, Expr::Num(_)) || (matches!(prev, Expr::Var(_)) && matches!(next, Expr::Var(_)))
}

/// Returns true when `id` is permitted as a divisor when dragging a factor across `=`.
///
/// Zero and compound sums are excluded; non-zero numbers, variables, and products/fractions of
/// valid divisors are permitted.
pub(crate) fn can_divide_by(graph: &Graph<Expr>, id: Id) -> bool {
    match graph.node(id) {
        Expr::Num(n) => *n != 0,
        Expr::Var(_) => true,
        Expr::Neg(inner) => can_divide_by(graph, *inner),
        Expr::Mul(factors) => !factors.is_empty() && factors.iter().all(|&f| can_divide_by(graph, f)),
        Expr::Frac(num, den) => can_divide_by(graph, *num) && can_divide_by(graph, *den),
        Expr::Sum(_) => false,
    }
}

/// Bottom-up canonicalization pass: keeps numeric literals non-negative (moving signs to outer
/// `Expr::Neg`), flattens nested sums/products/fractions, and eliminates identity elements (`0` in
/// sums, `1` in products/denominators).
pub(crate) fn normalize(graph: &mut Graph<Expr>, node: Expr) -> Expr {
    match node {
        Expr::Num(n) if n < 0 => normalize_negative_num(graph, n),
        Expr::Neg(id) => normalize_neg(graph, id),
        Expr::Sum(terms) => normalize_sum(graph, terms),
        Expr::Mul(factors) => normalize_mul(graph, factors),
        Expr::Frac(num, den) => normalize_frac(graph, num, den),
        other => other,
    }
}

/// Settle-time evaluation pass: multiplies adjacent numeric factors and reduces rational or
/// common-factor fractions using checked `i64` arithmetic.
pub(crate) fn evaluate(graph: &mut Graph<Expr>, node: Expr) -> Expr {
    match node {
        Expr::Mul(factors) => eval_mul(graph, factors),
        Expr::Frac(num, den) => eval_frac(graph, num, den),
        other => other,
    }
}

/// Attempts to combine two like terms (matching non-numeric factor multisets) into a signed
/// coefficient and remaining factors.
pub(crate) fn combined(graph: &Graph<Expr>, first: Id, second: Id) -> Option<(i64, Vec<Id>)> {
    let (coeff_a, rest_a) = coefficient(graph, first)?;
    let (coeff_b, rest_b) = coefficient(graph, second)?;
    (rest_a == rest_b).then(|| coeff_a.checked_add(coeff_b).map(|sum| (sum, rest_a)))?
}

/// Rebuilds a normalized term from a signed coefficient and remaining factors, returning `None`
/// when `number == 0` (the terms cancel completely).
pub(crate) fn from_coefficient(graph: &mut Graph<Expr>, number: i64, mut rest: Vec<Id>) -> Option<Id> {
    if number == 0 {
        return None;
    }
    let abs = number.checked_abs()?;
    if rest.is_empty() || abs != 1 {
        rest.insert(0, graph.intern(Expr::Num(abs)));
    }
    let pos = normalize(graph, Expr::Mul(rest));
    let id = graph.intern(pos);
    Some(maybe_neg(graph, number < 0, id))
}

#[cfg(test)]
pub(crate) fn expr_text(graph: &Graph<Expr>, id: Id) -> String {
    match graph.node(id) {
        Expr::Num(n) => n.to_string(),
        Expr::Var(c) => c.to_string(),
        Expr::Neg(x) => match graph.node(*x) {
            Expr::Sum(_) | Expr::Frac(_, _) => format!("-({})", expr_text(graph, *x)),
            _ => format!("-{}", expr_text(graph, *x)),
        },
        Expr::Sum(terms) => format_sum(graph, terms),
        Expr::Mul(factors) => format_mul(graph, factors),
        Expr::Frac(num, den) => {
            let fmt = |part: Id| {
                let text = expr_text(graph, part);
                if matches!(graph.node(part), Expr::Sum(_) | Expr::Frac(_, _)) {
                    format!("({text})")
                } else {
                    text
                }
            };
            format!("{}/{}", fmt(*num), fmt(*den))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------------------------

fn gcd(lhs: i64, rhs: i64) -> i64 {
    let (mut cur, mut rem) = (lhs.unsigned_abs(), rhs.unsigned_abs());
    while rem != 0 {
        (cur, rem) = (rem, cur % rem);
    }
    i64::try_from(cur).unwrap_or(1).max(1)
}

fn normalize_negative_num(graph: &mut Graph<Expr>, n: i64) -> Expr {
    let Some(pos) = n.checked_neg() else {
        return Expr::Num(n);
    };
    let inner = graph.intern(Expr::Num(pos));
    Expr::Neg(inner)
}

fn normalize_neg(graph: &mut Graph<Expr>, id: Id) -> Expr {
    match graph.node(id).clone() {
        Expr::Num(0) => Expr::Num(0),
        Expr::Num(n) if n < 0 => n.checked_neg().map_or(Expr::Neg(id), Expr::Num),
        Expr::Neg(x) => graph.node(x).clone(),
        Expr::Sum(terms) => {
            let flipped = terms.into_iter().map(|t| negate(graph, t)).collect();
            normalize(graph, Expr::Sum(flipped))
        }
        _ => Expr::Neg(id),
    }
}

fn normalize_sum(graph: &Graph<Expr>, terms: Vec<Id>) -> Expr {
    let mut flat = Vec::with_capacity(terms.len());
    for id in terms {
        match graph.node(id).clone() {
            Expr::Num(0) => {}
            Expr::Sum(inner) => flat.extend(inner),
            _ => flat.push(id),
        }
    }
    match flat.as_slice() {
        [] => Expr::Num(0),
        [only] => graph.node(*only).clone(),
        _ => Expr::Sum(flat),
    }
}

fn normalize_mul(graph: &mut Graph<Expr>, factors: Vec<Id>) -> Expr {
    let (mut flat, mut is_neg, mut denoms) = (Vec::with_capacity(factors.len()), false, vec![]);
    let mut stack: Vec<Id> = factors.into_iter().rev().collect();
    while let Some(id) = stack.pop() {
        match graph.node(id).clone() {
            Expr::Num(0) => return Expr::Num(0),
            Expr::Num(1) => {}
            Expr::Num(n) if n < 0 => {
                is_neg = !is_neg;
                let pos = n.checked_neg().unwrap_or(i64::MAX);
                if pos != 1 {
                    flat.push(graph.intern(Expr::Num(pos)));
                }
            }
            Expr::Neg(inner) => {
                is_neg = !is_neg;
                stack.push(inner);
            }
            Expr::Mul(inner) => stack.extend(inner.into_iter().rev()),
            Expr::Frac(num, den) => {
                denoms.push(den);
                stack.push(num);
            }
            _ => flat.push(id),
        }
    }
    let pos_expr = match flat.as_slice() {
        [] => Expr::Num(1),
        [only] => graph.node(*only).clone(),
        _ => Expr::Mul(flat),
    };
    let pos_id = graph.intern(pos_expr);
    let combined_id = if denoms.is_empty() {
        pos_id
    } else {
        let den_expr = normalize(graph, Expr::Mul(denoms));
        let den_id = graph.intern(den_expr);
        let frac_expr = normalize(graph, Expr::Frac(pos_id, den_id));
        graph.intern(frac_expr)
    };
    if is_neg {
        normalize(graph, Expr::Neg(combined_id))
    } else {
        graph.node(combined_id).clone()
    }
}

fn normalize_frac(graph: &mut Graph<Expr>, num: Id, den: Id) -> Expr {
    if *graph.node(num) == Expr::Num(0) {
        return Expr::Num(0);
    }
    if *graph.node(den) == Expr::Num(1) {
        return graph.node(num).clone();
    }
    let (num_neg, pos_num) = split_neg(graph, num);
    let (den_neg, pos_den) = split_neg(graph, den);
    if num_neg || den_neg {
        let base = normalize(graph, Expr::Frac(pos_num, pos_den));
        let base_id = graph.intern(base);
        return if num_neg ^ den_neg {
            normalize(graph, Expr::Neg(base_id))
        } else {
            graph.node(base_id).clone()
        };
    }
    match (graph.node(num).clone(), graph.node(den).clone()) {
        (Expr::Frac(inner_num, inner_den), _) => {
            let prod = normalize(graph, Expr::Mul(vec![inner_den, den]));
            let prod_id = graph.intern(prod);
            normalize(graph, Expr::Frac(inner_num, prod_id))
        }
        (_, Expr::Frac(inner_num, inner_den)) => {
            let prod = normalize(graph, Expr::Mul(vec![num, inner_den]));
            let prod_id = graph.intern(prod);
            normalize(graph, Expr::Frac(prod_id, inner_num))
        }
        _ => Expr::Frac(num, den),
    }
}

fn eval_mul(graph: &mut Graph<Expr>, factors: Vec<Id>) -> Expr {
    let (mut product, mut num_count, mut rest) = (1_i64, 0_usize, Vec::new());
    for &factor in &factors {
        if let Expr::Num(val) = *graph.node(factor) {
            let Some(next) = product.checked_mul(val) else {
                return Expr::Mul(factors);
            };
            product = next;
            num_count += 1;
        } else {
            rest.push(factor);
        }
    }
    if num_count > 1 {
        if product == 0 {
            return Expr::Num(0);
        }
        if product != 1 || rest.is_empty() {
            rest.insert(0, graph.intern(Expr::Num(product)));
        }
        return normalize(graph, Expr::Mul(rest));
    }
    Expr::Mul(factors)
}

fn eval_frac(graph: &mut Graph<Expr>, num: Id, den: Id) -> Expr {
    if num == den && can_divide_by(graph, den) {
        return Expr::Num(1);
    }
    match (graph.node(num).clone(), graph.node(den).clone()) {
        (Expr::Num(num_val), Expr::Num(den_val)) if den_val > 0 => {
            if num_val % den_val == 0 {
                Expr::Num(num_val / den_val)
            } else {
                let div = gcd(num_val, den_val);
                if div > 1 {
                    let reduced_num = graph.intern(Expr::Num(num_val / div));
                    let reduced_den = graph.intern(Expr::Num(den_val / div));
                    normalize(graph, Expr::Frac(reduced_num, reduced_den))
                } else {
                    Expr::Frac(num, den)
                }
            }
        }
        (Expr::Mul(factors), _) if can_divide_by(graph, den) => {
            if let Some(pos) = factors.iter().position(|&factor| factor == den) {
                let mut rest = factors;
                rest.remove(pos);
                return normalize(graph, Expr::Mul(rest));
            }
            if let Expr::Num(den_val) = *graph.node(den)
                && den_val > 0
            {
                for (pos, &factor) in factors.iter().enumerate() {
                    if let Expr::Num(num_val) = *graph.node(factor) {
                        let div = gcd(num_val, den_val);
                        if div > 1 {
                            let mut updated = factors.clone();
                            updated[pos] = graph.intern(Expr::Num(num_val / div));
                            let num_expr = normalize(graph, Expr::Mul(updated));
                            let num_id = graph.intern(num_expr);
                            let den_id = graph.intern(Expr::Num(den_val / div));
                            return normalize(graph, Expr::Frac(num_id, den_id));
                        }
                    }
                }
            }
            Expr::Frac(num, den)
        }
        _ => Expr::Frac(num, den),
    }
}

fn coefficient(graph: &Graph<Expr>, term: Id) -> Option<(i64, Vec<Id>)> {
    match graph.node(term) {
        Expr::Neg(x) => {
            let (coeff, rest) = coefficient(graph, *x)?;
            Some((coeff.checked_neg()?, rest))
        }
        Expr::Num(n) => Some((*n, vec![])),
        Expr::Mul(factors) => {
            let (mut coeff, mut rest) = (1_i64, Vec::new());
            for &factor in factors {
                match graph.node(factor) {
                    Expr::Num(n) => coeff = coeff.checked_mul(*n)?,
                    _ => rest.push(factor),
                }
            }
            rest.sort_by_key(|&id| id.raw());
            Some((coeff, rest))
        }
        _ => Some((1, vec![term])),
    }
}

#[cfg(test)]
fn format_sum(graph: &Graph<Expr>, terms: &[Id]) -> String {
    let mut out = String::new();
    for (idx, &term) in terms.iter().enumerate() {
        if idx == 0 {
            out.push_str(&expr_text(graph, term));
        } else if let Expr::Neg(inner) = *graph.node(term) {
            out.push('-');
            let text = expr_text(graph, inner);
            if matches!(graph.node(inner), Expr::Sum(_) | Expr::Frac(_, _)) {
                out.push('(');
                out.push_str(&text);
                out.push(')');
            } else {
                out.push_str(&text);
            }
        } else {
            out.push('+');
            out.push_str(&expr_text(graph, term));
        }
    }
    out
}

#[cfg(test)]
fn format_mul(graph: &Graph<Expr>, factors: &[Id]) -> String {
    let mut out = String::new();
    for (idx, &factor) in factors.iter().enumerate() {
        if idx > 0 && needs_mul_dot(graph.node(factors[idx - 1]), graph.node(factor)) {
            out.push('*');
        }
        let text = expr_text(graph, factor);
        if matches!(graph.node(factor), Expr::Sum(_) | Expr::Neg(_)) {
            out.push('(');
            out.push_str(&text);
            out.push(')');
        } else {
            out.push_str(&text);
        }
    }
    out
}
