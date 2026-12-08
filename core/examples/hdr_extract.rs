//! Extract Apple HEIC gain-map package to base.png + map.png + meta.json.
//!
//! ```text
//! cargo run -p optica-core --example hdr_extract --release -- \
//!   /path/to/photo.HEIC /tmp/hdr_out/photo
//! ```

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;

use optica_core::extract_hdr_package;

fn main() {
    let mut args = env::args().skip(1);
    let input = match args.next() {
        Some(s) => PathBuf::from(s),
        None => {
            eprintln!("usage: hdr_extract <in.heic> <out_dir>");
            process::exit(2);
        }
    };
    let out_dir = match args.next() {
        Some(s) => PathBuf::from(s),
        None => {
            eprintln!("usage: hdr_extract <in.heic> <out_dir>");
            process::exit(2);
        }
    };

    let data = fs::read(&input).unwrap_or_else(|e| {
        eprintln!("read {}: {e}", input.display());
        process::exit(1);
    });

    let pkg = extract_hdr_package(&data).unwrap_or_else(|e| {
        eprintln!("extract failed: {e}");
        process::exit(1);
    });

    fs::create_dir_all(&out_dir).unwrap_or_else(|e| {
        eprintln!("mkdir {}: {e}", out_dir.display());
        process::exit(1);
    });

    let base_path = out_dir.join("base.png");
    let map_path = out_dir.join("map.png");
    let meta_path = out_dir.join("meta.json");

    pkg.base.save(&base_path).unwrap_or_else(|e| {
        eprintln!("write {}: {e}", base_path.display());
        process::exit(1);
    });
    pkg.gain_map.save(&map_path).unwrap_or_else(|e| {
        eprintln!("write {}: {e}", map_path.display());
        process::exit(1);
    });

    let aux = pkg.meta.aux_type.replace('\\', "\\\\").replace('"', "\\\"");
    let headroom = match pkg.meta.headroom {
        Some(h) => format!("{h}"),
        None => "null".into(),
    };
    let json = format!(
        r#"{{
  "kind": "{}",
  "aux_type": "{}",
  "base_w": {},
  "base_h": {},
  "map_w": {},
  "map_h": {},
  "map_scale_x": {},
  "map_scale_y": {},
  "map_scale_x_f": {},
  "map_scale_y_f": {},
  "headroom": {},
  "exif_len": {},
  "xmp_len": {},
  "source_format": "{:?}"
}}
"#,
        pkg.meta.kind.as_str(),
        aux,
        pkg.meta.base_w,
        pkg.meta.base_h,
        pkg.meta.map_w,
        pkg.meta.map_h,
        pkg.meta.map_scale_x,
        pkg.meta.map_scale_y,
        pkg.meta.map_scale_x_f,
        pkg.meta.map_scale_y_f,
        headroom,
        pkg.meta.exif_len,
        pkg.meta.xmp_len,
        pkg.source_format
    );
    fs::write(&meta_path, json).unwrap_or_else(|e| {
        eprintln!("write {}: {e}", meta_path.display());
        process::exit(1);
    });

    println!(
        "ok {} → base {}x{} map {}x{} scale {}x{} aux={}",
        input.display(),
        pkg.meta.base_w,
        pkg.meta.base_h,
        pkg.meta.map_w,
        pkg.meta.map_h,
        pkg.meta.map_scale_x,
        pkg.meta.map_scale_y,
        pkg.meta.aux_type
    );
    println!("  {}", base_path.display());
    println!("  {}", map_path.display());
    println!("  {}", meta_path.display());
}
