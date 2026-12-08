<div align="center">

[Русский](README.ru.md) | **English**

<img src="assets/optica.svg" width="140" alt="Optica logo" />

# Optica

**Local image optimizer — JPEG, PNG, WebP and AVIF output, with HEIC input.**

[![CI](https://github.com/endomarfan/optica/actions/workflows/ci.yml/badge.svg)](https://github.com/endomarfan/optica/actions/workflows/ci.yml)
[![license](https://img.shields.io/badge/license-MIT-8b5cf6)](LICENSE)
[![rust](https://img.shields.io/badge/rust-1.89%2B-orange)](https://www.rust-lang.org)
[![version](https://img.shields.io/badge/version-0.1.0-4f46e5)](https://github.com/endomarfan/optica)

</div>

Optica optimizes images on your own machine. There is no cloud service, no account, no API key, and no upload to a third party. It is built for batches: recursive folders, parallel files, deterministic output names, and safe writes that never replace a source file.

## Features

| Feature | What it means |
|---|---|
| Local-first | Compression runs in local processes using mozjpeg, oxipng/imagequant, libwebp, and ravif. |
| TinyPNG-style perceptual search | Smart mode searches for lower quality while a multi-scale perceptual gate still passes. |
| Batch CLI | Files or recursive directories, parallel workers, NDJSON output for scripts. |
| Web UI and HTTP API | Drag-and-drop single-page UI plus a small axum API. |
| Safe writes | Outputs never overwrite inputs, colliding names are made unique, and failures produce a non-zero CLI exit status. |
| HEIC/HDR aware | HEIC input is supported; Apple/ISO gain-map HDR can be passed through byte-for-byte or intentionally converted to SDR. |
| 16-bit PNG care | PNG quantization and automatic PNG-to-WebP conversion are skipped for 16-bit sources, and resizing keeps RGB16/RGBA16. |

## Build

Optica requires Rust 1.89 or newer; the repository pins Rust 1.89.0 in `rust-toolchain.toml`.

The full build needs libheif 1.17 or newer and dav1d 1.3 or newer for HEIC and AVIF input support.

### Ubuntu 24.04

```bash
sudo apt-get update
sudo apt-get install build-essential cmake pkg-config nasm libheif-dev libdav1d-dev libheif-plugin-libde265
```

### Arch Linux

```bash
sudo pacman -S --needed base-devel cmake pkgconf nasm libheif dav1d
```

### macOS

```bash
xcode-select --install
brew install cmake pkgconf nasm libheif dav1d
```

### Compile

```bash
git clone https://github.com/endomarfan/optica.git
cd optica

# CLI and server with AVIF and HEIC support (the default CLI features)
cargo build --release -p optica-cli -p optica-server

# Minimal CLI: JPEG, PNG, and WebP only; no libheif or dav1d dependency
cargo build --release -p optica-cli --no-default-features
```

The default CLI feature set enables `avif` and `heic`. `--no-default-features` is the minimal CLI; it still includes JPEG, PNG, and WebP because those are always enabled for `optica-cli`. Both features are enabled by default; a minimal build can add either back with `--features avif` or `--features heic`.

Binaries are written to `target/release/`:

| Binary | Purpose |
|---|---|
| `optica` | Batch command-line optimizer |
| `optica-server` | Web UI and HTTP API |

## Quick start

```bash
# Optimize a folder recursively; output files are written under ./photos_small
./target/release/optica ./photos -r -q 75 -o ./photos_small

# Force one image to WebP; the output filename is derived from photo.jpg
./target/release/optica photo.jpg -f webp -q 72 -o ./out

# Resize the longest edge to 1920 px and keep the source format
./target/release/optica photo.jpg --max-edge 1920

# Run the web UI on this machine only (the native default)
./target/release/optica-server
```

`-o` is an output **directory**, not an output filename. Optica derives each output filename from the source stem and the actual output format, for example `out/photo.webp`.

## CLI

```bash
optica ./photos -r -q 75 -o ./photos_small
optica photo.jpg -f webp -q 72 -o ./out
optica album -r -f jpeg -q 70 -o ./jpeg_out
optica photo.jpg -f jpeg --max-edge 1920
optica photo.jpg --no-smart -q 75
optica dir -r --json > report.ndjson
```

| Flag | Meaning |
|---|---|
| `-r`, `--recursive` | Recurse into input directories. |
| `-q`, `--quality N` | Quality 1–100; also the ceiling for smart quality search. |
| `-f`, `--format auto\|jpeg\|png\|webp\|avif` | Output format. With the default config, `auto` keeps the source format except for HEIC → JPEG and some photo PNGs → WebP in smart mode. |
| `-o`, `--output DIR` | Output directory. Filenames are derived from the inputs; relative folder structure is preserved when possible. |
| `-j`, `--threads N` | Number of files processed in parallel. |
| `--smart` / `--no-smart` | Enable or disable perceptual quality search. Smart is enabled by default. |
| `--lossless` | Use lossless or near-lossless modes where the output format allows them. |
| `--max-edge N` | Resize the longest edge to at most N pixels. This is a real resize, not a quality setting. |
| `--hdr auto\|passthrough\|reencode\|sdr` | Apple/ISO gain-map HDR handling. |
| `-c`, `--config FILE` | Load a specific TOML config. |
| `-Q`, `--quiet` | Reduce progress output. |
| `--json` | Print one JSON object per file and then a summary on stdout; human progress stays on stderr. |

Config lookup order is `--config`, then `OPTICA_CONFIG`, then `./optica.toml` when that file exists.

The CLI intentionally does not expose demo switches. The API-only `glitch` preprocessing option remains in the core/server API as a demonstration field.

## Web UI and server

```bash
./target/release/optica-server
# http://127.0.0.1:8080

PORT=3000 ./target/release/optica-server
HOST=0.0.0.0 ./target/release/optica-server
OPTICA_WEB_ROOT=server/web ./target/release/optica-server
```

The native server listens on `127.0.0.1:8080` by default. Set `HOST=0.0.0.0` only when you intentionally want access from a trusted LAN. If the service must be reachable beyond that network, put it behind a reverse proxy that terminates TLS and apply your normal network controls; do not treat the built-in server as a hardened public edge service.

Drop files into the browser UI to optimize them locally.

| Endpoint | Purpose |
|---|---|
| `POST /api/v1/optimizations` | Optimized image bytes; metadata in `X-Optimization-Result`. |
| `POST /api/v1/optimizations/batch` | JSON metadata, errors and totals, without image bytes. |
| `GET /api/v1/config` | Public engine settings. |
| `GET /api/v1/metrics` | Process-lifetime counters. |
| `GET /api/v1/health` | Liveness. |

For downloads, use the single-file endpoint. See [the HTTP API reference](docs/api.md) for multipart fields and legacy aliases.

## Security and limits

- Cross-origin browser access is not granted by default. Set `OPTICA_CORS_ORIGINS` to a comma-separated list such as `https://a.example,https://b.example`, or exactly `*` to allow any browser origin. CORS is not authentication.
- Set `OPTICA_TOKEN=<secret>` to require `Authorization: Bearer <secret>` (or `X-Optica-Token`) on both optimize routes and their legacy aliases. `/api/v1/health`, `/api/v1/metrics`, and `/api/v1/config` remain public.
- Upload limits are 50 MiB per file and up to 20 files per batch. The transport accepts at most 51 MiB for the whole request body, including multipart fields, boundaries, and non-file fields. In practice that means a batch cannot contain twenty full-size 50 MiB files.
- At most 4 uploads may be buffered concurrently and at most 2 optimization jobs may run concurrently.
- Decoded images are capped at 100 megapixels.
- `SIGTERM` and Ctrl-C trigger graceful shutdown.

## Docker

```bash
docker build -t optica .
docker run --rm -p 127.0.0.1:8080:8080 optica
```

The image sets `HOST=0.0.0.0` inside the container so port publishing can reach the server. Publishing on `127.0.0.1`, as above, keeps the exposed port local to the host. The runtime image installs `ca-certificates`, `libheif1`, and `libdav1d7`; Debian's `libheif1` package pulls in the HEIC decoder dependency.

## HDR

Camera HEIC files can contain an SDR base image plus an Apple/ISO gain map. A naive decode and re-encode flattens that HDR representation.

| Mode | Behavior |
|---|---|
| `auto` | Currently converts through the SDR path. |
| `sdr` | Explicitly converts through the SDR path. |
| `passthrough` | Copies the original bytes unchanged, preserving HDR but normally saving no space. |
| `reencode` | Returns an explicit error because the re-mux backend is not available yet. See [docs/hdr-spike.md](docs/hdr-spike.md). |

```bash
optica ./iphone -r --hdr passthrough -o ./keep_hdr
optica photo.heic --hdr sdr -f webp -o ./out
```

## Formats

| Format | Behavior |
|---|---|
| JPEG | mozjpeg output, progressive encoding, adaptive chroma handling; transparency is composited onto white because JPEG has no alpha. |
| PNG | oxipng lossless optimization; imagequant palette reduction only when the content and configuration make it appropriate. |
| WebP | libwebp lossy or lossless output; dimensions above the WebP limit return an error. |
| AVIF | ravif output; usually slower to encode. |
| HEIC | Input only; output is JPEG by default or another explicitly selected format. |

In `auto` mode JPEG stays JPEG, WebP stays WebP, AVIF stays AVIF, and HEIC becomes JPEG. When smart processing is enabled, as in the default configuration, a photographic PNG may also be converted to WebP when that is the better local representation. That automatic conversion is disabled for 16-bit PNG sources.

For PNG, 16-bit input skips imagequant and keeps depth through resizing. JPEG, WebP, and AVIF conversion is not a promise to preserve 16-bit sample depth or the exact input channel layout; use PNG when that guarantee matters.

## Configuration

`optica.toml` at the repository root is a documented product default. Important settings:

```toml
quality = 75
threads = 8
default_output = "auto"
# Keep metadata on the original-byte fallback and in oxipng where present.
# Re-encodes do not copy EXIF or ICC profiles.
preserve_metadata = false
smart = true
hdr = "auto"
# max_edge = 1920

[png]
quantize = true
quant_quality_min = 90
quant_quality_max = 99
oxipng_level = 4

[jpeg]
progressive = true
chroma_subsampling = "auto"
content_aware = true
two_pass = false

[webp]
method = 4
exact = true
two_pass = false

[avif]
speed = 6
color_depth = 8
```

`preserve_metadata = true` has a narrow meaning: it applies to the original-byte/never-inflate fallback and to chunks oxipng preserves from its PNG input. Re-encoded files do not copy EXIF or ICC profiles and are not color-managed. Setting it to `false` is not a promise that metadata is removed when original bytes are the correct unchanged output.

## Perceptual quality search

Smart mode performs a TinyPNG-style perceptual search: it tries lower encoder quality on a preview, validates the result with a perceptual score, then refines the result at full resolution. It is not a claim of byte-for-byte parity with any external service.

The tuning corpus is local and not reproducible from this repository: 210 JPEG photos from a Nikon D5100, each 4928×3264. It was used to tune trade-offs with the [`album_tune`](cli/src/bin/album_tune.rs) binary. The corpus is not published, so these are tuning notes, not a reproducible benchmark.

## Tests and checks

The required local checks are:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --exclude optica-benchmark -- -D warnings
cargo test --workspace --exclude optica-benchmark
cargo build --release -p optica-cli --no-default-features
```

Optional JavaScript checks:

The browser end-to-end check requires Playwright and a running `optica-server`.

```bash
node server/web/assets/js/compare-view.test.js
OPTICA_URL=http://127.0.0.1:8080 node scripts/e2e-compare.mjs
```

CI runs the four required checks on every pull request and every push to `main`, and the test job also builds and smoke-tests the Docker image.

## Project layout

```text
cli/            optica CLI and album_tune research harness
core/           optimization engine: decode, smart search, format encoders, HDR, pipeline
server/         axum server and browser UI in server/web
benchmark/      Criterion benchmarks, excluded from the standard gates
docs/           API and technical notes
assets/         project artwork
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Changes land by pull request only; direct commits to `main` are not used.

## License

Optica is licensed under the [MIT license](LICENSE).
