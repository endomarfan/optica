//! Album A/B tuner: optimize files, score vs originals, print aggregate metrics.
//!
//! Build with the `tune` feature:
//! ```bash
//! cargo build --release -p optica-cli --features tune --bin album_tune
//! ./target/release/album_tune /path/to/photos -q 75 -j 2 --label run
//! # Score already-encoded candidates (no re-encode):
//! ./target/release/album_tune /path/originals --candidates /path/out --label q52
//! ```
//!
//! Exit 0 always on success; metrics go to stdout (TSV summary + per-file).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use clap::Parser;
use image::GenericImageView;
use optica_core::{OptimizationConfig, Pipeline, eval};
use rayon::prelude::*;

#[derive(Parser)]
#[command(
    name = "album_tune",
    about = "Score smart optimization on a photo folder"
)]
struct Args {
    /// Input directory (recursive originals)
    input: PathBuf,

    /// If set, only score existing candidates (matched by file stem) — no encode
    #[arg(long)]
    candidates: Option<PathBuf>,

    /// Quality ceiling
    #[arg(short, long, default_value_t = 75)]
    quality: u8,

    /// Parallel files
    #[arg(short = 'j', long, default_value_t = 2)]
    threads: usize,

    /// Disable smart
    #[arg(long)]
    no_smart: bool,

    /// Optional label for this run (printed in summary)
    #[arg(long, default_value = "run")]
    label: String,

    /// Limit to first N files after sort (0 = all)
    #[arg(long, default_value_t = 0)]
    limit: usize,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let mut paths = collect_images(&args.input);
    paths.sort();
    if args.limit > 0 && paths.len() > args.limit {
        paths.truncate(args.limit);
    }
    if paths.is_empty() {
        anyhow::bail!("no images under {}", args.input.display());
    }

    let cand_index = args.candidates.as_ref().map(|root| index_by_stem(root));

    let pipeline = if cand_index.is_none() {
        let mut cfg = OptimizationConfig::default().with_quality(args.quality);
        cfg.smart = !args.no_smart;
        cfg.threads = 2;
        Some(Pipeline::new(cfg))
    } else {
        None
    };

    let tot_in = AtomicU64::new(0);
    let tot_out = AtomicU64::new(0);
    let ok = AtomicUsize::new(0);
    let fail = AtomicUsize::new(0);
    let score_p10_bucket = AtomicU64::new(0); // count below 0.94
    let score_p_bad = AtomicU64::new(0); // count below 0.92
    let t0 = Instant::now();

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(args.threads.max(1))
        .build()?;

    let results: Vec<_> = pool.install(|| {
        paths
            .par_iter()
            .map(|path| {
                let data = match std::fs::read(path) {
                    Ok(d) => d,
                    Err(e) => return Err((path.clone(), e.to_string())),
                };
                // Must match optimizer: bake EXIF orientation or rotated shots score ~0.1.
                let orig_img = match eval::load_oriented(&data) {
                    Ok(i) => i,
                    Err(e) => return Err((path.clone(), e.to_string())),
                };
                let start = Instant::now();
                let (out_bytes, bytes_out) = if let Some(ref cand_root) = args.candidates {
                    // Match by relative path (stem may collide across subfolders).
                    let rel = path.strip_prefix(&args.input).unwrap_or(path.as_path());
                    let mut cand_path = cand_root.join(rel);
                    if !cand_path.exists() {
                        // CLI may rewrite extension to .jpg
                        cand_path.set_extension("jpg");
                    }
                    if !cand_path.exists() {
                        // Fallback: same stem under any subfolder
                        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                        if let Some(p) = cand_index.as_ref().and_then(|idx| idx.get(stem)) {
                            cand_path = p.clone();
                        }
                    }
                    if !cand_path.exists() {
                        return Err((path.clone(), format!("no candidate for {}", rel.display())));
                    }
                    let buf = match std::fs::read(&cand_path) {
                        Ok(b) => b,
                        Err(e) => return Err((path.clone(), e.to_string())),
                    };
                    let n = buf.len() as u64;
                    (buf, n)
                } else {
                    let pipe = pipeline.as_ref().expect("pipeline");
                    let out = match pipe.optimize(&data, None) {
                        Ok(r) => r,
                        Err(e) => return Err((path.clone(), e.to_string())),
                    };
                    (out.data, out.optimized_size)
                };
                let score = eval::score_candidate(&orig_img, &out_bytes).unwrap_or(0.0);
                let (w, h) = orig_img.dimensions();
                Ok(Row {
                    path: path.clone(),
                    w,
                    h,
                    bytes_in: data.len() as u64,
                    bytes_out,
                    score,
                    ms: start.elapsed().as_millis() as u64,
                })
            })
            .collect()
    });

    println!("file\tbytes_in\tbytes_out\tsavings%\tscore\tms\twxh");
    let mut scores = Vec::new();
    for r in results {
        match r {
            Ok(row) => {
                ok.fetch_add(1, Ordering::Relaxed);
                tot_in.fetch_add(row.bytes_in, Ordering::Relaxed);
                tot_out.fetch_add(row.bytes_out, Ordering::Relaxed);
                if row.score < 0.94 {
                    score_p10_bucket.fetch_add(1, Ordering::Relaxed);
                }
                if row.score < 0.92 {
                    score_p_bad.fetch_add(1, Ordering::Relaxed);
                }
                scores.push(row.score);
                let sav = if row.bytes_in > 0 {
                    (1.0 - row.bytes_out as f64 / row.bytes_in as f64) * 100.0
                } else {
                    0.0
                };
                println!(
                    "{}\t{}\t{}\t{:.2}\t{:.5}\t{}\t{}x{}",
                    row.path.display(),
                    row.bytes_in,
                    row.bytes_out,
                    sav,
                    row.score,
                    row.ms,
                    row.w,
                    row.h
                );
            }
            Err((p, e)) => {
                fail.fetch_add(1, Ordering::Relaxed);
                eprintln!("FAIL {}\t{}", p.display(), e);
            }
        }
    }

    // total_cmp, not partial_cmp().unwrap(): a NaN score would panic here.
    scores.sort_by(f64::total_cmp);
    let n = scores.len().max(1);
    let mean = scores.iter().sum::<f64>() / n as f64;
    let p10 = scores.get(n / 10).copied().unwrap_or(0.0);
    let p50 = scores.get(n / 2).copied().unwrap_or(0.0);
    let worst = scores.first().copied().unwrap_or(0.0);
    let best = scores.last().copied().unwrap_or(0.0);
    let tin = tot_in.load(Ordering::Relaxed);
    let tout = tot_out.load(Ordering::Relaxed);
    let sav = if tin > 0 {
        (1.0 - tout as f64 / tin as f64) * 100.0
    } else {
        0.0
    };

    // Utility: high savings, high quality. Penalize low-tail scores hard.
    let tail_pen = score_p_bad.load(Ordering::Relaxed) as f64 * 2.5
        + score_p10_bucket.load(Ordering::Relaxed) as f64 * 0.8;
    let quality_term = mean.powi(2) * (0.55 + 0.45 * p10);
    let utility = sav * quality_term - tail_pen * 1.5;

    eprintln!();
    eprintln!("=== album_tune [{}] ===", args.label);
    eprintln!(
        "files: ok={} fail={}  time={:.1}s  threads={}",
        ok.load(Ordering::Relaxed),
        fail.load(Ordering::Relaxed),
        t0.elapsed().as_secs_f64(),
        args.threads
    );
    eprintln!(
        "size: {:.2} MB -> {:.2} MB  ({:.2}% smaller)",
        tin as f64 / 1e6,
        tout as f64 / 1e6,
        sav
    );
    eprintln!(
        "score: mean={:.4}  p10={:.4}  p50={:.4}  worst={:.4}  best={:.4}",
        mean, p10, p50, worst, best
    );
    eprintln!(
        "tail: n<0.94={}  n<0.92={}",
        score_p10_bucket.load(Ordering::Relaxed),
        score_p_bad.load(Ordering::Relaxed)
    );
    eprintln!("utility: {utility:.3}  (higher=better; savings×quality − tail penalties)");
    println!(
        "SUMMARY\tlabel={}\tok={}\tfail={}\tmb_in={:.3}\tmb_out={:.3}\tsavings={:.3}\tmean={:.5}\tp10={:.5}\tp50={:.5}\tworst={:.5}\tutility={:.3}\tms={}",
        args.label,
        ok.load(Ordering::Relaxed),
        fail.load(Ordering::Relaxed),
        tin as f64 / 1e6,
        tout as f64 / 1e6,
        sav,
        mean,
        p10,
        p50,
        worst,
        utility,
        t0.elapsed().as_millis()
    );

    Ok(())
}

struct Row {
    path: PathBuf,
    w: u32,
    h: u32,
    bytes_in: u64,
    bytes_out: u64,
    score: f64,
    ms: u64,
}

fn index_by_stem(root: &Path) -> std::collections::HashMap<String, PathBuf> {
    let mut map = std::collections::HashMap::new();
    for p in collect_images(root) {
        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
            map.entry(stem.to_string()).or_insert(p);
        }
    }
    map
}

fn collect_images(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let walk = walkdir(root);
    for p in walk {
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if matches!(
            ext.as_str(),
            "jpg" | "jpeg" | "png" | "webp" | "heic" | "heif" | "avif"
        ) {
            out.push(p);
        }
    }
    out
}

fn walkdir(root: &Path) -> Vec<PathBuf> {
    let mut stack = vec![root.to_path_buf()];
    let mut files = Vec::new();
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                files.push(p);
            }
        }
    }
    files
}
