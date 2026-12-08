//! Perceptual-ish score for smart quality search.
//!
//! Pipeline:
//! 1. Global score on ~`SCORE_EDGE` thumb (3×3 tiles, worst-tile gate).
//! 2. Detail score on ~`DETAIL_EDGE` thumb (catches JPEG blocking/mosquito).
//! 3. High-frequency residual (simple Laplacian MAE) for blur/mosquito.
//! 4. Per tile: luma SSIM + Lab ΔE + sat/hue; chroma-rich tiles weighted harder.
//!
//! Score ∈ [0, 1]; higher = closer to original. Tuned so q45–q75 on camera
//! JPEGs spreads ~0.02–0.08 (not flat 0.99), so smart search can discriminate.
//!
//! **Metric weights are frozen (album-calibrated). Change only with album_tune.**

use image::imageops::FilterType;
use image::{DynamicImage, RgbImage};

use crate::formats::scale_to_max_edge;

/// Global structure/chroma thumb.
const SCORE_EDGE: u32 = 288;
/// Detail thumb — larger to expose blocking & color fringing.
const DETAIL_EDGE: u32 = 512;
/// Grid for worst-tile gate.
const TILES: u32 = 3;

/// Which scorer path to use.
///
/// Preview uses global tiles only (multi-scale + HF is too harsh on 800px
/// re-encodes of camera JPEGs and never opens binary search).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoreMode {
    /// Global tile score only — quality binary-search on downscaled thumbs.
    Preview,
    /// Multi-scale + high-frequency — full-res gate.
    Full,
}

/// Precomputed reference thumbs for repeated candidate scoring (smart search).
///
/// Original image is fixed across binary-search / climb steps; caching its
/// SCORE_EDGE / DETAIL_EDGE thumbs avoids re-downscaling on every encode.
#[derive(Debug, Clone)]
pub(crate) struct ScoreRef {
    /// The mode this reference was built for — carried here so a caller cannot
    /// pair a Preview reference with a Full scoring pass (which used to panic
    /// on the missing detail thumb).
    mode: ScoreMode,
    global: RgbImage,
    /// Present for [`ScoreMode::Full`] only.
    detail: Option<RgbImage>,
}

impl ScoreRef {
    /// Build thumbs for `img` matching `mode` (Preview = global only).
    pub fn from_image(img: &DynamicImage, mode: ScoreMode) -> Self {
        let global = thumb(img, SCORE_EDGE);
        let detail = match mode {
            ScoreMode::Preview => None,
            ScoreMode::Full => Some(thumb(img, DETAIL_EDGE)),
        };
        Self {
            mode,
            global,
            detail,
        }
    }

    #[cfg(test)]
    pub fn mode(&self) -> ScoreMode {
        self.mode
    }
}

/// Decode candidate bytes and score vs original DynamicImage.
pub fn score_candidate(original: &DynamicImage, candidate: &[u8], mode: ScoreMode) -> Option<f64> {
    let cand = image::load_from_memory(candidate).ok()?;
    Some(score_images(original, &cand, mode))
}

/// Decode candidate bytes and score against a precomputed [`ScoreRef`].
/// The reference decides the mode; passing one separately let the two drift.
pub(crate) fn score_candidate_ref(reference: &ScoreRef, candidate: &[u8]) -> Option<f64> {
    let cand = image::load_from_memory(candidate).ok()?;
    Some(score_against_ref(reference, &cand))
}

/// Score two images under the given mode.
pub fn score_images(a: &DynamicImage, b: &DynamicImage, mode: ScoreMode) -> f64 {
    match mode {
        ScoreMode::Preview => score_at_edge(a, b, SCORE_EDGE),
        ScoreMode::Full => score_full(a, b),
    }
}

fn score_against_ref(reference: &ScoreRef, cand: &DynamicImage) -> f64 {
    match (reference.mode, reference.detail.as_ref()) {
        (ScoreMode::Preview, _) | (ScoreMode::Full, None) => {
            let b = thumb(cand, SCORE_EDGE);
            score_rgb_pair(&reference.global, &b)
        }
        (ScoreMode::Full, Some(da)) => {
            let global_b = thumb(cand, SCORE_EDGE);
            let global = score_rgb_pair(&reference.global, &global_b);
            let db = thumb(cand, DETAIL_EDGE);
            let detail = score_rgb_pair(da, &db);
            let hf = high_freq_fidelity_rgb(da, &db);
            // Detail + HF pull scores down when global SSIM is still flattering.
            (0.42 * global + 0.40 * detail + 0.18 * hf).clamp(0.0, 1.0)
        }
    }
}

fn score_full(a: &DynamicImage, b: &DynamicImage) -> f64 {
    let global = score_at_edge(a, b, SCORE_EDGE);
    // Build detail thumbs once; reuse for detail score + HF residual.
    let da = thumb(a, DETAIL_EDGE);
    let db = thumb(b, DETAIL_EDGE);
    let detail = score_rgb_pair(&da, &db);
    let hf = high_freq_fidelity_rgb(&da, &db);

    // Detail + HF pull scores down when global SSIM is still flattering.
    let score = 0.42 * global + 0.40 * detail + 0.18 * hf;
    score.clamp(0.0, 1.0)
}

fn score_at_edge(a: &DynamicImage, b: &DynamicImage, edge: u32) -> f64 {
    let a = thumb(a, edge);
    let b = thumb(b, edge);
    score_rgb_pair(&a, &b)
}

fn score_rgb_pair(a: &RgbImage, b: &RgbImage) -> f64 {
    let w = a.width().min(b.width());
    let h = a.height().min(b.height());
    if w < TILES || h < TILES {
        return score_region(a, b, 0, 0, w, h).fidelity;
    }

    let tw = w / TILES;
    let th = h / TILES;
    if tw == 0 || th == 0 {
        return score_region(a, b, 0, 0, w, h).fidelity;
    }

    let mut worst = 1.0f64;
    let mut worst_color_critical = 1.0f64;
    let mut sum = 0.0f64;
    let mut n = 0.0f64;
    let mut sum_sat = 0.0f64;

    for ty in 0..TILES {
        for tx in 0..TILES {
            let x0 = tx * tw;
            let y0 = ty * th;
            let x1 = if tx + 1 == TILES { w } else { x0 + tw };
            let y1 = if ty + 1 == TILES { h } else { y0 + th };
            let r = score_region(a, b, x0, y0, x1 - x0, y1 - y0);
            worst = worst.min(r.fidelity);
            sum += r.fidelity;
            n += 1.0;
            sum_sat += r.mean_sat_a;
            if r.mean_sat_a > 28.0 {
                worst_color_critical = worst_color_critical.min(r.fidelity);
            }
        }
    }

    let mean = sum / n.max(1.0);
    let mean_sat = sum_sat / n.max(1.0);

    let mut score = 0.58 * worst + 0.42 * mean;
    if mean_sat > 18.0 && worst_color_critical < 1.0 {
        score = score.min(0.48 * worst_color_critical + 0.52 * score);
    }
    score.clamp(0.0, 1.0)
}

/// High-frequency residual fidelity via Laplacian-ish |Δ| on detail thumbs.
fn high_freq_fidelity_rgb(a: &RgbImage, b: &RgbImage) -> f64 {
    let w = a.width().min(b.width());
    let h = a.height().min(b.height());
    if w < 3 || h < 3 {
        return 1.0;
    }

    let mut sum_da = 0.0f64;
    let mut sum_db = 0.0f64;
    let mut sum_diff = 0.0f64;
    let mut n = 0.0f64;

    // 4-neighbor absolute Laplacian magnitude on luma.
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let la = lap_luma(a, x, y);
            let lb = lap_luma(b, x, y);
            sum_da += la;
            sum_db += lb;
            sum_diff += (la - lb).abs();
            n += 1.0;
        }
    }
    if n < 1.0 {
        return 1.0;
    }
    let inv = 1.0 / n;
    let mean_diff = sum_diff * inv;
    // Typical JPEG q45–75 residual diff on 0–255 laplacian is ~1–8.
    // Map so mild loss → ~0.97, heavy → ~0.85.
    let err = (mean_diff / 10.0).clamp(0.0, 1.0);
    // Also punish energy collapse (over-smoothing).
    let ea = sum_da * inv;
    let eb = sum_db * inv;
    let energy_ratio = if ea > 1e-3 {
        (eb / ea).clamp(0.0, 1.5)
    } else {
        1.0
    };
    let smooth_pen = if energy_ratio < 0.85 {
        (0.85 - energy_ratio) * 0.35
    } else {
        0.0
    };
    (1.0 - err * 0.55 - smooth_pen).clamp(0.0, 1.0)
}

fn lap_luma(img: &RgbImage, x: u32, y: u32) -> f64 {
    let c = luma(img.get_pixel(x, y).0);
    let n = luma(img.get_pixel(x, y - 1).0);
    let s = luma(img.get_pixel(x, y + 1).0);
    let w = luma(img.get_pixel(x - 1, y).0);
    let e = luma(img.get_pixel(x + 1, y).0);
    (4.0 * c - n - s - w - e).abs()
}

struct RegionScore {
    fidelity: f64,
    mean_sat_a: f64,
}

fn score_region(a: &RgbImage, b: &RgbImage, x0: u32, y0: u32, rw: u32, rh: u32) -> RegionScore {
    if rw == 0 || rh == 0 {
        return RegionScore {
            fidelity: 0.0,
            mean_sat_a: 0.0,
        };
    }

    let mut n = 0.0f64;
    let mut sum_ya = 0.0f64;
    let mut sum_yb = 0.0f64;
    let mut sum_ya2 = 0.0f64;
    let mut sum_yb2 = 0.0f64;
    let mut sum_yayb = 0.0f64;
    let mut sum_de = 0.0f64;
    let mut sum_dsat = 0.0f64;
    let mut sum_sat_a = 0.0f64;
    let mut sum_dhue = 0.0f64;
    let mut hue_n = 0.0f64;
    let mut sum_abs_y = 0.0f64;

    for y in y0..y0 + rh {
        for x in x0..x0 + rw {
            let pa = a.get_pixel(x, y).0;
            let pb = b.get_pixel(x, y).0;
            let ya = luma(pa);
            let yb = luma(pb);
            sum_ya += ya;
            sum_yb += yb;
            sum_ya2 += ya * ya;
            sum_yb2 += yb * yb;
            sum_yayb += ya * yb;
            sum_abs_y += (ya - yb).abs();

            let lab_a = srgb_to_lab(pa);
            let lab_b = srgb_to_lab(pb);
            sum_de += delta_e76(lab_a, lab_b);

            let sa = sat(pa);
            let sb = sat(pb);
            sum_dsat += (sa - sb).abs();
            sum_sat_a += sa;

            if sa > 12.0 && sb > 8.0 {
                sum_dhue += hue_dist(pa, pb);
                hue_n += 1.0;
            }
            n += 1.0;
        }
    }

    if n < 1.0 {
        return RegionScore {
            fidelity: 0.0,
            mean_sat_a: 0.0,
        };
    }

    let inv = 1.0 / n;
    let mu_a = sum_ya * inv;
    let mu_b = sum_yb * inv;
    let var_a = (sum_ya2 * inv - mu_a * mu_a).max(0.0);
    let var_b = (sum_yb2 * inv - mu_b * mu_b).max(0.0);
    let cov = sum_yayb * inv - mu_a * mu_b;

    let c1 = (0.01f64 * 255.0).powi(2);
    let c2 = (0.03f64 * 255.0).powi(2);
    let ssim = ((2.0 * mu_a * mu_b + c1) * (2.0 * cov + c2))
        / ((mu_a * mu_a + mu_b * mu_b + c1) * (var_a + var_b + c2));
    let ssim = ssim.clamp(0.0, 1.0);

    // Tighter ΔE map: JND ~2.3, mild wash ~5–8, obvious ~15+.
    let mean_de = sum_de * inv;
    let de_term = (1.0 - (mean_de / 18.0).clamp(0.0, 1.0)).clamp(0.0, 1.0);

    let sat_err = (sum_dsat * inv) / 255.0;
    let sat_term = (1.0 - (sat_err * 1.4).clamp(0.0, 1.0)).clamp(0.0, 1.0);

    let hue_err = if hue_n > 0.0 {
        (sum_dhue / hue_n) / std::f64::consts::PI
    } else {
        0.0
    };
    let hue_term = (1.0 - (hue_err * 1.6).clamp(0.0, 1.0)).clamp(0.0, 1.0);

    // Luma MAE term — catches banding/block edges SSIM can miss.
    let mae_y = (sum_abs_y * inv) / 255.0;
    let mae_term = (1.0 - (mae_y * 8.0).clamp(0.0, 1.0)).clamp(0.0, 1.0);

    let mean_sat_a = sum_sat_a * inv;
    let color_w = if mean_sat_a > 40.0 {
        0.40
    } else if mean_sat_a > 22.0 {
        0.34
    } else {
        0.26
    };
    let color = (0.52 * de_term + 0.28 * sat_term + 0.20 * hue_term).clamp(0.0, 1.0);
    let structure = (0.78 * ssim + 0.22 * mae_term).clamp(0.0, 1.0);
    let fidelity = ((1.0 - color_w) * structure + color_w * color).clamp(0.0, 1.0);

    RegionScore {
        fidelity,
        mean_sat_a,
    }
}

fn luma(p: [u8; 3]) -> f64 {
    0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64
}

fn sat(p: [u8; 3]) -> f64 {
    crate::formats::channel_sat(p[0], p[1], p[2])
}

fn hue_dist(a: [u8; 3], b: [u8; 3]) -> f64 {
    let ha = hue_angle(a);
    let hb = hue_angle(b);
    let mut d = (ha - hb).abs();
    if d > std::f64::consts::PI {
        d = 2.0 * std::f64::consts::PI - d;
    }
    d
}

fn hue_angle(p: [u8; 3]) -> f64 {
    let r = p[0] as f64;
    let g = p[1] as f64;
    let b = p[2] as f64;
    (r - g).atan2(2.0f64.mul_add(b, -(r + g)))
}

fn srgb_to_lab(p: [u8; 3]) -> [f64; 3] {
    let r = srgb_channel_to_linear(p[0]);
    let g = srgb_channel_to_linear(p[1]);
    let b = srgb_channel_to_linear(p[2]);

    let x = 0.4124564 * r + 0.3575761 * g + 0.1804375 * b;
    let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let z = 0.0193339 * r + 0.1191920 * g + 0.9503041 * b;

    let fx = lab_f(x / 0.95047);
    let fy = lab_f(y / 1.00000);
    let fz = lab_f(z / 1.08883);

    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// sRGB → linear for all 256 possible `u8` inputs.
///
/// The transfer function costs a `powf(2.4)` per channel, and `score_region`
/// runs it 6× per pixel (both images, 3 channels) across ~10–20 candidate
/// encodes per smart run. The domain is only 256 values, so the table is
/// **bit-identical** to computing it — see `lut_is_bit_identical`.
static SRGB_TO_LINEAR: std::sync::LazyLock<[f64; 256]> =
    std::sync::LazyLock::new(|| std::array::from_fn(|i| srgb_channel_to_linear_exact(i as u8)));

fn srgb_channel_to_linear_exact(c: u8) -> f64 {
    let c = c as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn srgb_channel_to_linear(c: u8) -> f64 {
    SRGB_TO_LINEAR[c as usize]
}

fn lab_f(t: f64) -> f64 {
    const DELTA: f64 = 6.0 / 29.0;
    if t > DELTA * DELTA * DELTA {
        t.cbrt()
    } else {
        t / (3.0 * DELTA * DELTA) + 4.0 / 29.0
    }
}

fn delta_e76(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dl = a[0] - b[0];
    let da = a[1] - b[1];
    let db = a[2] - b[2];
    (dl * dl + da * da + db * db).sqrt()
}

fn thumb(img: &DynamicImage, edge: u32) -> RgbImage {
    match scale_to_max_edge(img, edge, FilterType::Triangle) {
        Some(scaled) => scaled.to_rgb8(),
        None => img.to_rgb8(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};

    fn solid(c: [u8; 3]) -> DynamicImage {
        DynamicImage::ImageRgb8(RgbImage::from_fn(64, 64, |_, _| Rgb(c)))
    }

    #[test]
    fn identical_images_score_near_one() {
        let img = solid([120, 80, 40]);
        let s = score_images(&img, &img, ScoreMode::Full);
        assert!(s > 0.99, "identical score={s}");
    }

    #[test]
    fn greyed_copy_scores_worse_than_mild_shift() {
        let orig = solid([200, 80, 60]);
        let grey = solid([120, 120, 120]);
        let mild = solid([190, 85, 65]);
        let s_grey = score_images(&orig, &grey, ScoreMode::Full);
        let s_mild = score_images(&orig, &mild, ScoreMode::Full);
        assert!(
            s_mild > s_grey + 0.05,
            "mild={s_mild} should beat grey={s_grey}"
        );
    }

    #[test]
    fn worst_tile_catches_local_greying() {
        let orig = DynamicImage::ImageRgb8(RgbImage::from_fn(96, 96, |_, _| Rgb([200, 80, 60])));
        let patched = DynamicImage::ImageRgb8(RgbImage::from_fn(96, 96, |x, y| {
            if x < 32 && y < 32 {
                Rgb([120, 120, 120])
            } else {
                Rgb([200, 80, 60])
            }
        }));
        let mild = DynamicImage::ImageRgb8(RgbImage::from_fn(96, 96, |_, _| Rgb([190, 85, 65])));
        let s_patch = score_images(&orig, &patched, ScoreMode::Full);
        let s_mild = score_images(&orig, &mild, ScoreMode::Full);
        assert!(
            s_mild > s_patch,
            "uniform mild shift ({s_mild}) should beat local grey tile ({s_patch})"
        );
    }

    #[test]
    fn hue_shift_scores_worse_than_small_luma_shift() {
        let orig = solid([200, 90, 70]);
        let hue = solid([70, 200, 90]);
        let mild_luma = solid([185, 95, 75]);
        let s_hue = score_images(&orig, &hue, ScoreMode::Full);
        let s_mild = score_images(&orig, &mild_luma, ScoreMode::Full);
        assert!(
            s_mild > s_hue + 0.08,
            "mild luma ({s_mild}) should beat hue flip ({s_hue})"
        );
    }

    #[test]
    fn preview_reference_never_panics_in_full_scoring() {
        // The mode now travels with the reference, so a caller cannot pair a
        // Preview reference with the Full path and hit the missing detail thumb.
        let img = solid([120, 90, 60]);
        let reference = ScoreRef::from_image(&img, ScoreMode::Preview);
        assert_eq!(reference.mode(), ScoreMode::Preview);
        let s = score_against_ref(&reference, &img);
        assert!(s > 0.99, "score={s}");
    }

    #[test]
    fn lut_is_bit_identical_to_the_transfer_function() {
        // The LUT is only a legitimate optimisation if it changes no score at all.
        for i in 0..=255u8 {
            assert_eq!(
                srgb_channel_to_linear(i).to_bits(),
                srgb_channel_to_linear_exact(i).to_bits(),
                "LUT differs at {i}"
            );
        }
    }

    #[test]
    fn lab_delta_zero_for_same_color() {
        let c = [180u8, 100, 80];
        assert!(delta_e76(srgb_to_lab(c), srgb_to_lab(c)) < 1e-6);
    }

    #[test]
    fn lab_delta_large_for_grey_vs_vivid() {
        let de = delta_e76(srgb_to_lab([220, 60, 40]), srgb_to_lab([120, 120, 120]));
        assert!(de > 40.0, "ΔE grey vs vivid should be large, got {de}");
    }

    #[test]
    fn lower_quality_jpeg_scores_worse() {
        let orig = DynamicImage::ImageRgb8(RgbImage::from_fn(256, 192, |x, y| {
            let n = ((x.wrapping_mul(13) ^ y.wrapping_mul(7)) % 17) as u8;
            Rgb([
                (40 + x / 2).min(255) as u8 + n / 3,
                (80 + y / 2).min(255) as u8,
                (160u8).saturating_sub((x / 3) as u8),
            ])
        }));
        let mild = orig.resize_exact(240, 180, FilterType::Triangle);
        let mild = mild.resize_exact(256, 192, FilterType::Triangle);
        let harsh = orig.resize_exact(128, 96, FilterType::Triangle);
        let harsh = harsh.resize_exact(256, 192, FilterType::Triangle);
        let s_mild = score_images(&orig, &mild, ScoreMode::Full);
        let s_harsh = score_images(&orig, &harsh, ScoreMode::Full);
        assert!(
            s_mild > s_harsh + 0.01,
            "mild degrade ({s_mild}) should beat harsh ({s_harsh})"
        );
    }

    #[test]
    fn preview_mode_still_ranks_grey_worse() {
        let orig = solid([200, 80, 60]);
        let grey = solid([120, 120, 120]);
        let mild = solid([190, 85, 65]);
        let s_grey = score_images(&orig, &grey, ScoreMode::Preview);
        let s_mild = score_images(&orig, &mild, ScoreMode::Preview);
        assert!(s_mild > s_grey, "preview mild={s_mild} grey={s_grey}");
    }

    #[test]
    fn score_ref_matches_score_images_preview_and_full() {
        let orig = DynamicImage::ImageRgb8(RgbImage::from_fn(128, 96, |x, y| {
            Rgb([
                (40 + x / 2).min(255) as u8,
                (80 + y / 2).min(255) as u8,
                (160u8).saturating_sub((x / 3) as u8),
            ])
        }));
        let mild = DynamicImage::ImageRgb8(RgbImage::from_fn(128, 96, |x, y| {
            Rgb([
                (38 + x / 2).min(255) as u8,
                (82 + y / 2).min(255) as u8,
                (155u8).saturating_sub((x / 3) as u8),
            ])
        }));
        let grey = solid([120, 120, 120]);

        for mode in [ScoreMode::Preview, ScoreMode::Full] {
            let reference = ScoreRef::from_image(&orig, mode);
            for cand in [&orig, &mild, &grey] {
                let direct = score_images(&orig, cand, mode);
                let via_ref = score_against_ref(&reference, cand);
                assert!(
                    (direct - via_ref).abs() < 1e-12,
                    "mode={mode:?} direct={direct} via_ref={via_ref}"
                );
            }
        }
    }
}
