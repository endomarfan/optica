//! Extract → remux spike → re-detect. Exit 0 if remux re-detects as HDR, else 1.
//!
//! ```text
//! cargo run -p optica-core --example hdr_roundtrip --release -- \
//!   /home/creutzfeldt/Pictures/heic
//! ```

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;

use optica_core::{
    RemuxError, detect_hdr, extract_hdr_package, remux_backend_status, try_identity_remux,
};

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: hdr_roundtrip <file-or-dir>...");
        process::exit(2);
    }

    let mut files = Vec::new();
    for a in &args {
        let p = PathBuf::from(a);
        if p.is_dir() {
            for e in fs::read_dir(&p).unwrap() {
                let e = e.unwrap();
                let path = e.path();
                if path.is_file() {
                    let ext = path
                        .extension()
                        .and_then(|x| x.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if ext == "heic" || ext == "heif" {
                        files.push(path);
                    }
                }
            }
        } else {
            files.push(p);
        }
    }
    files.sort();

    println!("remux_backend_status = {}", remux_backend_status().as_str());
    println!(
        "{:<20} {:>8} {:>10} {:>10} {:<12} remux",
        "file", "base", "map", "scale", "extract"
    );

    let mut any_ok = false;
    let mut n = 0u32;

    for path in &files {
        let name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let data = match fs::read(path) {
            Ok(d) => d,
            Err(e) => {
                println!("{name:<20} READ_FAIL {e}");
                continue;
            }
        };

        let pkg = match extract_hdr_package(&data) {
            Ok(p) => p,
            Err(e) => {
                println!("{name:<20} {:>8} {:>10} {:>10} FAIL:{}", "", "", "", e);
                continue;
            }
        };
        n += 1;

        let remux_msg = match try_identity_remux(&pkg) {
            Ok(bytes) => match detect_hdr(&bytes) {
                Some(redet) => {
                    any_ok = true;
                    format!(
                        "OK {} bytes, re-detect={}",
                        bytes.len(),
                        redet.kind.as_str()
                    )
                }
                None => format!("BYTES {} but re-detect=None", bytes.len()),
            },
            Err(RemuxError::Unsupported(m)) => format!("UNSUPPORTED: {m}"),
            Err(RemuxError::Encode(m)) => format!("ENCODE: {m}"),
            Err(RemuxError::Validation(m)) => format!("VALIDATION: {m}"),
        };

        // Truncate long remux messages for table readability
        // By characters: error strings can carry multi-byte text, and byte
        // slicing on a non-boundary panics.
        let remux_short = if remux_msg.chars().count() > 72 {
            format!("{}…", remux_msg.chars().take(71).collect::<String>())
        } else {
            remux_msg.clone()
        };

        println!(
            "{:<20} {:>4}x{:<4} {:>4}x{:<4} {:>3}x{:<3} {:<12} {}",
            name,
            pkg.meta.base_w,
            pkg.meta.base_h,
            pkg.meta.map_w,
            pkg.meta.map_h,
            pkg.meta.map_scale_x,
            pkg.meta.map_scale_y,
            "ok",
            remux_short
        );
    }

    println!();
    println!("files_extracted={n} remux_ok_redetect={any_ok}");
    if n == 0 {
        eprintln!("no HDR files processed");
        process::exit(2);
    }
    // Exit 0 only when remux path is product-viable.
    if any_ok {
        process::exit(0);
    } else {
        eprintln!(
            "remux spike: no-go (expected on libheif 1.23). Extract works; product stays passthrough."
        );
        process::exit(1);
    }
}
