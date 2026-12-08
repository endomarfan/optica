//! Probe HEIC/JPEG files for gain-map HDR detection.
use std::env;
use std::fs;
use std::path::PathBuf;

use optica_core::{HdrMode, OptimizationConfig, Pipeline, detect_hdr};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: hdr_probe <file-or-dir>...");
        std::process::exit(2);
    }
    let mut files = Vec::new();
    for a in &args {
        let p = PathBuf::from(a);
        if p.is_dir() {
            match fs::read_dir(&p) {
                // One unreadable entry should not abort the whole probe run.
                Ok(entries) => files.extend(
                    entries
                        .flatten()
                        .map(|e| e.path())
                        .filter(|path| path.is_file()),
                ),
                Err(e) => eprintln!("skip {}: {e}", p.display()),
            }
        } else {
            files.push(p);
        }
    }
    files.sort();

    let pipe_auto = Pipeline::new(OptimizationConfig::default().with_hdr(HdrMode::Auto));
    let pipe_sdr = Pipeline::new(
        OptimizationConfig::default()
            .with_hdr(HdrMode::Sdr)
            .with_smart(false)
            .with_quality(75),
    );
    let pipe_re = Pipeline::new(OptimizationConfig::default().with_hdr(HdrMode::Reencode));

    println!(
        "{:<18} {:>10} {:<22} {:<40} {:>10} {:>18} {:>8}",
        "file", "bytes", "kind", "aux", "auto_out", "sdr_out", "auto=src"
    );

    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let data = match fs::read(&path) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("READ_FAIL {name}: {e}");
                continue;
            }
        };
        let det = detect_hdr(&data);
        let (kind, aux) = match &det {
            Some(i) => (
                i.kind.as_str().to_string(),
                i.aux_type.clone().unwrap_or_default(),
            ),
            None => ("(none)".into(), String::new()),
        };

        let auto = pipe_auto.optimize(&data, None);
        let (auto_sz, auto_eq) = match &auto {
            Ok(r) => (r.optimized_size.to_string(), (r.data == data).to_string()),
            Err(e) => ("ERR".to_string(), e.to_string()),
        };

        let sdr = pipe_sdr.optimize(&data, None);
        let sdr_sz = match &sdr {
            Ok(r) => format!("{}:{}", r.output_format, r.optimized_size),
            Err(e) => format!("ERR:{}", e),
        };

        let re = pipe_re.optimize(&data, None);
        let re_s = match re {
            Ok(_) => "ok?".to_string(),
            Err(e) => {
                let m = e.to_string();
                if m.contains("not available") || m.contains("HDR reencode") {
                    "unavailable".into()
                } else {
                    format!("ERR:{m}")
                }
            }
        };

        println!(
            "{:<18} {:>10} {:<22} {:<40} {:>10} {:>18} {:>8}  reencode={}",
            name,
            data.len(),
            kind,
            // Byte-slicing an aux type read from the file panics on a multi-byte
            // boundary — truncate by characters instead.
            if aux.chars().count() > 38 {
                format!("{}…", aux.chars().take(37).collect::<String>())
            } else {
                aux
            },
            auto_sz,
            sdr_sz,
            auto_eq,
            re_s
        );
    }
}
