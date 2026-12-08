//! Smart optimization: quality search within a **single** output format.
//!
//! Format is fixed by the caller, with one auto remount: **photo PNG → WebP**
//! (lossless PNG barely shrinks camera photos; forced `-f png` keeps PNG).
//! Smart then searches quality only (plus lossless probes for graphics/alpha).
//!
//! **Lossy search (JPEG/WebP):**
//! 1. Binary-search quality on a ~800px preview (`ScoreMode::Preview`).
//! 2. Full-res encode + climb if the multi-scale gate fails (`ScoreMode::Full`).
//! 3. Optional one-step lower probe when score has headroom.
//!
//! Gates/floors/chroma: [`crate::policy::QualityPolicy`].

pub(crate) mod score;

use std::time::Instant;

use image::imageops::FilterType;

use crate::config::{CompressionMode, OptimizationConfig};
use crate::error::Result;
use crate::format::ImageFormat;
use crate::formats::{
    ContentKind, ContentProfile, apply_glitch, apply_max_edge, encode_format,
    encode_jpeg_with_profile, encode_png_with_profile, encode_webp_with_profile, is_16_bit,
    load_oriented, optimize_png, scale_to_max_edge,
};
use crate::pipeline::results::{OptimizationResult, prefer_smaller_stripped};
use crate::policy::QualityPolicy;
use score::{ScoreMode, ScoreRef, score_candidate_ref};

#[derive(Debug, Clone)]
struct Candidate {
    format: ImageFormat,
    data: Vec<u8>,
    quality: Option<u8>,
    /// `None` = not perceptually scored (encoder path without a decoder).
    score: Option<f64>,
    lossless: bool,
}

/// Smart optimize within `target` format (after optional auto remount).
///
/// `keep_source`: true when the user did not force another format (auto/keep).
/// Enables never-inflate back to original bytes when we fail to shrink.
pub(crate) fn optimize_smart(
    data: &[u8],
    input_format: ImageFormat,
    target: ImageFormat,
    keep_source: bool,
    config: &OptimizationConfig,
    glitch: bool,
    start: Instant,
) -> Result<OptimizationResult> {
    let mut image = load_oriented(data)?;

    if glitch {
        apply_glitch(&mut image);
    }

    image = apply_max_edge(image, config.max_edge);

    let profile = ContentProfile::analyze(&image);
    let policy = QualityPolicy::web();
    let base_min = policy.min_score(config.quality, &profile);

    // Auto photo-PNG barely compresses lossless — remount to WebP once, then
    // single-format search. Forced `-f png` keeps target PNG (`keep_source=false`).
    let remount_photo_png = keep_source
        && !glitch
        && !is_16_bit(&image)
        && matches!(target, ImageFormat::PNG)
        && matches!(profile.kind, ContentKind::Photo);
    let target = if remount_photo_png {
        ImageFormat::WebP
    } else {
        target
    };
    let min_score = if remount_photo_png {
        policy.cross_format_min_score(base_min)
    } else {
        base_min
    };

    tracing::debug!(
        "smart: {:?}→{:?} kind={:?} unique≈{} alpha={} chroma={:.0}% sat={:.1} min_score={min_score:.3} keep_source={keep_source} remount={remount_photo_png}",
        input_format,
        target,
        profile.kind,
        profile.unique_colors,
        profile.has_alpha,
        profile.chroma_fraction * 100.0,
        profile.mean_saturation,
    );

    let mut candidates: Vec<Candidate> = Vec::with_capacity(4);

    probe_lossless(
        &mut candidates,
        LosslessProbe {
            data,
            image: &image,
            input_format,
            target,
            config,
            profile: &profile,
            glitch,
        },
    );

    // An explicit Lossless request is a user instruction, not a hint: the lossy
    // search would silently overwrite the mode and ship a lossy file.
    let lossless_requested = match target {
        ImageFormat::JPEG => matches!(config.jpeg.mode, CompressionMode::Lossless),
        ImageFormat::WebP => matches!(config.webp.mode, CompressionMode::Lossless),
        ImageFormat::PNG => matches!(config.png.mode, CompressionMode::Lossless),
        ImageFormat::AVIF => matches!(config.avif.mode, CompressionMode::Lossless),
        ImageFormat::HEIC => false,
    };

    let try_lossy = !lossless_requested
        && (matches!(profile.kind, ContentKind::Photo) || !profile.has_alpha || !keep_source);

    if try_lossy
        && let Some(c) = lossy_candidate(&image, target, config, min_score, &profile, policy)
    {
        candidates.push(c);
    }

    if candidates.is_empty() {
        let mut buf = encode_format(&image, target, config)?;
        if !glitch && target == input_format && config.max_edge.is_none() {
            buf = prefer_smaller_stripped(data, buf, config.preserve_metadata);
        }
        return Ok(OptimizationResult::new(
            input_format,
            target,
            data.len() as u64,
            buf,
            start.elapsed().as_millis() as u64,
        ));
    }

    let best = pick_best(&candidates, min_score);
    let mut buffer = best.data.clone();
    let mut out_fmt = best.format;

    if !glitch && best.format == input_format && config.max_edge.is_none() {
        buffer = prefer_smaller_stripped(data, buffer, config.preserve_metadata);
    }

    // Never re-emit HEIC (decode-only); other formats may fall back to original
    // bytes. A requested resize is an instruction, not an optimisation — never
    // discard it by handing back the full-size original.
    if !glitch
        && keep_source
        && config.max_edge.is_none()
        && input_format.is_output_format()
        && (buffer.len() as u64) >= data.len() as u64
    {
        buffer = prefer_smaller_stripped(data, Vec::new(), config.preserve_metadata);
        out_fmt = input_format;
    }

    tracing::debug!(
        "smart: picked {:?} q={:?} score={:?} {} bytes ({} candidates)",
        out_fmt,
        best.quality,
        best.score,
        buffer.len(),
        candidates.len()
    );

    Ok(OptimizationResult::new(
        input_format,
        out_fmt,
        data.len() as u64,
        buffer,
        start.elapsed().as_millis() as u64,
    ))
}

struct LosslessProbe<'a> {
    data: &'a [u8],
    image: &'a image::DynamicImage,
    input_format: ImageFormat,
    target: ImageFormat,
    config: &'a OptimizationConfig,
    profile: &'a ContentProfile,
    glitch: bool,
}

fn probe_lossless(candidates: &mut Vec<Candidate>, p: LosslessProbe<'_>) {
    let want = matches!(p.profile.kind, ContentKind::Graphic) || p.profile.has_alpha;
    if !want {
        return;
    }

    if p.target == ImageFormat::PNG {
        if p.input_format == ImageFormat::PNG && !p.glitch {
            if let Ok(r) = optimize_png(p.data, ImageFormat::PNG, p.config, false) {
                candidates.push(Candidate {
                    format: ImageFormat::PNG,
                    data: r.data,
                    quality: None,
                    score: Some(1.0),
                    lossless: true,
                });
            }
        } else if let Ok(buf) = encode_png_with_profile(p.image, p.config, p.profile) {
            candidates.push(Candidate {
                format: ImageFormat::PNG,
                data: buf,
                quality: None,
                score: Some(1.0),
                lossless: true,
            });
        }
    }

    if p.target == ImageFormat::WebP {
        let mut cfg = p.config.clone();
        cfg.webp.mode = CompressionMode::Lossless;
        cfg.webp.method = cfg.webp.method.min(4);
        if let Ok(buf) = encode_webp_with_profile(p.image, &cfg, p.profile) {
            candidates.push(Candidate {
                format: ImageFormat::WebP,
                data: buf,
                quality: None,
                score: Some(1.0),
                lossless: true,
            });
        }
    }

    // Lossless AVIF ≈ ravif at quality 100 — often beats lossless WebP on
    // gradients at similar size; probe it alongside (score 1.0, lossless).
    if p.target == ImageFormat::AVIF {
        #[cfg(feature = "avif")]
        {
            use crate::formats::encode_avif_with_profile;
            let mut cfg = p.config.clone();
            cfg.avif.mode = CompressionMode::Lossless;
            if let Ok(buf) = encode_avif_with_profile(p.image, &cfg, p.profile) {
                candidates.push(Candidate {
                    format: ImageFormat::AVIF,
                    data: buf,
                    quality: None,
                    score: Some(1.0),
                    lossless: true,
                });
            }
        }
    }
}

fn lossy_candidate(
    image: &image::DynamicImage,
    target: ImageFormat,
    config: &OptimizationConfig,
    min_score: f64,
    profile: &ContentProfile,
    policy: QualityPolicy,
) -> Option<Candidate> {
    match target {
        ImageFormat::JPEG => binary_search_lossy(
            image,
            ImageFormat::JPEG,
            config,
            min_score,
            profile,
            policy,
            encode_jpeg_with_profile,
        ),
        ImageFormat::WebP => binary_search_lossy(
            image,
            ImageFormat::WebP,
            config,
            min_score,
            profile,
            policy,
            encode_webp_with_profile,
        ),
        ImageFormat::AVIF => {
            #[cfg(feature = "avif")]
            {
                use crate::formats::encode_avif_with_profile;
                binary_search_lossy(
                    image,
                    ImageFormat::AVIF,
                    config,
                    min_score,
                    profile,
                    policy,
                    encode_avif_with_profile,
                )
            }
            #[cfg(not(feature = "avif"))]
            {
                // No decoder → cannot score candidates; single encode, unscored.
                encode_format(image, ImageFormat::AVIF, config)
                    .ok()
                    .map(|buf| Candidate {
                        format: ImageFormat::AVIF,
                        data: buf,
                        quality: Some(config.quality),
                        score: None,
                        lossless: false,
                    })
            }
        }
        ImageFormat::PNG | ImageFormat::HEIC => None,
    }
}

fn binary_search_lossy<F>(
    image: &image::DynamicImage,
    format: ImageFormat,
    config: &OptimizationConfig,
    min_score: f64,
    profile: &ContentProfile,
    policy: QualityPolicy,
    encode: F,
) -> Option<Candidate>
where
    F: Fn(&image::DynamicImage, &OptimizationConfig, &ContentProfile) -> Result<Vec<u8>>,
{
    // `-q` is the user's ceiling. Clamping it up to 40 made every request below
    // 40 produce byte-identical output, so `-q 10` silently meant `-q 40`.
    let hi = config.quality.clamp(1, 100);
    let q_floor = policy.quality_floor(profile).min(hi);

    // CatmullRom keeps edges/chroma better than Triangle for preview search.
    let preview = scale_to_max_edge(image, policy.search_edge(), FilterType::CatmullRom);
    let search_img = preview.as_ref().unwrap_or(image);

    let mut cfg = config.clone();
    cfg.jpeg.mode = CompressionMode::VisuallyLossless;
    cfg.webp.mode = CompressionMode::VisuallyLossless;
    if format == ImageFormat::WebP {
        cfg.webp.method = config.webp.method.min(3);
    }

    // --- Phase 1: binary search on preview (ScoreMode::Preview) ---
    let preview_min = policy.preview_min_score(min_score);
    let preview_ref = ScoreRef::from_image(search_img, ScoreMode::Preview);
    cfg.quality = hi;
    let hi_buf = encode(search_img, &cfg, profile).ok()?;
    let hi_score = score_candidate_ref(&preview_ref, &hi_buf).unwrap_or(0.0);
    let mut best_q = hi;

    if hi_score >= preview_min {
        let mut lo = q_floor;
        let mut hi_q = hi;
        while lo < hi_q {
            let mid = lo + (hi_q - lo) / 2;
            cfg.quality = mid;
            let Ok(buf) = encode(search_img, &cfg, profile) else {
                lo = mid.saturating_add(1);
                continue;
            };
            let sc = score_candidate_ref(&preview_ref, &buf).unwrap_or(0.0);
            if sc >= preview_min {
                best_q = mid;
                hi_q = mid;
            } else {
                lo = mid.saturating_add(1);
            }
        }
    }

    tracing::debug!(
        "smart search: {format:?} preview_q={best_q} floor={q_floor} preview_hi={hi_score:.4} preview_min={preview_min:.3} full_min={min_score:.3}"
    );

    // --- Phase 2: full-res at best_q; climb if gate fails ---
    if format == ImageFormat::WebP {
        cfg.webp.method = config.webp.method.clamp(0, 6);
    }

    let full_ref = ScoreRef::from_image(image, ScoreMode::Full);
    let climb_step = policy.climb_step();
    let climb_max = policy.climb_max_steps();
    let mut best: Option<Candidate> = None;
    let mut q = best_q;

    for step in 0..=climb_max {
        let try_q = best_q.saturating_add(step * climb_step).min(hi);
        if step > 0 && try_q == q {
            break;
        }
        q = try_q;
        cfg.quality = q;
        let Ok(buf) = encode(image, &cfg, profile) else {
            continue;
        };
        let sc = score_candidate_ref(&full_ref, &buf).unwrap_or(0.0);
        let cand = Candidate {
            format,
            data: buf,
            quality: Some(q),
            score: Some(sc),
            lossless: false,
        };
        if sc >= min_score {
            best = Some(cand);
            break;
        }
        // Prefer higher quality among failing attempts (last = highest q in climb).
        best = Some(cand);
    }

    // The stepped climb tops out at `best_q + climb_max * climb_step`, which can
    // sit far below the user's ceiling. Shipping a candidate that fails the gate
    // when more quality was explicitly allowed is the wrong trade — make one
    // last attempt at the ceiling itself.
    let gate_unmet_below_ceiling = best.as_ref().is_some_and(|c| {
        c.score.is_some_and(|s| s < min_score) && c.quality.is_some_and(|bq| bq < hi)
    });
    if gate_unmet_below_ceiling {
        cfg.quality = hi;
        if let Ok(buf) = encode(image, &cfg, profile) {
            let sc = score_candidate_ref(&full_ref, &buf).unwrap_or(0.0);
            if best.as_ref().is_none_or(|c| sc > c.score.unwrap_or(0.0)) {
                best = Some(Candidate {
                    format,
                    data: buf,
                    quality: Some(hi),
                    score: Some(sc),
                    lossless: false,
                });
            }
        }
    }

    let mut best = best?;

    // --- Phase 3: one step down only with headroom above the gate (protects color) ---
    let probe_down = policy.probe_down();
    let probe_margin = policy.probe_margin();
    if best.score.is_some_and(|s| s >= min_score + probe_margin)
        && let Some(bq) = best.quality
        && bq > q_floor.saturating_add(probe_down)
    {
        let lo_q = bq.saturating_sub(probe_down).max(q_floor);
        cfg.quality = lo_q;
        if let Ok(buf) = encode(image, &cfg, profile) {
            let sc = score_candidate_ref(&full_ref, &buf).unwrap_or(0.0);
            // Require still clearing the gate and a real size win.
            if sc >= min_score && buf.len() < best.data.len() {
                best = Candidate {
                    format,
                    data: buf,
                    quality: Some(lo_q),
                    score: Some(sc),
                    lossless: false,
                };
            }
        }
    }

    Some(best)
}

fn pick_best(candidates: &[Candidate], min_score: f64) -> &Candidate {
    // Prefer perceptually valid or lossless; fall back to anything if none pass.
    let valid: Vec<&Candidate> = candidates
        .iter()
        .filter(|c| {
            c.lossless
                || c.score.is_some_and(|s| s >= min_score)
                // Unscored (AVIF): only alone or as last resort in fallback pool.
                || (c.score.is_none() && candidates.len() == 1)
        })
        .collect();

    let pool: Vec<&Candidate> = if valid.is_empty() {
        candidates.iter().collect()
    } else {
        valid
    };

    pool.into_iter()
        .min_by(|a, b| {
            a.data.len().cmp(&b.data.len()).then_with(|| {
                // Higher score wins ties; unscored sorts last among equals.
                let sa = a.score.unwrap_or(-1.0);
                let sb = b.score.unwrap_or(-1.0);
                sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
            })
        })
        .expect("non-empty candidates")
}
