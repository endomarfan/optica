//! Benchmarks for the paths that actually cost time.
//!
//! The previous version timed a 1×1 white PNG, which exercised neither the
//! decoder, the content analysis, nor the perceptual search — it could not have
//! detected any regression in the real hot path.

use criterion::{Criterion, black_box, criterion_group, criterion_main};
use optica_core::{ImageFormat, OptimizationConfig, Pipeline};

/// Realistic camera-like photo: enough entropy that lossless coding is useless
/// and the quality search has to work.
const PHOTO: &[u8] = include_bytes!("../../core/tests/fixtures/photo_large.png");
/// Flat UI artwork — drives the palette / lossless branch instead.
const GRAPHIC: &[u8] = include_bytes!("../../core/tests/fixtures/graphic_ui.png");

fn pipeline(smart: bool) -> Pipeline {
    let mut cfg = OptimizationConfig::default()
        .with_quality(75)
        .with_smart(smart);
    // Fixed width so numbers are comparable across machines.
    cfg.threads = 2;
    Pipeline::new(cfg)
}

fn bench_photo(c: &mut Criterion) {
    let mut g = c.benchmark_group("photo");
    g.sample_size(10);

    let fixed = pipeline(false);
    for (name, format) in [
        ("fixed_q75_jpeg", ImageFormat::JPEG),
        ("fixed_q75_webp", ImageFormat::WebP),
    ] {
        g.bench_function(name, |b| {
            b.iter(|| black_box(fixed.optimize(black_box(PHOTO), Some(format))).ok())
        });
    }

    // The dominant real-world cost: decode + analyse + binary search + climb.
    let smart = pipeline(true);
    g.bench_function("smart_q75_jpeg", |b| {
        b.iter(|| black_box(smart.optimize(black_box(PHOTO), Some(ImageFormat::JPEG))).ok())
    });

    g.finish();
}

fn bench_graphic(c: &mut Criterion) {
    let mut g = c.benchmark_group("graphic");
    g.sample_size(20);
    let smart = pipeline(true);
    g.bench_function("smart_auto_png", |b| {
        b.iter(|| black_box(smart.optimize(black_box(GRAPHIC), None)).ok())
    });
    g.finish();
}

fn bench_scoring(c: &mut Criterion) {
    // Isolates the perceptual metric, which the LUT change targets.
    let mut g = c.benchmark_group("score");
    let original = optica_core::eval::load_oriented(PHOTO).expect("decode fixture");
    let candidate = pipeline(false)
        .optimize(PHOTO, Some(ImageFormat::JPEG))
        .expect("encode candidate")
        .data;

    g.bench_function("score_candidate_full", |b| {
        b.iter(|| {
            black_box(optica_core::eval::score_candidate(
                black_box(&original),
                black_box(&candidate),
            ))
        })
    });
    g.finish();
}

criterion_group!(benches, bench_photo, bench_graphic, bench_scoring);
criterion_main!(benches);
