//! Typography metrics, equation measurement, and 2D view construction (`SdfMaterial2d` pills and
//! `Text2d` glyphs) for `graspable_math`.

use bevy::prelude::*;
use bevy::text::FontSize;
use bevy_composable_dragging::graph::Id;
use bevy_composable_dragging::{DragSpec, NodeId, SdfMaterial2d, View, ViewNode};
use std::collections::HashMap;

use crate::algebra::{Expr, needs_mul_dot};
use crate::equation::Equation;

pub(crate) const EM: f32 = 0.78;
pub(crate) const ADVANCE: f32 = 0.54 * EM;
pub(crate) const VIEWPORT_HEIGHT: f32 = 6.8;
pub(crate) const INK: Color = Color::srgb(0.10, 0.12, 0.20);

const SIGN: f32 = 1.05 * EM;
const MINUS: f32 = 0.62 * EM;
const PAREN: f32 = 0.38 * EM;
const ASCENT: f32 = 0.72 * EM;
const DESCENT: f32 = 0.25 * EM;
const AXIS: f32 = 0.30 * EM;
const GAP: f32 = 0.14 * EM;
const TERM_GAP: f32 = 0.24 * EM;
const FACTOR_GAP: f32 = 0.24 * EM;
const DOT_ROOM: f32 = 0.42 * EM;
const EQUALS_ROOM: f32 = 1.60 * EM;
const STEP: f32 = 0.1;

/// World-space anti-aliasing quad fringe (~3.2 px at `VIEWPORT_HEIGHT = 6.8`), strictly narrower
/// than half of `TERM_GAP` and `FACTOR_GAP` so adjacent coplanar pill hitboxes never overlap.
const SDF_PADDING: f32 = 0.03;

const PAPER: Color = Color::srgb(0.97, 0.97, 0.98);

#[derive(Clone, Copy)]
struct PillStyle {
    pad_x: f32,
    pad_y: f32,
    radius: f32,
    fill: Color,
    border: Color,
    border_width: f32,
}

const TERM_PILL: PillStyle = PillStyle {
    pad_x: 0.06,
    pad_y: 0.11,
    radius: 0.14,
    fill: Color::srgba(0.25, 0.50, 0.95, 0.13),
    border: Color::srgba(0.25, 0.50, 0.95, 0.22),
    border_width: 0.020,
};

const GROUP_PILL: PillStyle = PillStyle {
    pad_x: 0.14,
    pad_y: 0.14,
    radius: 0.16,
    fill: Color::srgba(0.25, 0.50, 0.95, 0.04),
    border: Color::srgba(0.25, 0.50, 0.95, 0.28),
    border_width: 0.026,
};

const FACTOR_PILL: PillStyle = PillStyle {
    pad_x: 0.05,
    pad_y: 0.06,
    radius: 0.11,
    fill: Color::srgba(0.22, 0.48, 0.96, 0.16),
    border: Color::srgba(0.22, 0.48, 0.96, 0.34),
    border_width: 0.022,
};

/// Renders `eq` into a 2D [`View`] with `=` anchored at `x = 0`.
pub(crate) fn view(eq: &Equation) -> View<Equation> {
    let left_size = side_size(eq, 0);
    let mut pen = Pen {
        eq,
        out: View::new().with(
            ViewNode::rectangle("paper", Vec2::splat(80.0))
                .flat()
                .at(Vec3::NEG_Z)
                .with_color(PAPER)
                .pickable(false),
        ),
        text_count: HashMap::new(),
    };
    let root = Spot {
        parent: None,
        origin: Vec2::ZERO,
    };
    let eq_left = -EQUALS_ROOM / 2.0;
    pen.text_with_id(
        &root,
        "equation/equals".to_owned(),
        "=",
        eq_left + (EQUALS_ROOM - ADVANCE) / 2.0,
        0.0,
    );
    pen.side(&root, 0, eq_left - left_size.w, 0.0);
    pen.side(&root, 1, eq_left + EQUALS_ROOM, 0.0);
    pen.out
}

// ---------------------------------------------------------------------------------------------
// Measurement
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Size {
    w: f32,
    asc: f32,
    desc: f32,
}

impl Size {
    fn text(chars: usize) -> Self {
        Self {
            w: chars as f32 * ADVANCE,
            asc: ASCENT,
            desc: DESCENT,
        }
    }

    fn beside(parts: impl IntoIterator<Item = Self>) -> Self {
        parts.into_iter().fold(Self::text(0), |all, part| Self {
            w: all.w + part.w,
            asc: all.asc.max(part.asc),
            desc: all.desc.max(part.desc),
        })
    }
}

fn lead(eq: &Equation, term: Id, first: bool) -> (&'static str, f32) {
    match (matches!(eq.expr(term), Expr::Neg(_)), first) {
        (false, true) => ("", 0.0),
        (false, false) => ("+", SIGN),
        (true, true) => ("-", MINUS),
        (true, false) => ("-", SIGN),
    }
}

fn parenthesized(eq: &Equation, factor: Id) -> bool {
    matches!(eq.expr(factor), Expr::Sum(_) | Expr::Neg(_))
}

fn mul_sep_width(eq: &Equation, prev: Id, next: Id, factorable: bool) -> f32 {
    if needs_mul_dot(eq.expr(prev), eq.expr(next)) {
        DOT_ROOM
    } else if factorable {
        FACTOR_GAP
    } else {
        0.0
    }
}

fn factor_size(eq: &Equation, factor: Id) -> Size {
    let inner = measure(eq, factor, false);
    Size {
        w: inner.w + if parenthesized(eq, factor) { 2.0 * PAREN } else { 0.0 },
        ..inner
    }
}

fn measure(eq: &Equation, id: Id, factorable: bool) -> Size {
    match eq.expr(id) {
        Expr::Num(n) => Size::text(n.to_string().len()),
        Expr::Var(_) => Size::text(1),
        Expr::Neg(x) => {
            let inner = measure(eq, *x, false);
            Size {
                w: ADVANCE + inner.w,
                ..inner
            }
        }
        Expr::Sum(terms) => Size::beside(terms.iter().enumerate().map(|(idx, &term)| {
            let size = term_size(eq, term, idx == 0, false);
            Size {
                w: size.w + if idx > 0 { TERM_GAP * 0.5 } else { 0.0 },
                ..size
            }
        })),
        Expr::Mul(factors) => {
            let mut total = Size::text(0);
            for (idx, &factor) in factors.iter().enumerate() {
                if idx > 0 {
                    total.w += mul_sep_width(eq, factors[idx - 1], factor, factorable);
                }
                let size = factor_size(eq, factor);
                total.w += size.w;
                total.asc = total.asc.max(size.asc);
                total.desc = total.desc.max(size.desc);
            }
            total
        }
        Expr::Frac(num, den) => {
            let (top, bot) = (measure(eq, *num, false), measure(eq, *den, false));
            Size {
                w: top.w.max(bot.w) + 0.16 * EM,
                asc: (AXIS + GAP + top.desc + top.asc).max(ASCENT),
                desc: (GAP + bot.asc + bot.desc - AXIS).max(DESCENT),
            }
        }
    }
}

fn term_size(eq: &Equation, term: Id, first: bool, factorable: bool) -> Size {
    let inner = measure(eq, eq.unwrap_neg(term), factorable);
    Size {
        w: lead(eq, term, first).1 + inner.w,
        ..inner
    }
}

fn side_size(eq: &Equation, side: usize) -> Size {
    let terms = eq.terms(side);
    let factorable = terms.len() == 1 && !eq.factors(side).is_empty();
    let mut total = Size::text(0);
    for (idx, &term) in terms.iter().enumerate() {
        if idx > 0 {
            total.w += TERM_GAP;
        }
        let size = term_size(eq, term, idx == 0, factorable);
        total.w += size.w;
        total.asc = total.asc.max(size.asc);
        total.desc = total.desc.max(size.desc);
    }
    total
}

fn pill_material(size: Vec2, style: PillStyle) -> SdfMaterial2d {
    let radius = style.radius.min(size.x * 0.45).min(size.y * 0.45);
    SdfMaterial2d::rect(size)
        .with_padding(SDF_PADDING)
        .with_corner_radius(radius)
        .with_color(style.fill)
        .with_border(style.border_width, style.border)
}

// ---------------------------------------------------------------------------------------------
// View Emission
// ---------------------------------------------------------------------------------------------

#[derive(Clone)]
struct Spot {
    parent: Option<NodeId>,
    origin: Vec2,
}

impl Spot {
    fn hang(&self, node: ViewNode<Equation>) -> ViewNode<Equation> {
        match &self.parent {
            Some(parent) => node.with_parent(parent.clone()),
            None => node,
        }
    }
}

struct Pen<'a> {
    eq: &'a Equation,
    out: View<Equation>,
    text_count: HashMap<String, usize>,
}

impl Pen<'_> {
    fn text_with_id(&mut self, spot: &Spot, id: String, content: &str, left: f32, base: f32) {
        let size = Size::text(content.chars().count().max(1));
        let center = Vec2::new(left + size.w / 2.0, base + AXIS);
        let text = content.to_owned();
        let glyph = ViewNode::group(id)
            .flat()
            .at((center - spot.origin).extend(STEP * 0.5))
            .scaled(Vec3::splat(EM / 100.0))
            .with_scene(move || {
                let content = text.clone();
                bevy::scene::bsn! {
                    Text2d::new(content)
                    TextFont { font_size: FontSize::Px(100.0) }
                    TextColor(INK)
                }
            });
        self.out.push(spot.hang(glyph));
    }

    fn text(&mut self, spot: &Spot, content: &str, left: f32, base: f32) {
        let scope = spot.parent.as_deref().unwrap_or("equation").to_owned();
        let nth = self.text_count.entry(scope.clone()).or_insert(0);
        let id = format!("{scope}/{nth}-{content}");
        *nth += 1;
        self.text_with_id(spot, id, content, left, base);
    }

    fn container(
        &mut self,
        spot: &Spot,
        name: &str,
        left: f32,
        size: Size,
        base: f32,
        pill: Option<PillStyle>,
        drag: Option<Box<dyn Fn() -> DragSpec<Equation> + Send + Sync>>,
    ) -> Spot {
        let center = Vec2::new(left + size.w / 2.0, base + (size.asc - size.desc) / 2.0);
        let mut node = ViewNode::group(name.to_owned())
            .flat()
            .at((center - spot.origin).extend(STEP));
        if let Some(drag_fn) = drag {
            node = node.draggable(drag_fn);
        }
        self.out.push(spot.hang(node));
        if let Some(style) = pill {
            let box_size = Vec2::new(
                size.w + 2.0 * style.pad_x,
                size.asc + size.desc + 2.0 * style.pad_y,
            );
            self.out.push(
                ViewNode::sdf(format!("box-{name}"), pill_material(box_size, style))
                    .with_parent(NodeId::from(name.to_owned())),
            );
        }
        Spot {
            parent: Some(name.to_owned().into()),
            origin: center,
        }
    }

    fn expr(
        &mut self,
        spot: &Spot,
        id: Id,
        part_tags: &[u32],
        left: f32,
        base: f32,
        factor_side: Option<usize>,
    ) {
        match self.eq.expr(id).clone() {
            Expr::Num(n) => {
                let size = measure(self.eq, id, false);
                let inner = self.atom_spot(spot, part_tags.first().copied(), left, size, base);
                self.text(&inner, &n.to_string(), left, base);
            }
            Expr::Var(c) => {
                let size = measure(self.eq, id, false);
                let inner = self.atom_spot(spot, part_tags.first().copied(), left, size, base);
                self.text(&inner, &c.to_string(), left, base);
            }
            Expr::Neg(x) => {
                self.text(spot, "-", left, base);
                self.expr(spot, x, &[], left + ADVANCE, base, None);
            }
            Expr::Sum(terms) => self.inner_sum(spot, &terms, left, base),
            Expr::Mul(factors) => self.product(spot, &factors, part_tags, left, base, factor_side),
            Expr::Frac(num, den) => {
                self.fraction(spot, num, den, part_tags, left, base, factor_side);
            }
        }
    }

    fn inner_sum(&mut self, spot: &Spot, terms: &[Id], left: f32, base: f32) {
        let mut x = left;
        for (idx, &term) in terms.iter().enumerate() {
            if idx > 0 {
                x += TERM_GAP * 0.5;
            }
            let size = term_size(self.eq, term, idx == 0, false);
            let (sign, room) = lead(self.eq, term, idx == 0);
            if !sign.is_empty() {
                let parent = spot.parent.as_deref().unwrap_or("equation");
                self.text_with_id(
                    spot,
                    format!("{parent}/inner-{idx}-sign-{sign}"),
                    sign,
                    x + (room - ADVANCE) / 2.0,
                    base,
                );
            }
            self.expr(spot, self.eq.unwrap_neg(term), &[], x + room, base, None);
            x += size.w;
        }
    }

    fn product(
        &mut self,
        spot: &Spot,
        factors: &[Id],
        part_tags: &[u32],
        left: f32,
        base: f32,
        factor_side: Option<usize>,
    ) {
        let mut x = left;
        for (idx, &factor) in factors.iter().enumerate() {
            if idx > 0 {
                let sep = mul_sep_width(self.eq, factors[idx - 1], factor, factor_side.is_some());
                if needs_mul_dot(self.eq.expr(factors[idx - 1]), self.eq.expr(factor)) {
                    let dot_id = format!(
                        "{}/dot-{idx}",
                        spot.parent.as_deref().unwrap_or("equation")
                    );
                    let dot = SdfMaterial2d::ellipse(Vec2::splat(0.055 * EM))
                        .with_padding(SDF_PADDING)
                        .with_color(INK);
                    let dot_pos = Vec2::new(x + sep / 2.0, base + AXIS);
                    self.out.push(spot.hang(
                        ViewNode::sdf(dot_id, dot)
                            .at((dot_pos - spot.origin).extend(STEP * 0.5))
                            .pickable(false),
                    ));
                }
                x += sep;
            }
            x += self.factor(
                spot,
                factor,
                part_tags.get(idx).copied(),
                x,
                base,
                factor_side.map(|side| (side, idx)),
            );
        }
    }

    fn fraction(
        &mut self,
        spot: &Spot,
        num: Id,
        den: Id,
        part_tags: &[u32],
        left: f32,
        base: f32,
        factor_side: Option<usize>,
    ) {
        let (top, bot) = (measure(self.eq, num, false), measure(self.eq, den, false));
        let width = top.w.max(bot.w) + 0.16 * EM;
        let bar_y = base + AXIS;
        let bar_id = format!("{}/bar", spot.parent.as_deref().unwrap_or("equation"));
        let bar = SdfMaterial2d::rect(Vec2::new(width, 0.055 * EM))
            .with_padding(SDF_PADDING)
            .with_corner_radius(0.02 * EM)
            .with_color(INK);
        self.out.push(spot.hang(
            ViewNode::sdf(bar_id, bar)
                .at((Vec2::new(left + width / 2.0, bar_y) - spot.origin).extend(STEP * 0.5))
                .pickable(false),
        ));
        self.expr(
            spot,
            num,
            &[],
            left + (width - top.w) / 2.0,
            bar_y + GAP + top.desc,
            None,
        );
        self.factor(
            spot,
            den,
            part_tags.first().copied(),
            left + (width - bot.w) / 2.0,
            bar_y - GAP - bot.asc,
            factor_side.map(|side| (side, 0)),
        );
    }

    fn atom_spot(&mut self, spot: &Spot, tag: Option<u32>, left: f32, size: Size, base: f32) -> Spot {
        let Some(tag) = tag else {
            return spot.clone();
        };
        let name = format!("fac-{tag}");
        if spot.parent.as_deref() == Some(name.as_str()) {
            spot.clone()
        } else {
            self.container(spot, &name, left, size, base, None, None)
        }
    }

    fn factor(
        &mut self,
        spot: &Spot,
        factor: Id,
        ftag: Option<u32>,
        left: f32,
        base: f32,
        grab: Option<(usize, usize)>,
    ) -> f32 {
        let size = factor_size(self.eq, factor);
        let inner = match (ftag, grab) {
            (Some(tag), Some((side, index))) => {
                let eq = self.eq.clone();
                self.container(
                    spot,
                    &format!("fac-{tag}"),
                    left,
                    size,
                    base,
                    Some(FACTOR_PILL),
                    Some(Box::new(move || eq.factor_spec(side, index))),
                )
            }
            (Some(tag), None) => {
                self.container(spot, &format!("fac-{tag}"), left, size, base, None, None)
            }
            (None, _) => spot.clone(),
        };
        let wrap = parenthesized(self.eq, factor);
        if wrap {
            self.text(&inner, "(", left, base);
            self.text(&inner, ")", left + size.w - PAREN, base);
        }
        let inner_left = left + if wrap { PAREN } else { 0.0 };
        let tags: Vec<u32> = ftag.into_iter().collect();
        self.expr(&inner, factor, &tags, inner_left, base, None);
        size.w
    }

    fn side(&mut self, spot: &Spot, side: usize, left: f32, base: f32) {
        if self.eq.is_zero(side) {
            let zero_spot =
                self.container(spot, &format!("zero-{side}"), left, Size::text(1), base, None, None);
            self.text(&zero_spot, "0", left, base);
            return;
        }
        let terms = self.eq.terms(side);
        let factorable = terms.len() == 1 && !self.eq.factors(side).is_empty();
        let mut x = left;
        for (index, &term) in terms.iter().enumerate() {
            if index > 0 {
                x += TERM_GAP;
            }
            let size = term_size(self.eq, term, index == 0, factorable);
            let name = format!("term-{}", self.eq.slot_tag(side, index));
            let snapshot = self.eq.clone();
            let pill = if factorable { GROUP_PILL } else { TERM_PILL };
            let inner = self.container(
                spot,
                &name,
                x,
                size,
                base,
                Some(pill),
                Some(Box::new(move || snapshot.term_spec(side, index))),
            );
            let (sign, room) = lead(self.eq, term, index == 0);
            if !sign.is_empty() {
                self.text_with_id(
                    &inner,
                    format!("{name}/sign-{sign}"),
                    sign,
                    x + (room - ADVANCE) / 2.0,
                    base,
                );
            }
            self.expr(
                &inner,
                self.eq.unwrap_neg(term),
                self.eq.slot_parts(side, index),
                x + room,
                base,
                factorable.then_some(side),
            );
            x += size.w;
        }
    }
}
