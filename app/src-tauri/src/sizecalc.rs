//! Frame size math mirrored from animejanai-inference v0.23.1 so the numbers
//! shown in the UI are the numbers the engine produces:
//!   aji_trt.cpp / aji_dml.cpp: round_even, fit_box, the per-model pre-resize
//!   encode.c init_resize:       --final-resize-height / --final-resize-factor

use serde::{Deserialize, Serialize};

/// `(int)(v + 0.5) & ~1` (C truncation toward zero, then clear bit 0)
pub fn round_even(v: f64) -> i64 {
    ((v + 0.5) as i32 as i64) & !1
}

/// Parse FFprobe SAR string `"32:27"` or `"8/9"` into non-trivial `(num, den)`.
pub fn parse_sar(sar: Option<&str>) -> Option<(i64, i64)> {
    let raw = sar?.trim();
    let (a, b) = raw.split_once(':').or_else(|| raw.split_once('/'))?;
    let num: i64 = a.trim().parse().ok()?;
    let den: i64 = b.trim().parse().ok()?;
    if num <= 0 || den <= 0 || num == den {
        return None;
    }
    Some((num, den))
}

/// Expand the compressed axis to square pixels (`SAR 1:1`) without discarding source pixels,
/// matching `aji_encode --square-pixels`.
pub fn apply_sar(w: i64, h: i64, sar: Option<&str>) -> (i64, i64) {
    let Some((num, den)) = parse_sar(sar) else {
        return (w, h);
    };
    if num > den {
        (round_even(w as f64 * num as f64 / den as f64).max(2), h)
    } else {
        (w, round_even(h as f64 * den as f64 / num as f64).max(2))
    }
}

/// fit_box: fit into (box_w, box_h) preserving aspect.
fn fit_box(w: i64, h: i64, box_w: f64, box_h: f64) -> (i64, i64) {
    if (w as f64) / (h as f64) > 16.0 / 9.0 {
        (round_even(box_w), round_even(box_w * h as f64 / w as f64))
    } else {
        (round_even(box_h * w as f64 / h as f64), round_even(box_h))
    }
}

/// The engine's "resize before upscale" for one model, applied to (cw, ch).
/// A non-zero height wins over the factor (the factor is then treated as 100).
pub fn pre_resize(cw: i64, ch: i64, factor_pct: f64, height: f64) -> (i64, i64) {
    let (mut w, mut h) = (cw, ch);
    let factor = if height != 0.0 { 100.0 } else { factor_pct };
    if factor != 100.0 {
        let nw = round_even(w as f64 * factor / 100.0);
        let nh = round_even(h as f64 * factor / 100.0);
        if nw >= 2 && nh >= 2 {
            w = nw;
            h = nh;
        }
    }
    if height != 0.0 && height as i64 != h {
        let (nw, nh) = fit_box(w, h, height * 16.0 / 9.0, height);
        w = nw;
        h = nh;
    }
    (w, h)
}

/// --final-resize-height H (int64 arithmetic as in encode.c)
pub fn final_height(out_w: i64, out_h: i64, target_h: i64) -> (i64, i64) {
    let h = target_h & !1;
    let w = (out_w * h / out_h) & !1;
    (w, h)
}

/// --final-resize-factor P
pub fn final_percent(out_w: i64, out_h: i64, pct: i64) -> (i64, i64) {
    (((out_w * pct / 100) + 1) & !1, ((out_h * pct / 100) + 1) & !1)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepIn {
    pub scale: i64,
    pub factor_pct: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum FinalSize {
    Model,
    Source,
    Height { height: i64 },
    Percent { percent: i64 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepOut {
    pub in_w: i64,
    pub in_h: i64,
    pub pre_w: i64,
    pub pre_h: i64,
    pub out_w: i64,
    pub out_h: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chain {
    pub source_w: i64,
    pub source_h: i64,
    pub steps: Vec<StepOut>,
    pub model_w: i64,
    pub model_h: i64,
    pub final_w: i64,
    pub final_h: i64,
    /// The engine flag that produces `final`, if any.
    pub final_height_arg: Option<i64>,
    pub final_factor_arg: Option<i64>,
    /// Final size is larger than the model output: the last step is a plain
    /// (non-neural) resize up.
    pub final_upscales: bool,
    /// Source has odd dimensions: the engine pads/crops, so sizes are approximate.
    pub approximate: bool,
}

pub fn compute(source_w: i64, source_h: i64, steps: &[StepIn], fin: &FinalSize) -> Chain {
    let (mut w, mut h) = (source_w.max(2), source_h.max(2));
    let mut out = Vec::with_capacity(steps.len());
    for s in steps {
        let (pw, ph) = pre_resize(w, h, s.factor_pct, s.height);
        let (ow, oh) = (pw * s.scale, ph * s.scale);
        out.push(StepOut { in_w: w, in_h: h, pre_w: pw, pre_h: ph, out_w: ow, out_h: oh });
        w = ow;
        h = oh;
    }
    let (model_w, model_h) = (w, h);
    let (mut fh_arg, mut fp_arg) = (None, None);
    let (fw, fh) = match fin {
        FinalSize::Model => (w, h),
        FinalSize::Source => {
            if source_h & !1 == h {
                (w, h)
            } else {
                fh_arg = Some(source_h);
                final_height(w, h, source_h)
            }
        }
        FinalSize::Height { height } => {
            if *height & !1 == h {
                (w, h)
            } else {
                fh_arg = Some(*height);
                final_height(w, h, *height)
            }
        }
        FinalSize::Percent { percent } => {
            if *percent == 100 || *percent <= 0 {
                (w, h)
            } else {
                fp_arg = Some(*percent);
                final_percent(w, h, *percent)
            }
        }
    };
    Chain {
        source_w,
        source_h,
        steps: out,
        model_w,
        model_h,
        final_w: fw,
        final_h: fh,
        final_height_arg: fh_arg,
        final_factor_arg: fp_arg,
        final_upscales: fh > model_h,
        approximate: source_w % 2 != 0 || source_h % 2 != 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(f: f64) -> StepIn {
        StepIn { scale: 2, factor_pct: f, height: 0.0 }
    }

    #[test]
    fn round_even_matches_c() {
        assert_eq!(round_even(1920.0), 1920);
        assert_eq!(round_even(719.5), 720);
        assert_eq!(round_even(721.0), 720); // (int)721.5 = 721, & ~1 = 720
        assert_eq!(round_even(722.6), 722); // (int)723.1 = 723 -> 722
        assert_eq!(round_even(1.0), 0);
    }

    #[test]
    fn percent_semantics_2x_model() {
        // 100% before a 2x model: no pre-shrink, result 2x
        let c = compute(1280, 720, &[step(100.0)], &FinalSize::Model);
        assert_eq!((c.final_w, c.final_h), (2560, 1440));
        // 75%: about 1.5x
        let c = compute(1280, 720, &[step(75.0)], &FinalSize::Model);
        assert_eq!((c.steps[0].pre_w, c.steps[0].pre_h), (960, 540));
        assert_eq!((c.final_w, c.final_h), (1920, 1080));
        // 50%: about the source size
        let c = compute(1920, 1080, &[step(50.0)], &FinalSize::Model);
        assert_eq!((c.final_w, c.final_h), (1920, 1080));
    }

    #[test]
    fn height_wins_over_factor() {
        let s = StepIn { scale: 2, factor_pct: 50.0, height: 720.0 };
        let c = compute(1920, 1080, &[s], &FinalSize::Model);
        assert_eq!((c.steps[0].pre_w, c.steps[0].pre_h), (1280, 720));
        assert_eq!((c.final_w, c.final_h), (2560, 1440));
    }

    #[test]
    fn height_wide_source_fits_16x9_box() {
        // 2.39:1 is wider than 16:9: width is the box width
        let (w, h) = pre_resize(1920, 804, 100.0, 720.0);
        assert_eq!(w, 1280);
        assert_eq!(h, 536); // round_even(1280*804/1920 = 536.0)
    }

    #[test]
    fn height_equal_is_noop() {
        assert_eq!(pre_resize(1440, 1080, 100.0, 1080.0), (1440, 1080));
    }

    #[test]
    fn chain_of_two() {
        let c = compute(640, 480, &[step(100.0), step(50.0)], &FinalSize::Model);
        assert_eq!((c.steps[0].out_w, c.steps[0].out_h), (1280, 960));
        assert_eq!((c.steps[1].pre_w, c.steps[1].pre_h), (640, 480));
        assert_eq!((c.final_w, c.final_h), (1280, 960));
    }

    #[test]
    fn final_height_integer_math() {
        assert_eq!(final_height(3840, 2160, 1080), (1920, 1080));
        // 4:3 2x of 720x540 -> 1440x1080 -> 2160p
        let c = compute(720, 540, &[step(100.0)], &FinalSize::Height { height: 2160 });
        assert_eq!((c.final_w, c.final_h), (2880, 2160));
        assert!(c.final_upscales);
        assert_eq!(c.final_height_arg, Some(2160));
    }

    #[test]
    fn final_odd_height_floors_even() {
        assert_eq!(final_height(1920, 1080, 721), (1280, 720));
    }

    #[test]
    fn final_percent_rounding() {
        assert_eq!(final_percent(3840, 2160, 75), (2880, 1620));
        assert_eq!(final_percent(1000, 563, 50), (500, 282)); // 281+1 & ~1
    }

    #[test]
    fn final_source_and_noop() {
        let c = compute(1920, 1080, &[step(100.0)], &FinalSize::Source);
        assert_eq!((c.final_w, c.final_h), (1920, 1080));
        assert_eq!(c.final_height_arg, Some(1080));
        let c = compute(1920, 1080, &[step(50.0)], &FinalSize::Source);
        assert_eq!(c.final_height_arg, None);
    }

    #[test]
    fn odd_source_marked_approximate() {
        let c = compute(853, 480, &[step(100.0)], &FinalSize::Model);
        assert!(c.approximate);
    }
}
