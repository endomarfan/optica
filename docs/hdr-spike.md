# HDR spike notes (PR-HDR-2)

Status as of local libheif **1.23.1** / libheif-rs **2.7**.

## Goal

Ship **extract** of Apple HEIC gain maps and research whether **remux** (rebuild HEIC with compressed base+map) is feasible on Linux.

## Samples

Local-only set: 10 iPhone HEIC files (not in git).

| Check | Result |
|-------|--------|
| Detect (`urn:com:apple:photo:2020:aux:hdrgainmap`) | **10/10** |
| Extract base RGB + map Luma | **10/10** |
| Map scale | **2×2** on all samples (incl. 4032×2268 → 2016×1134, portrait 3024×4032) |
| Map non-flat | **yes** |
| Remux re-detect as HDR | **0/10** |

Example (IMG_3811):

| Layer | Size | Notes |
|-------|------|--------|
| Base | 4032×3024 RGB8 | YCbCr 4:2:0 HEVC primary |
| Gain map | 2016×1512 Luma8 | aux type Apple URN |
| EXIF | ~2.9 KiB | via libheif metadata |
| Headroom | MakerNote only | XMP often empty; `HdrMeta.headroom = None` |

## Extract API

```rust
use optica_core::extract_hdr_package;

let pkg = extract_hdr_package(&bytes)?;
// pkg.base: DynamicImage (RGB)
// pkg.gain_map: DynamicImage (Luma preferred)
// pkg.meta: kind, dims, scale, aux_type, optional exif/xmp blobs
```

Tools:

```bash
cargo run -p optica-core --example hdr_probe -- /path/to/heic
cargo run -p optica-core --example hdr_extract --release -- in.HEIC /tmp/out
cargo run -p optica-core --example hdr_roundtrip --release -- /path/to/heic
```

Opt-in test (personal fixtures):

```bash
OPTICA_HDR_DIR=/path/to/heic \
  cargo test -p optica-core --lib hdr_extract_all_samples -- --ignored
```

## Remux research (no-go)

### What libheif can do

- **Read** auxiliary images + `heif_image_handle_get_auxiliary_type`
- Encode primary (and additional stills) with HEVC (x265) / AV1
- Add EXIF / XMP / generic metadata
- Item references (`heif_context_add_item_reference`, e.g. `auxl`) exist in C API

### What is missing

- **No** public `encode_auxiliary_image` / `set_auxiliary_type`
- No first-class way to write the `auxC` property with  
  `urn:com:apple:photo:2020:aux:hdrgainmap`
- Dual-still encode (base + map as second image) produces a valid HEIC container, but:
  - `auxiliary_images()` does **not** list the map
  - `detect_hdr()` returns `None`
  - Photos would not treat it as HDR

### Spike implementation

`hdr::mux::try_identity_remux` / `try_libheif_remux`:

1. Encode base RGB as primary HEVC (q≈90)
2. Encode map mono as second still
3. Re-attach EXIF/XMP when present
4. **Validate** re-detect + re-extract

Observed: step 4 always fails with `RemuxError::Unsupported` and a clear message.

`remux_backend_status()` → **`Unsupported`**  
`reencode_backend_available()` → **`false`** (product **auto → SDR convert** until remux ships)

## Go / no-go

| Criterion | Outcome |
|-----------|---------|
| Extract 100% on samples | **Go** — shipped |
| Remux re-detect as Apple gain map | **No-go** on libheif 1.23 public API |
| Photos HDR validation | N/A (nothing to open on macOS) |

**Product path (current):** `--hdr auto` / `sdr` → flatten + convert (JPEG/…); `--hdr passthrough` → keep HDR bytes; `--hdr reencode` → hard error until a real backend exists.

## Next options (PR-HDR-3+)

1. **Upstream libheif** — request/add encode path for aux images + `auxC` type  
2. **Low-level ISOBMFF rewrite** — copy original boxes, replace `hvc1` payloads (high risk, fragile)  
3. **macOS ImageIO** feature (`hdr-apple`) — write Apple HDR HEIC via system APIs  
4. **Stay passthrough** on Linux — extract tools for research / offline pipelines only  

Recommended near-term: keep product on **detect + passthrough**, use extract tools for offline analysis; track libheif aux-write.

## Explicit non-goals of this spike

- Enabling product `--hdr reencode` success path  
- Smart compress of base while remux is broken  
- Committing personal HEIC fixtures  
- JPEG Ultra HDR write  
