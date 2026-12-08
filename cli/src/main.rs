use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use clap::{Parser, ValueEnum};
use optica_core::{HdrMode, ImageFormat, OptimizationConfig, OptimizationResult, Pipeline};
use rayon::prelude::*;

#[derive(Debug, Clone, ValueEnum)]
#[allow(clippy::upper_case_acronyms)]
#[clap(rename_all = "lowercase")]
enum FormatArg {
    Auto,
    Png,
    Jpeg,
    Webp,
    Avif,
}

#[derive(Debug, Clone, ValueEnum)]
#[clap(rename_all = "lowercase")]
enum HdrModeArg {
    Auto,
    Passthrough,
    Reencode,
    Sdr,
}

impl From<HdrModeArg> for HdrMode {
    fn from(v: HdrModeArg) -> Self {
        match v {
            HdrModeArg::Auto => HdrMode::Auto,
            HdrModeArg::Passthrough => HdrMode::Passthrough,
            HdrModeArg::Reencode => HdrMode::Reencode,
            HdrModeArg::Sdr => HdrMode::Sdr,
        }
    }
}

#[derive(Parser)]
#[command(
    name = "optica",
    version,
    about = "Local image optimizer (JPEG / PNG / WebP / AVIF; HEIC input). Auto keeps source format (HEIC→JPEG).",
    // `optica` with no args → full help (not “required arguments” error)
    arg_required_else_help = true,
)]
struct Args {
    /// Input files or directories
    #[arg(required = true)]
    inputs: Vec<PathBuf>,

    /// Quality 1-100 (also ceiling for smart quality search)
    #[arg(short, long, value_parser = clap::value_parser!(u8).range(1..=100))]
    quality: Option<u8>,

    /// Enable lossless modes where applicable
    #[arg(long)]
    lossless: bool,

    /// Recursively process directories
    #[arg(short, long)]
    recursive: bool,

    /// Output directory (filename derived from source; preserves relative folder structure when possible)
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Number of parallel files (default: auto — lower when smart+full-res)
    #[arg(short = 'j', long)]
    threads: Option<usize>,

    /// Output format (auto = same as each source file)
    #[arg(short = 'f', long, default_value = "auto")]
    format: FormatArg,

    /// Enable smart quality search (default: on, TinyPNG-style)
    #[arg(long)]
    smart: bool,

    /// Fixed quality only — skip perceptual search (faster)
    #[arg(long, conflicts_with = "smart")]
    no_smart: bool,

    /// Apple / ISO gain-map HDR: auto (SDR convert until reencode ships), passthrough, reencode, sdr
    #[arg(long, value_enum)]
    hdr: Option<HdrModeArg>,

    /// Downscale longest edge to at most N pixels (e.g. 1920). Not quality — real resize.
    #[arg(long)]
    max_edge: Option<u32>,

    /// Path to optica.toml (then OPTICA_CONFIG, then ./optica.toml if present)
    #[arg(short = 'c', long)]
    config: Option<PathBuf>,

    /// Less stderr noise (summary only)
    #[arg(long, short = 'Q')]
    quiet: bool,

    /// Machine-readable output: one JSON object per file on stdout, then a summary.
    /// Human progress still goes to stderr. Exit code stays 0 only when all files land.
    #[arg(long)]
    json: bool,
}

fn main() -> anyhow::Result<()> {
    // Line-buffer stderr so progress shows up immediately in terminals/pipes.
    let _ = std::io::stderr().flush();

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(io::stderr)
        .init();

    let args = Args::parse();

    let mut config = load_config(args.config.as_deref(), args.quiet)?;

    if let Some(q) = args.quality {
        config = config.with_quality(q);
    }
    if args.lossless {
        config = config.with_lossless();
    }
    if args.smart {
        config = config.with_smart(true);
    }
    if args.no_smart {
        config = config.with_smart(false);
    }
    if let Some(hdr) = args.hdr {
        config = config.with_hdr(hdr.into());
    }
    if let Some(edge) = args.max_edge {
        config = config.with_max_edge(Some(edge));
    }
    if let Some(threads) = args.threads {
        config.threads = threads.max(1);
    }

    let target_format = match args.format {
        FormatArg::Auto => None,
        FormatArg::Png => Some(ImageFormat::PNG),
        FormatArg::Jpeg => Some(ImageFormat::JPEG),
        FormatArg::Webp => Some(ImageFormat::WebP),
        FormatArg::Avif => Some(ImageFormat::AVIF),
    };

    let Inputs {
        paths,
        roots,
        skipped,
    } = collect_inputs(&args.inputs, args.recursive);
    for path in &skipped {
        if args.json {
            println!(
                "{}",
                serde_json::json!({
                    "file": path.display().to_string(),
                    "ok": false,
                    "skipped": true,
                    "error": "not a supported image",
                })
            );
        } else {
            eprintln!("skipped (not a supported image): {}", path.display());
        }
    }
    let total = paths.len();
    if total == 0 {
        if args.json {
            println!(
                "{}",
                serde_json::json!({
                    "summary": {
                        "files": 0,
                        "ok": 0,
                        "errors": 0,
                        "bytes_in": 0,
                        "bytes_out": 0,
                        "savings_percent": 0.0,
                        "duration_ms": 0,
                    }
                })
            );
        } else {
            eprintln!("No images found.");
        }
        // Silently exiting 0 makes scripts believe the work happened.
        return Err(anyhow::anyhow!(
            "no supported images among {} input(s)",
            args.inputs.len()
        ));
    }

    // Never write onto one of our own inputs (`-o` at the input directory used
    // to overwrite the originals in place). Hold both the lexical key (matches
    // how output paths are compared) and the canonical one (catches symlinks).
    let input_set: std::collections::HashSet<PathBuf> = paths
        .iter()
        .flat_map(|p| [target_key(p), canonical_key(p)])
        .collect();

    // Smart + full resolution is heavy (RAM + CPU). Cap concurrent files unless user set -j.
    let file_threads = if let Some(t) = args.threads {
        t.max(1)
    } else if config.smart && config.max_edge.is_none() {
        2 // avoid looking "frozen" and thrashing RAM
    } else if config.smart {
        4
    } else {
        config.threads.max(1)
    };

    if !args.quiet && !args.json {
        eprintln!("optica: {total} file(s)");
        eprintln!(
            "  smart={}  max_edge={:?}  parallel_files={file_threads}  quality={}",
            config.smart, config.max_edge, config.quality
        );
        if config.smart && config.max_edge.is_none() {
            eprintln!("  note: full-res smart ≈ 5–15s per photo. First line may take a while.");
            eprintln!(
                "  tip:  --max-edge 1920  (faster, smaller)  or  --no-smart  (faster, fixed q)"
            );
        }
        eprintln!();
        let _ = io::stderr().flush();
    }

    // Keep internal smart pool small (uses rayon::join).
    let mut file_config = config.clone();
    file_config.threads = 2;
    let pipeline = Pipeline::new(file_config);

    let started = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let total_in = AtomicU64::new(0);
    let total_out = AtomicU64::new(0);
    let ok_count = AtomicUsize::new(0);
    let err_count = AtomicUsize::new(0);
    let reserved_outputs = Mutex::new(std::collections::HashSet::<PathBuf>::new());
    let start = Instant::now();

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(file_threads)
        .build()
        .expect("thread pool");

    pool.install(|| {
        paths.par_iter().for_each(|path| {
            let name = path.display().to_string();
            let short = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| name.clone());

            let s = started.fetch_add(1, Ordering::Relaxed) + 1;
            if !args.quiet && !args.json {
                eprint!("… [{s}/{total}] start  {short}\r");
                let _ = io::stderr().flush();
            }

            let file_start = Instant::now();
            // A panic inside a C encoder must cost one file, not the whole run:
            // unwinding out of `for_each` aborts every other worker and the
            // summary with it.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                pipeline.optimize_file(path, target_format)
            }))
            .unwrap_or_else(|_| {
                Err(optica_core::OpticaError::Encode(
                    "encoder panicked while processing this file".into(),
                ))
            });

            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            let ms = file_start.elapsed().as_millis();
            let elapsed = start.elapsed().as_secs_f64();
            let rate = n as f64 / elapsed.max(0.001);
            let eta = if rate > 0.0 {
                ((total - n) as f64 / rate).ceil() as u64
            } else {
                0
            };

            match result {
                Ok(opt) => {
                    let out_path = resolve_out_path(
                        path,
                        &opt,
                        &args.output,
                        &roots,
                        &reserved_outputs,
                        &input_set,
                    );
                    if let Some(parent) = out_path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    match std::fs::write(&out_path, &opt.data) {
                        Ok(()) => {
                            // Count bytes only for files that actually landed.
                            total_in.fetch_add(opt.original_size, Ordering::Relaxed);
                            total_out.fetch_add(opt.optimized_size, Ordering::Relaxed);
                            ok_count.fetch_add(1, Ordering::Relaxed);
                            if args.json {
                                println!(
                                    "{}",
                                    serde_json::json!({
                                        "file": name,
                                        "ok": true,
                                        "original_format": opt.original_format.to_string(),
                                        "output_format": opt.output_format.to_string(),
                                        "bytes_in": opt.original_size,
                                        "bytes_out": opt.optimized_size,
                                        "savings_percent": opt.savings_percent,
                                        "duration_ms": ms,
                                        "output": out_path.display().to_string(),
                                    })
                                );
                            } else if !args.quiet {
                                eprintln!(
                                    "[{n}/{total}] + {short}: {} → {}  {} → {} ({:.0}%  {ms}ms  ETA {eta}s)  {}",
                                    opt.original_format,
                                    opt.output_format,
                                    format_size(opt.original_size),
                                    format_size(opt.optimized_size),
                                    opt.savings_percent,
                                    out_path.display()
                                );
                            }
                        }
                        Err(e) => {
                            err_count.fetch_add(1, Ordering::Relaxed);
                            if args.json {
                                println!(
                                    "{}",
                                    serde_json::json!({
                                        "file": name,
                                        "ok": false,
                                        "error": format!("save failed: {e}"),
                                        "duration_ms": ms,
                                    })
                                );
                            } else {
                                eprintln!("[{n}/{total}] ! save {short}: {e}");
                            }
                        }
                    }
                }
                Err(e) => {
                    err_count.fetch_add(1, Ordering::Relaxed);
                    if args.json {
                        println!(
                            "{}",
                            serde_json::json!({
                                "file": name,
                                "ok": false,
                                "error": e.to_string(),
                                "duration_ms": ms,
                            })
                        );
                    } else {
                        eprintln!("[{n}/{total}] ! {short}: {e}");
                    }
                }
            }
            if !args.quiet && !args.json {
                let _ = io::stderr().flush();
            }
        });
    });

    let elapsed = start.elapsed();
    let tin = total_in.load(Ordering::Relaxed);
    let tout = total_out.load(Ordering::Relaxed);
    let ok = ok_count.load(Ordering::Relaxed);
    let err = err_count.load(Ordering::Relaxed);
    let savings = if tin > 0 {
        ((tin.saturating_sub(tout)) as f64 / tin as f64) * 100.0
    } else {
        0.0
    };

    if args.json {
        println!(
            "{}",
            serde_json::json!({
                "summary": {
                    "files": total,
                    "ok": ok,
                    "errors": err,
                    "bytes_in": tin,
                    "bytes_out": tout,
                    "savings_percent": savings,
                    "duration_ms": elapsed.as_millis(),
                }
            })
        );
    } else {
        println!();
        println!("=== Optica Results ===");
        println!(
            "  Total: {} -> {} ({:.1}% smaller)",
            format_size(tin),
            format_size(tout),
            savings
        );
        println!("  OK: {ok}  errors: {err}");
        println!(
            "  Time: {:.1}s ({:.0} ms/file avg)",
            elapsed.as_secs_f64(),
            elapsed.as_millis() as f64 / ok.max(1) as f64
        );
        if let Some(dir) = &args.output {
            println!("  Output: {}", dir.display());
        }
        println!();
    }

    // Exit non-zero when anything failed, so `optica ... && deploy` is safe.
    if err > 0 {
        return Err(anyhow::anyhow!(
            "{err} of {total} file(s) failed (see messages above)"
        ));
    }
    Ok(())
}

/// Where to write one result.
///
/// Two guarantees, both of which were missing and both of which lost data:
///  * the output never lands on **any** input path (`-o` pointing at the input
///    directory used to overwrite the sources in place), and
///  * two inputs never resolve to the same output (`a.png` + `a.jpg` with
///    `-f webp` used to race for `a.webp`, and one silently won).
fn resolve_out_path(
    src_path: &Path,
    result: &OptimizationResult,
    output_dir: &Option<PathBuf>,
    roots: &[PathBuf],
    reserved: &Mutex<std::collections::HashSet<PathBuf>>,
    inputs: &std::collections::HashSet<PathBuf>,
) -> PathBuf {
    let ext = result.output_format.extension();

    let base = match output_dir {
        Some(dir) => {
            let rel = roots
                .iter()
                .find_map(|root| src_path.strip_prefix(root).ok())
                .map(Path::to_path_buf);
            match rel {
                Some(r) => {
                    let mut p = dir.join(r);
                    p.set_extension(ext);
                    p
                }
                None => {
                    let stem = file_stem_or(src_path, "out");
                    dir.join(format!("{stem}.{ext}"))
                }
            }
        }
        None => {
            let stem = file_stem_or(src_path, "out");
            let parent = src_path.parent().unwrap_or_else(|| Path::new("."));
            parent.join(format!("{stem}_opt.{ext}"))
        }
    };

    reserve_unique(base, ext, reserved, inputs)
}

fn file_stem_or(path: &Path, fallback: &str) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| fallback.into())
}

/// Identity for a path that may not exist yet.
///
/// Purely lexical on purpose: anything that touches the filesystem changes
/// answer as soon as a worker creates the output directory, which would make
/// two reservations for the same file compare unequal.
fn target_key(path: &Path) -> PathBuf {
    use std::path::Component;

    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };

    let mut out = PathBuf::new();
    for comp in absolute.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Claim a free path: skip anything already claimed by another worker and
/// anything that is one of our own inputs.
fn reserve_unique(
    base: PathBuf,
    ext: &str,
    reserved: &Mutex<std::collections::HashSet<PathBuf>>,
    inputs: &std::collections::HashSet<PathBuf>,
) -> PathBuf {
    let dir = base.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = file_stem_or(&base, "out");

    // Poisoned only if another worker panicked mid-reservation; the set itself
    // stays consistent, so recovering beats aborting the whole run.
    let mut guard = reserved.lock().unwrap_or_else(|e| e.into_inner());
    let mut candidate = base;
    let mut n = 1u32;
    loop {
        let key = target_key(&candidate);
        if !guard.contains(&key) && !inputs.contains(&key) {
            guard.insert(key);
            return candidate;
        }
        candidate = dir.join(format!("{stem}_{n}.{ext}"));
        n += 1;
    }
}

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "avif", "heic", "heif", "hif"];

fn has_image_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| IMAGE_EXTENSIONS.contains(&ext.to_lowercase().as_str()))
}

/// Collected inputs plus the roots used to mirror directory structure into `-o`.
///
/// `skipped` counts arguments that were neither a directory nor a supported
/// image, so the caller can say so instead of reporting a clean success.
struct Inputs {
    paths: Vec<PathBuf>,
    roots: Vec<PathBuf>,
    skipped: Vec<PathBuf>,
}

fn collect_inputs(inputs: &[PathBuf], recursive: bool) -> Inputs {
    let mut paths = Vec::new();
    let mut roots = Vec::new();
    let mut skipped = Vec::new();
    // Overlapping arguments (`optica album album/a.jpg`) must not process the
    // same file twice — that also makes two workers race for one output path.
    let mut seen = std::collections::HashSet::new();
    let mut visited_dirs = std::collections::HashSet::new();

    for input in inputs {
        if input.is_dir() {
            roots.push(input.clone());
            collect_dir(input, &mut paths, &mut seen, &mut visited_dirs, recursive);
        } else if input.is_file() && has_image_extension(input) {
            if let Some(parent) = input.parent()
                && !roots.iter().any(|r| r == parent)
            {
                roots.push(parent.to_path_buf());
            }
            if seen.insert(canonical_key(input)) {
                paths.push(input.clone());
            }
        } else {
            skipped.push(input.clone());
        }
    }

    Inputs {
        paths,
        roots,
        skipped,
    }
}

/// Identity for dedup: the canonical path when resolvable, else the path itself.
fn canonical_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn collect_dir(
    dir: &Path,
    paths: &mut Vec<PathBuf>,
    seen: &mut std::collections::HashSet<PathBuf>,
    visited_dirs: &mut std::collections::HashSet<PathBuf>,
    recursive: bool,
) {
    // Symlinked directories can form a cycle; without this the walk recurses
    // until the stack overflows.
    if !visited_dirs.insert(canonical_key(dir)) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if recursive {
                collect_dir(&path, paths, seen, visited_dirs, recursive);
            }
        } else if has_image_extension(&path) && seen.insert(canonical_key(&path)) {
            paths.push(path);
        }
    }
}

fn format_size(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn load_config(explicit: Option<&Path>, quiet: bool) -> anyhow::Result<OptimizationConfig> {
    let path = explicit
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("OPTICA_CONFIG").map(PathBuf::from))
        .or_else(|| {
            let default = PathBuf::from("optica.toml");
            default.is_file().then_some(default)
        });
    let Some(path) = path else {
        return Ok(OptimizationConfig::default());
    };
    let config = OptimizationConfig::from_file(&path)
        .map_err(|err| anyhow::anyhow!("{}: {err}", path.display()))?;
    if !quiet {
        eprintln!("loading config from {}", path.display());
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use optica_core::ImageFormat;

    fn result(fmt: ImageFormat) -> OptimizationResult {
        OptimizationResult::new(ImageFormat::PNG, fmt, 100, vec![0u8; 10], 1)
    }

    fn empty_reserved() -> Mutex<std::collections::HashSet<PathBuf>> {
        Mutex::new(std::collections::HashSet::new())
    }

    #[test]
    fn two_inputs_with_one_stem_get_distinct_outputs() {
        // `a.png` and `a.jpg` forced to WebP both want `out/a.webp`.
        let reserved = empty_reserved();
        let inputs = std::collections::HashSet::new();
        let roots = vec![PathBuf::from("in")];
        let out = Some(PathBuf::from("out"));

        let first = resolve_out_path(
            Path::new("in/a.png"),
            &result(ImageFormat::WebP),
            &out,
            &roots,
            &reserved,
            &inputs,
        );
        let second = resolve_out_path(
            Path::new("in/a.jpg"),
            &result(ImageFormat::WebP),
            &out,
            &roots,
            &reserved,
            &inputs,
        );

        assert_eq!(first, PathBuf::from("out/a.webp"));
        assert_ne!(first, second, "second input must not overwrite the first");
        assert_eq!(second, PathBuf::from("out/a_1.webp"));
    }

    #[test]
    fn output_never_lands_on_an_input() {
        // `-o` pointing at the input directory used to overwrite the sources.
        let reserved = empty_reserved();
        let src = Path::new("in/pic.png");
        let inputs: std::collections::HashSet<PathBuf> = [target_key(src)].into_iter().collect();
        let roots = vec![PathBuf::from("in")];

        let out = resolve_out_path(
            src,
            &result(ImageFormat::PNG),
            &Some(PathBuf::from("in")),
            &roots,
            &reserved,
            &inputs,
        );

        assert_ne!(
            target_key(&out),
            target_key(src),
            "would destroy the source"
        );
        assert_eq!(out, PathBuf::from("in/pic_1.png"));
    }

    #[test]
    fn in_place_mode_never_targets_the_source() {
        let reserved = empty_reserved();
        let src = Path::new("album/shot.jpg");
        let inputs: std::collections::HashSet<PathBuf> = [target_key(src)].into_iter().collect();

        let out = resolve_out_path(
            src,
            &result(ImageFormat::JPEG),
            &None,
            &[],
            &reserved,
            &inputs,
        );
        assert_eq!(out, PathBuf::from("album/shot_opt.jpg"));
    }

    #[test]
    fn target_key_is_stable_whether_or_not_the_directory_exists() {
        // The reservation key must not change once a worker creates the output
        // directory, or two files silently reserve the same name.
        let a = target_key(Path::new("out/./x.webp"));
        let b = target_key(Path::new("out/sub/../x.webp"));
        assert_eq!(a, b);
        assert!(a.is_absolute());
    }

    #[test]
    fn extension_follows_the_actual_output_format() {
        let reserved = empty_reserved();
        let inputs = std::collections::HashSet::new();
        // auto may remount a photo PNG to WebP — the file must not stay .png.
        let out = resolve_out_path(
            Path::new("in/photo.png"),
            &result(ImageFormat::WebP),
            &Some(PathBuf::from("out")),
            &[PathBuf::from("in")],
            &reserved,
            &inputs,
        );
        assert_eq!(out.extension().unwrap(), "webp");
    }

    #[test]
    fn collect_inputs_deduplicates_overlapping_arguments() {
        let dir = std::env::temp_dir().join(format!("optica-cli-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let img = dir.join("a.png");
        std::fs::write(&img, b"not really a png").expect("write");
        std::fs::write(dir.join("notes.txt"), b"x").expect("write");

        let inputs = collect_inputs(&[dir.clone(), img.clone()], false);
        assert_eq!(
            inputs.paths.len(),
            1,
            "same file listed twice: {:?}",
            inputs.paths
        );
        assert!(inputs.skipped.is_empty());

        let with_junk = collect_inputs(&[dir.join("notes.txt")], false);
        assert!(with_junk.paths.is_empty());
        assert_eq!(
            with_junk.skipped.len(),
            1,
            "unsupported input must be reported"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
