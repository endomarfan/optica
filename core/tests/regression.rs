//! Regression tests for optimization defects.
//!
//! Every test here reproduces a bug that shipped. Keep them behavioural: assert
//! the user-visible contract (bit depth preserved, alpha composited, quality
//! honoured), not the implementation that happens to satisfy it today.

use std::io::Cursor;

use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
use optica_core::{ImageFormat, OptimizationConfig, Pipeline};

// --- helpers -----------------------------------------------------------------

fn encode_png(image: &DynamicImage) -> Vec<u8> {
    let mut out = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("encode png fixture");
    out
}

/// Encode a 16-bit RGB PNG (bit depth 16, colour type 2) with a fine gradient
/// that genuinely needs more than 8 bits per channel.
fn png_rgb16(w: u32, h: u32) -> Vec<u8> {
    let img = image::ImageBuffer::<image::Rgb<u16>, Vec<u16>>::from_fn(w, h, |x, y| {
        // Steps of 257 land exactly on 8-bit values; steps of 1 do not, so an
        // 8-bit round trip is detectable in the pixels as well as in IHDR.
        image::Rgb([
            (x * 1024 + y) as u16,
            (y * 1024 + x) as u16,
            ((x + y) * 512 + 7) as u16,
        ])
    });
    encode_png(&DynamicImage::ImageRgb16(img))
}

/// Two-colour 16-bit RGB PNG: a palette pass would otherwise be tempting, but
/// even losslessly reducible samples must not change the declared bit depth.
fn png_rgb16_low_color() -> Vec<u8> {
    encode_png(&DynamicImage::ImageRgb16(image::ImageBuffer::from_fn(
        64,
        64,
        |x, _| {
            image::Rgb(if x < 32 {
                [0, 257, 514]
            } else {
                [771, 1028, 1285]
            })
        },
    )))
}

fn png_rgba16(w: u32, h: u32) -> Vec<u8> {
    let img = image::ImageBuffer::<image::Rgba<u16>, Vec<u16>>::from_fn(w, h, |x, y| {
        image::Rgba([
            (x * 997 + y * 3) as u16,
            (y * 991 + x * 5) as u16,
            ((x + y) * 479 + 11) as u16,
            // Non-opaque, varying alpha catches paths that merely pretend alpha exists.
            (1_000 + ((x * 131 + y * 17) % 60_000) as u16),
        ])
    });
    encode_png(&DynamicImage::ImageRgba16(img))
}

/// PNG whose transparent pixels carry rgba(0,0,0,0) — what most encoders write.
fn png_transparent_black(w: u32, h: u32) -> Vec<u8> {
    let img = RgbaImage::from_fn(w, h, |x, y| {
        let inside = x >= w / 4 && x < w * 3 / 4 && y >= h / 4 && y < h * 3 / 4;
        if inside {
            Rgba([255, 120, 40, 255])
        } else {
            Rgba([0, 0, 0, 0])
        }
    });
    let mut out = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("encode rgba png");
    out
}

/// High-entropy photo-like PNG (never compresses well losslessly).
fn png_noise(w: u32, h: u32) -> Vec<u8> {
    let mut seed: u32 = 0x1234_5678;
    let img = RgbaImage::from_fn(w, h, |_, _| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        Rgba([
            (seed >> 24) as u8,
            (seed >> 16) as u8,
            (seed >> 8) as u8,
            255,
        ])
    });
    let mut out = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .expect("encode noise png");
    out
}

fn png_bit_depth(data: &[u8]) -> u8 {
    assert!(data.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG");
    data[24] // IHDR: 8 sig + 4 len + 4 type + 8 dims -> depth
}

fn png_color_type(data: &[u8]) -> u8 {
    assert!(data.starts_with(b"\x89PNG\r\n\x1a\n"), "not a PNG");
    data[25] // IHDR byte after bit depth: 2 = RGB, 6 = RGBA
}

fn decode(data: &[u8]) -> DynamicImage {
    image::load_from_memory(data).expect("decode output")
}

// --- bit depth ---------------------------------------------------------------

#[test]
fn lossless_png_keeps_16_bit_depth() {
    // Arrange: a true 16-bit PNG, and the mode that promises losslessness.
    let src = png_rgb16(64, 64);
    assert_eq!(png_bit_depth(&src), 16, "fixture must be 16-bit");
    let pipeline = Pipeline::new(
        OptimizationConfig::default()
            .with_smart(false)
            .with_lossless(),
    );

    // Act
    let out = pipeline
        .optimize(&src, Some(ImageFormat::PNG))
        .expect("optimize 16-bit png");

    // Assert: a lossless optimizer must not throw away 8 bits per channel.
    assert_eq!(out.output_format, ImageFormat::PNG);
    assert_eq!(
        png_bit_depth(&out.data),
        16,
        "16-bit input must stay 16-bit under lossless mode ({} -> {} bytes)",
        out.original_size,
        out.optimized_size
    );
}

#[test]
fn default_png_path_keeps_16_bit_depth() {
    // Same contract with stock settings (png.quantize defaults to true, which
    // used to force a decode + 8-bit re-encode even for photos).
    let src = png_rgb16(64, 64);
    let pipeline = Pipeline::new(OptimizationConfig::default().with_smart(false));

    let out = pipeline
        .optimize(&src, Some(ImageFormat::PNG))
        .expect("optimize 16-bit png");

    assert_eq!(png_bit_depth(&out.data), 16, "16-bit must survive -f png");
}

#[test]
fn low_color_16_bit_png_stays_rgb16_even_when_palette_is_tempting() {
    let src = png_rgb16_low_color();
    assert_eq!(png_bit_depth(&src), 16);
    assert_eq!(png_color_type(&src), 2);
    let pipeline = Pipeline::new(OptimizationConfig::default().with_smart(false));

    let out = pipeline
        .optimize(&src, Some(ImageFormat::PNG))
        .expect("optimize low-color 16-bit png");

    assert_eq!(out.output_format, ImageFormat::PNG);
    assert_eq!(
        png_bit_depth(&out.data),
        16,
        "oxipng/imagequant must not drop depth"
    );
    assert_eq!(png_color_type(&out.data), 2, "RGB layout must survive");
    let before = decode(&src).to_rgb16();
    let after = decode(&out.data).to_rgb16();
    assert_eq!(
        before.as_raw(),
        after.as_raw(),
        "lossless path changed pixels"
    );
}

#[test]
fn smart_auto_does_not_remount_16_bit_photo_png_to_webp() {
    let src = png_rgb16(64, 64);
    let pipeline = Pipeline::new(OptimizationConfig::default().with_smart(true));

    let out = pipeline
        .optimize(&src, None)
        .expect("smart auto 16-bit png");

    assert_eq!(out.output_format, ImageFormat::PNG);
    assert_eq!(png_bit_depth(&out.data), 16);
}

fn assert_resize_preserves_16_bit_type(src: &[u8], expected: image::ColorType) {
    for smart in [false, true] {
        let pipeline = Pipeline::new(
            OptimizationConfig::default()
                .with_smart(smart)
                .with_max_edge(Some(17)),
        );
        let out = pipeline
            .optimize(src, Some(ImageFormat::PNG))
            .expect("resize 16-bit png");
        let img = decode(&out.data);
        assert_eq!(
            img.dimensions(),
            (17, 13),
            "64x48 with max_edge=17 must scale to 17x13 (smart={smart})"
        );
        assert_eq!(
            img.color(),
            expected,
            "resize must preserve 16-bit colour type (smart={smart})"
        );
    }
}

#[test]
fn resize_preserves_rgb16_and_rgba16() {
    assert_resize_preserves_16_bit_type(&png_rgb16(64, 48), image::ColorType::Rgb16);
    assert_resize_preserves_16_bit_type(&png_rgba16(64, 48), image::ColorType::Rgba16);
}

fn oxipng_compress_lossless(data: &[u8]) -> Vec<u8> {
    let mut opts = oxipng::Options::from_preset(6);
    opts.bit_depth_reduction = false;
    opts.color_type_reduction = false;
    oxipng::optimize_from_memory(data, &opts).expect("compress png fixture")
}

#[test]
fn forced_same_format_smart_never_inflates_when_no_candidate_exists() {
    // A photographic RGB16 PNG has no lossless probe and no lossy PNG candidate,
    // so smart falls into the empty-candidate encode. Compress the input as far
    // as possible first, while asking the re-encode for fast/weak compression.
    let src = oxipng_compress_lossless(&png_rgb16(64, 64));
    let mut cfg = OptimizationConfig::default().with_smart(true);
    cfg.png.oxipng_level = Some(0);

    let out = Pipeline::new(cfg)
        .optimize(&src, Some(ImageFormat::PNG))
        .expect("forced same-format png");

    assert_eq!(out.output_format, ImageFormat::PNG);
    assert!(
        out.data.len() <= src.len(),
        "forced PNG must never inflate: {} > {}",
        out.data.len(),
        src.len()
    );
}

// --- alpha -------------------------------------------------------------------

#[test]
fn alpha_is_composited_on_white_when_encoding_jpeg() {
    // Arrange: transparent pixels stored as rgba(0,0,0,0).
    let src = png_transparent_black(64, 64);
    let pipeline = Pipeline::new(
        OptimizationConfig::default()
            .with_smart(false)
            .with_quality(95),
    );

    // Act
    let out = pipeline
        .optimize(&src, Some(ImageFormat::JPEG))
        .expect("png -> jpeg");

    // Assert: JPEG has no alpha, so transparency must be flattened onto white.
    // Dropping the channel instead leaves a black rectangle around the logo.
    let img = decode(&out.data);
    let corner = img.get_pixel(2, 2);
    assert!(
        corner[0] > 200 && corner[1] > 200 && corner[2] > 200,
        "transparent area should flatten to white, got {corner:?}"
    );
    let centre = img.get_pixel(32, 32);
    assert!(
        centre[0] > 180 && centre[1] > 60 && centre[2] < 120,
        "opaque area must keep its colour, got {centre:?}"
    );
}

// --- quality contract --------------------------------------------------------

#[test]
fn smart_honours_quality_below_the_search_floor() {
    // Arrange: the same photo at quality ceilings on either side of the old
    // hard-coded floor of 40.
    let src = png_noise(256, 192);
    let encode = |q: u8| {
        Pipeline::new(OptimizationConfig::default().with_quality(q))
            .optimize(&src, Some(ImageFormat::JPEG))
            .unwrap_or_else(|e| panic!("q{q}: {e}"))
            .optimized_size
    };

    // Assert: `quality.clamp(40, 100)` made every ceiling below 40 collapse onto
    // 40, so -q 10 and -q 40 produced byte-identical output.
    let q10 = encode(10);
    let q40 = encode(40);
    assert!(
        q10 < q40,
        "-q 10 ({q10} B) must beat -q 40 ({q40} B); a ceiling below 40 was ignored"
    );
}

#[test]
fn lossless_flag_survives_smart_search_for_webp() {
    // Arrange: --lossless with smart on (the default) targeting WebP.
    let src = png_transparent_black(64, 64);
    let pipeline = Pipeline::new(
        OptimizationConfig::default()
            .with_smart(true)
            .with_lossless(),
    );

    // Act
    let out = pipeline
        .optimize(&src, Some(ImageFormat::WebP))
        .expect("lossless webp");

    // Assert: pixels must round-trip exactly — smart must not silently swap the
    // requested Lossless mode for a VisuallyLossless quality search.
    let src_img = decode(&src).to_rgba8();
    let out_img = decode(&out.data).to_rgba8();
    assert_eq!(src_img.dimensions(), out_img.dimensions());
    assert_eq!(
        src_img.as_raw(),
        out_img.as_raw(),
        "lossless mode must reproduce the source pixels exactly"
    );
}

#[test]
fn lossless_flag_survives_smart_search_for_jpeg() {
    // JPEG "lossless" is documented as near-lossless (q=100, 4:4:4). Smart used
    // to overwrite jpeg.mode with VisuallyLossless and search quality downwards,
    // so --lossless produced an ordinary lossy file.
    let src = png_noise(192, 144);
    let lossless = Pipeline::new(
        OptimizationConfig::default()
            .with_smart(true)
            .with_lossless(),
    )
    .optimize(&src, Some(ImageFormat::JPEG))
    .expect("lossless jpeg");

    let normal = Pipeline::new(
        OptimizationConfig::default()
            .with_smart(true)
            .with_quality(75),
    )
    .optimize(&src, Some(ImageFormat::JPEG))
    .expect("q75 jpeg");

    assert!(
        lossless.optimized_size > normal.optimized_size * 2,
        "--lossless JPEG ({} B) must be far larger than a q75 search result ({} B)",
        lossless.optimized_size,
        normal.optimized_size
    );
}

// --- resize contract ---------------------------------------------------------

#[test]
fn max_edge_is_applied_even_when_smart_falls_back_to_the_original() {
    // Arrange: noise PNG — nothing shrinks it, so the never-inflate guard fires.
    let src = png_noise(600, 400);
    let cfg = OptimizationConfig::default()
        .with_smart(true)
        .with_max_edge(Some(200));
    let pipeline = Pipeline::new(cfg);

    // Act
    let out = pipeline.optimize(&src, None).expect("resize + smart");

    // Assert: a requested resize is a user instruction, not an optimisation —
    // returning the untouched original silently discards it.
    let img = decode(&out.data);
    assert!(
        img.width().max(img.height()) <= 200,
        "expected longest edge <= 200, got {}x{}",
        img.width(),
        img.height()
    );
}

// --- robustness --------------------------------------------------------------

#[test]
fn malformed_input_errors_instead_of_panicking() {
    let pipeline = Pipeline::new(OptimizationConfig::default());
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "truncated png",
            b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec(),
        ),
        ("png header only", b"\x89PNG\r\n\x1a\n".repeat(2)),
        (
            "truncated jpeg",
            b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01".to_vec(),
        ),
        ("riff not webp", b"RIFF\x00\x00\x00\x00XXXX".to_vec()),
        ("ftyp heic no payload", {
            let mut v = vec![0u8; 24];
            v[0..4].copy_from_slice(&24u32.to_be_bytes());
            v[4..8].copy_from_slice(b"ftyp");
            v[8..12].copy_from_slice(b"heic");
            v
        }),
        ("all zeroes", vec![0u8; 64]),
    ];

    for (name, data) in cases {
        // Must return Err (or Ok), never unwind.
        let res = pipeline.optimize(&data, None);
        if let Ok(ok) = res {
            assert!(!ok.data.is_empty(), "{name}: empty output");
        }
    }
}

#[test]
fn oversized_webp_dimension_errors_instead_of_panicking() {
    // libwebp refuses any side above 16383. The `webp` crate's encode_lossless()
    // unwraps that error, so an unguarded call takes the whole process down.
    let src = {
        // 16400 x 4 stays tiny as a PNG but is out of range for WebP.
        let img = RgbaImage::from_fn(16_400, 4, |x, _| {
            Rgba([(x % 251) as u8, 40, 90, if x % 7 == 0 { 0 } else { 255 }])
        });
        let mut out = Vec::new();
        DynamicImage::ImageRgba8(img)
            .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
            .expect("encode wide png");
        out
    };

    let pipeline = Pipeline::new(OptimizationConfig::default().with_smart(true));
    let res = pipeline.optimize(&src, Some(ImageFormat::WebP));
    assert!(
        res.is_err(),
        "WebP encode above 16383 px must report an error, not panic"
    );
}

// --- metadata contract -------------------------------------------------------

#[test]
fn never_inflate_fallback_still_strips_metadata() {
    // Arrange: a JPEG carrying an APP1/EXIF blob that will not shrink further.
    let mut jpeg = Vec::new();
    {
        let img = image::RgbImage::from_fn(48, 48, |x, y| {
            image::Rgb([(x * 5) as u8, (y * 5) as u8, 128])
        });
        DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut jpeg), image::ImageFormat::Jpeg)
            .expect("encode jpeg");
    }
    // Splice a fake EXIF APP1 right after SOI.
    let marker = b"GPSLatitudeSECRET";
    let mut app1 = vec![0xff, 0xe1];
    let payload_len = 2 + 6 + marker.len();
    app1.extend_from_slice(&(payload_len as u16).to_be_bytes());
    app1.extend_from_slice(b"Exif\x00\x00");
    app1.extend_from_slice(marker);
    let mut with_exif = jpeg[..2].to_vec();
    with_exif.extend_from_slice(&app1);
    with_exif.extend_from_slice(&jpeg[2..]);

    let cfg = OptimizationConfig::default()
        .with_smart(false)
        .with_quality(100);
    assert!(!cfg.preserve_metadata, "default must strip metadata");
    let out = Pipeline::new(cfg)
        .optimize(&with_exif, Some(ImageFormat::JPEG))
        .expect("jpeg -> jpeg");

    let found = out
        .data
        .windows(marker.len())
        .any(|w| w == marker.as_slice());
    assert!(
        !found,
        "preserve_metadata=false must not return bytes that still carry EXIF"
    );
}
