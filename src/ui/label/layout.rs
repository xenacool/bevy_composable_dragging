//! Pure headless typography fitting for [`crate::ui::label::Label`]: box downscaling,
//! 90-degree rotation for tall narrow boxes, and ordered fallback-tier selection.

use bevy::math::Vec2;

/// Default minimum logical pixel font size below which a box-fitted label hides.
pub(crate) const DEFAULT_MIN_FONT_SIZE: f32 = 8.0;

/// Fraction of the projected pixel box used for text layout, leaving breathing room inside edges.
pub(crate) const BOX_FILL_RATIO: f32 = 0.90;

/// Estimated line height in em units for Bevy's default sans-serif font.
pub(crate) const LINE_HEIGHT_EM: f32 = 1.25;

/// Result of fitting a label's primary text and optional fallback tiers into a pixel box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ResolvedTypography<'a> {
    pub(crate) text: &'a str,
    pub(crate) font_size: f32,
    pub(crate) rotated_90: bool,
}

fn char_width_em(ch: char) -> f32 {
    match ch {
        ' ' | 'i' | 'l' | 'I' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' | '`' => 0.35,
        'f' | 'j' | 'r' | 't' | '(' | ')' | '[' | ']' | '-' | '/' | '\\' => 0.44,
        'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.78,
        c if (c as u32) >= 0x1100 => 1.0,
        _ => 0.60,
    }
}

/// Estimates `(width_em, height_em)` of `text` in em units, supporting multi-line strings.
#[must_use]
pub(crate) fn estimate_text_em(text: &str) -> (f32, f32) {
    let mut max_width = 0.0_f32;
    let mut lines = 0_usize;
    for line in text.split('\n') {
        lines += 1;
        let width: f32 = line.chars().map(char_width_em).sum();
        if width > max_width {
            max_width = width;
        }
    }
    let line_count = lines.max(1) as f32;
    (max_width, line_count * LINE_HEIGHT_EM)
}

fn fit_in_box(width_em: f32, height_em: f32, avail_w: f32, avail_h: f32, max_font_size: f32) -> f32 {
    if avail_w <= 0.0 || avail_h <= 0.0 || !avail_w.is_finite() || !avail_h.is_finite() {
        return 0.0;
    }
    let by_height = avail_h / height_em;
    let by_width = if width_em > 1e-6 {
        avail_w / width_em
    } else {
        max_font_size
    };
    max_font_size.min(by_width).min(by_height).max(0.0)
}

/// Computes the best `(font_size, rotated_90)` that fits `text` inside `box_px`, capped at
/// `max_font_size`.
#[must_use]
pub(crate) fn fit_font_size(
    text: &str,
    box_px: Vec2,
    max_font_size: f32,
    allow_rotate_90: bool,
) -> (f32, bool) {
    let max_fs = if max_font_size.is_finite() {
        max_font_size.max(1.0)
    } else {
        14.0
    };
    if !box_px.is_finite() || box_px.x <= 0.0 || box_px.y <= 0.0 {
        return (0.0, false);
    }
    let usable = box_px * BOX_FILL_RATIO;
    let (width_em, height_em) = estimate_text_em(text);
    let horiz = fit_in_box(width_em, height_em, usable.x, usable.y, max_fs);
    if allow_rotate_90 {
        let vert = fit_in_box(width_em, height_em, usable.y, usable.x, max_fs);
        if vert > horiz + 1e-3 {
            return (vert, true);
        }
    }
    (horiz, false)
}

/// Resolves which text tier, logical font size, and 90-degree rotation a label should render with,
/// or `None` when `box_px` is `Some` and no candidate reaches `min_font_size`.
#[must_use]
pub(crate) fn resolve_typography<'a>(
    primary: &'a str,
    fallbacks: &'a [String],
    box_px: Option<Vec2>,
    max_font_size: f32,
    min_font_size: f32,
    allow_rotate_90: bool,
) -> Option<ResolvedTypography<'a>> {
    let max_fs = if max_font_size.is_finite() {
        max_font_size.max(1.0)
    } else {
        14.0
    };
    let Some(box_px) = box_px else {
        return Some(ResolvedTypography {
            text: primary,
            font_size: max_fs,
            rotated_90: false,
        });
    };
    let floor = if min_font_size.is_finite() {
        min_font_size.max(1.0)
    } else {
        DEFAULT_MIN_FONT_SIZE
    };
    if floor > max_fs + 1e-4 {
        return None;
    }

    for candidate in std::iter::once(primary).chain(fallbacks.iter().map(String::as_str)) {
        let (fs, rotated_90) = fit_font_size(candidate, box_px, max_fs, allow_rotate_90);
        if fs >= floor - 1e-4 {
            return Some(ResolvedTypography {
                text: candidate,
                font_size: fs.clamp(floor, max_fs),
                rotated_90,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn none_box_matches_legacy_fixed_typography() {
        let fallbacks = vec!["Short".to_string()];
        let resolved =
            resolve_typography("Full Label", &fallbacks, None, 16.0, 8.0, true).expect("visible");
        assert_eq!(resolved.text, "Full Label");
        assert!((resolved.font_size - 16.0).abs() < 1e-6);
        assert!(!resolved.rotated_90);
    }

    #[test]
    fn narrow_vertical_box_rotates_90_only_when_allowed_and_beneficial() {
        let box_px = Vec2::new(26.0, 140.0);
        let horiz =
            resolve_typography("Long Vertical Label", &[], Some(box_px), 18.0, 6.0, false);
        let rot =
            resolve_typography("Long Vertical Label", &[], Some(box_px), 18.0, 6.0, true)
                .expect("fits rotated");
        assert!(rot.rotated_90);
        assert!(rot.font_size >= 11.0, "expected readable rotated font, got {}", rot.font_size);
        if let Some(h) = horiz {
            assert!(rot.font_size > h.font_size);
        }

        // Wide box never needlessly rotates even when allow_rotate_90 is true.
        let wide =
            resolve_typography("Long Label", &[], Some(Vec2::new(160.0, 32.0)), 16.0, 6.0, true)
                .expect("fits horizontally");
        assert!(!wide.rotated_90);
    }

    #[test]
    fn selects_earliest_fitting_fallback_tier_and_hides_below_min() {
        let fallbacks = vec!["Kitchen".to_string(), "K1".to_string()];
        // Plenty of width -> full text.
        let full = resolve_typography(
            "Kitchen Counter Island",
            &fallbacks,
            Some(Vec2::new(260.0, 40.0)),
            16.0,
            8.0,
            false,
        )
        .expect("full fits");
        assert_eq!(full.text, "Kitchen Counter Island");

        // Medium width -> drops to "Kitchen".
        let mid = resolve_typography(
            "Kitchen Counter Island",
            &fallbacks,
            Some(Vec2::new(65.0, 30.0)),
            16.0,
            8.0,
            false,
        )
        .expect("medium fits");
        assert_eq!(mid.text, "Kitchen");

        // Tight width -> drops to "K1".
        let short = resolve_typography(
            "Kitchen Counter Island",
            &fallbacks,
            Some(Vec2::new(22.0, 24.0)),
            16.0,
            8.0,
            false,
        )
        .expect("short fits");
        assert_eq!(short.text, "K1");

        // Too small even for "K1" -> hidden.
        let hidden = resolve_typography(
            "Kitchen Counter Island",
            &fallbacks,
            Some(Vec2::new(6.0, 6.0)),
            16.0,
            8.0,
            false,
        );
        assert_eq!(hidden, None);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn resolved_typography_satisfies_bounds_fit_earliest_tier_and_rotation_monotonicity(
            box_w in 0.0_f32..320.0,
            box_h in 0.0_f32..320.0,
            max_fs in 6.0_f32..32.0,
            min_fs in 4.0_f32..16.0,
            allow_rot in any::<bool>(),
        ) {
            let primary = "Conference Room Alpha";
            let fallbacks = vec!["Conf Alpha".to_string(), "CR-A".to_string(), "A".to_string()];
            let box_px = Vec2::new(box_w, box_h);
            let res = resolve_typography(primary, &fallbacks, Some(box_px), max_fs, min_fs, allow_rot);

            let tiers = [primary, "Conf Alpha", "CR-A", "A"];
            if let Some(resolved) = res {
                prop_assert!(resolved.font_size >= min_fs - 1e-4);
                prop_assert!(resolved.font_size <= max_fs + 1e-4);
                if !allow_rot {
                    prop_assert!(!resolved.rotated_90);
                }

                // Fitted text must stay inside usable box dimensions.
                let (w_em, h_em) = estimate_text_em(resolved.text);
                let usable = box_px * BOX_FILL_RATIO;
                let (avail_w, avail_h) = if resolved.rotated_90 {
                    (usable.y, usable.x)
                } else {
                    (usable.x, usable.y)
                };
                prop_assert!(w_em * resolved.font_size <= avail_w + 1e-2);
                prop_assert!(h_em * resolved.font_size <= avail_h + 1e-2);

                // Earliest-tier optimality: no earlier tier may reach min_fs.
                let chosen_idx = tiers.iter().position(|t| *t == resolved.text).unwrap();
                for earlier in &tiers[..chosen_idx] {
                    let (earlier_fs, _) = fit_font_size(earlier, box_px, max_fs, allow_rot);
                    prop_assert!(
                        earlier_fs < min_fs - 1e-4,
                        "earlier tier {earlier:?} fit at {earlier_fs} >= {min_fs}"
                    );
                }
            } else if min_fs <= max_fs {
                for tier in tiers {
                    let (fs, _) = fit_font_size(tier, box_px, max_fs, allow_rot);
                    prop_assert!(fs < min_fs - 1e-4);
                }
            }

            // Monotonicity: enabling rotation never hides a label that fit horizontally or picks
            // a worse tier.
            let without_rot = resolve_typography(primary, &fallbacks, Some(box_px), max_fs, min_fs, false);
            let with_rot = resolve_typography(primary, &fallbacks, Some(box_px), max_fs, min_fs, true);
            if let Some(h) = without_rot {
                let r = with_rot.expect("enabling rotation must never hide a fitting label");
                let h_idx = tiers.iter().position(|t| *t == h.text).unwrap();
                let r_idx = tiers.iter().position(|t| *t == r.text).unwrap();
                prop_assert!(r_idx <= h_idx);
                if r_idx == h_idx {
                    prop_assert!(r.font_size >= h.font_size - 1e-4);
                }
            }
        }
    }
}
