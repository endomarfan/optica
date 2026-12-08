#[cfg(test)]
mod tests {
    use image::ImageEncoder;
    use optica_core::{ImageFormat, OptimizationConfig};

    #[test]
    fn test_format_detection_png() {
        let data = include_bytes!("../tests/fixtures/white_pixel.png");
        assert_eq!(ImageFormat::from_bytes(data), Some(ImageFormat::PNG));
    }

    #[test]
    fn test_format_detection_magic() {
        assert_eq!(
            ImageFormat::from_bytes(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x00"),
            Some(ImageFormat::PNG)
        );
        assert_eq!(
            ImageFormat::from_bytes(b"\xff\xd8\xff\x00\x00\x00\x00\x00\x00\x00\x00\x00"),
            Some(ImageFormat::JPEG)
        );
    }

    #[test]
    fn test_format_from_extension() {
        assert_eq!(ImageFormat::from_extension("png"), Some(ImageFormat::PNG));
        assert_eq!(ImageFormat::from_extension("jpg"), Some(ImageFormat::JPEG));
        assert_eq!(ImageFormat::from_extension("jpeg"), Some(ImageFormat::JPEG));
        assert_eq!(ImageFormat::from_extension("webp"), Some(ImageFormat::WebP));
        assert_eq!(ImageFormat::from_extension("avif"), Some(ImageFormat::AVIF));
        assert_eq!(ImageFormat::from_extension("heic"), Some(ImageFormat::HEIC));
        assert_eq!(ImageFormat::from_extension("heif"), Some(ImageFormat::HEIC));
        assert_eq!(ImageFormat::from_extension("XYZ"), None);
    }

    #[test]
    fn test_heic_magic() {
        // Minimal ftyp: major brand heic
        let mut buf = vec![0u8; 24];
        buf[0..4].copy_from_slice(&24u32.to_be_bytes());
        buf[4..8].copy_from_slice(b"ftyp");
        buf[8..12].copy_from_slice(b"heic");
        buf[12..16].copy_from_slice(&0u32.to_be_bytes());
        buf[16..20].copy_from_slice(b"mif1");
        buf[20..24].copy_from_slice(b"heic");
        assert_eq!(ImageFormat::from_bytes(&buf), Some(ImageFormat::HEIC));
    }

    #[test]
    #[cfg(feature = "heic")]
    fn test_heic_to_jpeg_and_webp() {
        use optica_core::Pipeline;

        let data = include_bytes!("../tests/fixtures/sample.heic");
        assert_eq!(ImageFormat::from_bytes(data), Some(ImageFormat::HEIC));

        let pipeline = Pipeline::new(
            OptimizationConfig::default()
                .with_quality(70)
                .with_smart(false),
        );

        // auto → JPEG (no HEIC encode)
        let auto = pipeline.optimize(data, None).expect("heic auto");
        assert_eq!(auto.original_format, ImageFormat::HEIC);
        assert_eq!(auto.output_format, ImageFormat::JPEG);
        assert!(auto.data.starts_with(b"\xff\xd8\xff"));
        assert!(auto.optimized_size > 0);

        let webp = pipeline
            .optimize(data, Some(ImageFormat::WebP))
            .expect("heic→webp");
        assert_eq!(webp.output_format, ImageFormat::WebP);
        assert!(webp.data.starts_with(b"RIFF"));
    }

    #[test]
    fn test_format_supports_transparency() {
        assert!(ImageFormat::PNG.supports_transparency());
        assert!(ImageFormat::WebP.supports_transparency());
        assert!(ImageFormat::AVIF.supports_transparency());
        assert!(!ImageFormat::JPEG.supports_transparency());
    }

    #[test]
    fn test_webp_magic() {
        // RIFF....WEBP
        let mut buf = vec![0u8; 12];
        buf[0..4].copy_from_slice(b"RIFF");
        buf[8..12].copy_from_slice(b"WEBP");
        assert_eq!(ImageFormat::from_bytes(&buf), Some(ImageFormat::WebP));
    }

    #[test]
    fn test_avif_magic() {
        // Minimal ftyp box: size=24, major brand avif
        let mut buf = vec![0u8; 24];
        buf[0..4].copy_from_slice(&24u32.to_be_bytes());
        buf[4..8].copy_from_slice(b"ftyp");
        buf[8..12].copy_from_slice(b"avif");
        buf[12..16].copy_from_slice(&0u32.to_be_bytes()); // minor version
        buf[16..20].copy_from_slice(b"avif");
        buf[20..24].copy_from_slice(b"mif1");
        assert_eq!(ImageFormat::from_bytes(&buf), Some(ImageFormat::AVIF));
    }

    #[test]
    fn test_default_config() {
        let config = OptimizationConfig::default();
        assert!(config.quality > 0);
        assert!(config.quality <= 100);
        assert!(config.threads > 0);
        assert!(config.smart, "smart quality on by default (TinyPNG-style)");
    }

    #[test]
    fn test_config_quality_clamp() {
        let config = OptimizationConfig::default().with_quality(200);
        assert_eq!(config.quality, 100);
        let config = OptimizationConfig::default().with_quality(0);
        assert_eq!(config.quality, 0);
    }

    #[test]
    fn test_config_from_toml() {
        let toml_str = r#"
quality = 75
threads = 4
preserve_metadata = true

[png]
mode = "lossless"
adaptive_filtering = false
quantize = true
quant_quality_min = 0
quant_quality_max = 70
quant_speed = 4
quant_dither = 0.5

[jpeg]
progressive = true
optimize_huffman = false
content_aware = false
"#;
        let config: OptimizationConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.quality, 75);
        assert_eq!(config.threads, 4);
        assert!(config.preserve_metadata);
        assert!(matches!(
            config.png.mode,
            optica_core::config::CompressionMode::Lossless
        ));
        assert!(!config.png.adaptive_filtering);
        assert!(config.png.quantize);
        assert_eq!(config.png.quant_quality_min, 0);
        assert_eq!(config.png.quant_quality_max, 70);
        assert_eq!(config.png.quant_speed, 4);
        assert!((config.png.quant_dither - 0.5).abs() < f32::EPSILON);
        assert!(!config.jpeg.optimize_huffman);
        assert!(!config.jpeg.content_aware);
    }

    #[test]
    fn test_png_optimize_reduces_or_keeps_size() {
        use optica_core::Pipeline;

        let data = include_bytes!("../tests/fixtures/white_pixel.png");
        let pipeline = Pipeline::new(OptimizationConfig::default());
        let result = pipeline
            .optimize(data, Some(ImageFormat::PNG))
            .expect("png optimize");

        assert_eq!(result.output_format, ImageFormat::PNG);
        assert!(result.optimized_size > 0);
        assert!(
            result.optimized_size <= result.original_size,
            "must not inflate: {} > {}",
            result.optimized_size,
            result.original_size
        );
        // Valid PNG magic after optimization.
        assert!(result.data.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn test_auto_keeps_source_format() {
        use optica_core::Pipeline;

        let data = include_bytes!("../tests/fixtures/white_pixel.png");
        let pipeline = Pipeline::new(OptimizationConfig::default());
        let result = pipeline.optimize(data, None).expect("auto optimize");
        assert_eq!(result.original_format, ImageFormat::PNG);
        assert_eq!(result.output_format, ImageFormat::PNG);
        assert!(result.data.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn test_explicit_webp_encode() {
        use optica_core::Pipeline;

        let img = image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([(x * 3) as u8, (y * 5) as u8, 128])
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();

        let pipeline = Pipeline::new(OptimizationConfig::default().with_quality(70));
        let result = pipeline
            .optimize(&png, Some(ImageFormat::WebP))
            .expect("png->webp");
        assert_eq!(result.output_format, ImageFormat::WebP);
        assert!(result.data.starts_with(b"RIFF"));
        assert_eq!(&result.data[8..12], b"WEBP");
        assert!(result.optimized_size > 0);
    }

    #[test]
    fn test_explicit_avif_encode() {
        use optica_core::Pipeline;

        let img = image::RgbImage::from_fn(48, 48, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 3) as u8, 200])
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();

        let pipeline = Pipeline::new(OptimizationConfig::default().with_quality(60));
        let result = pipeline
            .optimize(&png, Some(ImageFormat::AVIF))
            .expect("png->avif");
        assert_eq!(result.output_format, ImageFormat::AVIF);
        assert_eq!(
            ImageFormat::from_bytes(&result.data),
            Some(ImageFormat::AVIF)
        );
        assert!(result.optimized_size > 0);
        assert!(result.data.len() > 32);
    }

    #[test]
    fn test_avif_input_auto_reencodes() {
        use optica_core::Pipeline;

        let img = image::RgbImage::from_fn(48, 48, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 3) as u8, 200])
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();

        let pipeline = Pipeline::new(OptimizationConfig::default().with_quality(60));
        let avif = pipeline
            .optimize(&png, Some(ImageFormat::AVIF))
            .expect("png->avif");

        // AVIF on the input side used to hard-error. Auto must keep AVIF and
        // produce something dav1d can decode back with the same dimensions.
        let out = pipeline
            .optimize(&avif.data, None)
            .expect("avif input -> auto");
        assert_eq!(out.original_format, ImageFormat::AVIF);
        assert_eq!(out.output_format, ImageFormat::AVIF);
        let decoded = image::load_from_memory(&out.data).expect("decode avif output");
        assert_eq!((decoded.width(), decoded.height()), (48, 48));
    }

    #[test]
    fn test_avif_input_converts_to_jpeg() {
        use optica_core::Pipeline;

        let img = image::RgbImage::from_fn(48, 48, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 3) as u8, 200])
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();

        let pipeline = Pipeline::new(OptimizationConfig::default().with_quality(60));
        let avif = pipeline
            .optimize(&png, Some(ImageFormat::AVIF))
            .expect("png->avif");
        let jpeg = pipeline
            .optimize(&avif.data, Some(ImageFormat::JPEG))
            .expect("avif input -> jpeg");
        assert_eq!(jpeg.output_format, ImageFormat::JPEG);
        assert!(jpeg.data.starts_with(b"\xff\xd8\xff"));
    }

    #[test]
    fn test_avif_input_with_smart_search() {
        // The default config has smart on; AVIF input used to error before the
        // decoder existed. Now smart also *scores* AVIF candidates (binary search).
        use optica_core::Pipeline;

        let img = image::RgbImage::from_fn(96, 96, |x, y| {
            image::Rgb([(x * 2) as u8, (y * 2) as u8, (x % 5) as u8 * 40 + 60])
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();

        let pipeline = Pipeline::new(OptimizationConfig::default().with_quality(75));
        let avif = pipeline
            .optimize(&png, Some(ImageFormat::AVIF))
            .expect("png->avif");
        let out = pipeline
            .optimize(&avif.data, None)
            .expect("avif input with smart");
        assert_eq!(out.output_format, ImageFormat::AVIF);
        assert!(out.optimized_size > 0);
    }

    #[test]
    fn test_auto_on_jpeg_stays_jpeg() {
        use optica_core::Pipeline;

        let img = image::RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([(x * 3) as u8, (y * 5) as u8, 90])
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();

        let pipeline = Pipeline::new(OptimizationConfig::default().with_quality(70));
        // First make a JPEG, then auto-optimize that JPEG — must stay JPEG.
        let jpeg = pipeline
            .optimize(&png, Some(ImageFormat::JPEG))
            .expect("to jpeg");
        let auto = pipeline.optimize(&jpeg.data, None).expect("auto jpeg");
        assert_eq!(auto.original_format, ImageFormat::JPEG);
        assert_eq!(auto.output_format, ImageFormat::JPEG);
        assert!(auto.data.starts_with(b"\xff\xd8\xff"));
    }

    #[test]
    fn test_png_to_jpeg_uses_mozjpeg_and_respects_quality() {
        use optica_core::Pipeline;

        // Noisy gradient PNG: larger as PNG, compresses well as JPEG.
        let img = image::RgbImage::from_fn(128, 128, |x, y| {
            image::Rgb([
                (x.wrapping_mul(3) + y) as u8,
                (y.wrapping_mul(5)) as u8,
                (x.wrapping_add(y * 7)) as u8,
            ])
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();

        let config = OptimizationConfig::default().with_quality(70);
        let pipeline = Pipeline::new(config);
        let result = pipeline
            .optimize(&png, Some(ImageFormat::JPEG))
            .expect("png->jpeg");

        assert_eq!(result.output_format, ImageFormat::JPEG);
        assert!(result.data.starts_with(b"\xff\xd8\xff"));
        assert!(
            result.optimized_size < result.original_size,
            "JPEG should beat raw PNG for photos: jpeg={} png={}",
            result.optimized_size,
            result.original_size
        );
        // 128x128 gradient at q70 should be well under 15 KB with mozjpeg.
        assert!(
            result.optimized_size < 15_000,
            "unexpectedly large JPEG: {}",
            result.optimized_size
        );
    }

    #[test]
    fn test_jpeg_never_inflates() {
        use optica_core::Pipeline;

        // Tiny solid JPEG from PNG conversion first.
        let img = image::RgbImage::from_pixel(32, 32, image::Rgb([10, 20, 30]));
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();

        let pipeline = Pipeline::new(OptimizationConfig::default().with_quality(85));
        let jpeg = pipeline
            .optimize(&png, Some(ImageFormat::JPEG))
            .expect("to jpeg");

        // Re-optimize the already-optimized JPEG — must not grow.
        let again = pipeline
            .optimize(&jpeg.data, Some(ImageFormat::JPEG))
            .expect("re-optimize jpeg");

        assert!(
            again.optimized_size <= again.original_size,
            "re-optimize inflated: {} > {}",
            again.optimized_size,
            again.original_size
        );
    }

    fn synthetic_noisy_png(w: u32, h: u32) -> Vec<u8> {
        // SplitMix32 stream — high entropy so oxipng cannot crush it losslessly.
        let mut n = 0x1234_5678u32;
        let img = image::RgbImage::from_fn(w, h, |_x, _y| {
            n = n.wrapping_add(0x9E37_79B9);
            let mut z = n;
            z = (z ^ (z >> 16)).wrapping_mul(0x85eb_ca6b);
            z = (z ^ (z >> 13)).wrapping_mul(0xc2b2_ae35);
            z ^= z >> 16;
            image::Rgb([(z >> 16) as u8, (z >> 8) as u8, z as u8])
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
        png
    }

    #[test]
    fn test_png_photo_keeps_full_color_path() {
        use optica_core::Pipeline;

        // High-entropy photo-like noise → ContentKind::Photo → no imagequant.
        let png = synthetic_noisy_png(96, 96);
        let mut cfg = OptimizationConfig::default().with_quality(75);
        cfg.png.quantize = true;
        cfg.png.mode = optica_core::config::CompressionMode::VisuallyLossless;
        let out = Pipeline::new(cfg)
            .optimize(&png, Some(ImageFormat::PNG))
            .expect("photo png");
        assert!(out.data.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoded = image::load_from_memory(&out.data).expect("decode");
        assert_eq!(decoded.width(), 96);
        // Full-color path should not collapse to a tiny indexed file.
        assert!(
            out.optimized_size > 2_000,
            "photo PNG should stay full-color, got {} bytes",
            out.optimized_size
        );
    }

    #[test]
    fn test_png_photo_large_fixture_not_indexed() {
        use optica_core::Pipeline;

        // Regression: few unique colors + high chroma used to classify as Graphic
        // and imagequant to 8-bit palette (dull colors). Must stay truecolor RGB.
        let data = include_bytes!("../tests/fixtures/photo_large.png");
        let mut cfg = OptimizationConfig::default().with_quality(75);
        cfg.png.quantize = true;
        cfg.png.mode = optica_core::config::CompressionMode::VisuallyLossless;
        let out = Pipeline::new(cfg)
            .optimize(data, Some(ImageFormat::PNG))
            .expect("photo_large png");
        assert!(out.data.starts_with(b"\x89PNG\r\n\x1a\n"));
        // IHDR: color type byte (0 grey, 2 RGB, 3 indexed, 4 greya, 6 rgba)
        let ihdr = out
            .data
            .windows(4)
            .position(|w| w == b"IHDR")
            .expect("IHDR");
        let color_type = out.data[ihdr + 4 + 8 + 1];
        assert_ne!(
            color_type, 3,
            "photo_large must not be palette/indexed PNG (was quantize bug)"
        );
        assert!(
            color_type == 2 || color_type == 6,
            "expected RGB/RGBA, got color_type={color_type}"
        );
        // Indexed path historically ~9 KB; full-color oxipng ~15 KB+ on this fixture.
        assert!(
            out.optimized_size > 12_000,
            "photo_large full-color should not collapse like palette, got {} bytes",
            out.optimized_size
        );
    }

    #[test]
    fn test_png_graphic_quantize_shrinks() {
        use optica_core::Pipeline;

        // Few flat colors → graphic → imagequant.
        let img = image::RgbImage::from_fn(96, 96, |x, y| {
            if x < 48 && y < 48 {
                image::Rgb([220, 40, 40])
            } else if x >= 48 && y < 48 {
                image::Rgb([40, 180, 60])
            } else if x < 48 {
                image::Rgb([40, 80, 220])
            } else {
                image::Rgb([240, 240, 240])
            }
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();

        let mut lossy = OptimizationConfig::default().with_quality(85);
        lossy.png.quantize = true;
        lossy.png.mode = optica_core::config::CompressionMode::VisuallyLossless;

        let mut lossless = OptimizationConfig::default().with_quality(85);
        lossless.png.quantize = false;
        lossless.png.mode = optica_core::config::CompressionMode::Lossless;

        let lossy_out = Pipeline::new(lossy)
            .optimize(&png, Some(ImageFormat::PNG))
            .expect("graphic quant");
        let lossless_out = Pipeline::new(lossless)
            .optimize(&png, Some(ImageFormat::PNG))
            .expect("graphic lossless");

        assert!(lossy_out.data.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(
            lossy_out.optimized_size <= lossless_out.optimized_size,
            "graphic quantize should not inflate: quant={} oxipng={}",
            lossy_out.optimized_size,
            lossless_out.optimized_size
        );
    }

    #[test]
    fn test_hdr_jpeg_passthrough_preserves_bytes() {
        use optica_core::{HdrMode, Pipeline, detect_hdr};

        // Minimal JPEG with Ultra HDR XMP marker (not a real photo).
        let mut jpeg = b"\xff\xd8\xff\xe1\x00\x40".to_vec();
        jpeg.extend_from_slice(b"http://ns.adobe.com/hdr-gain-map/1.0/");
        jpeg.extend_from_slice(&[0u8; 64]);
        jpeg.extend_from_slice(b"\xff\xd9");

        assert!(detect_hdr(&jpeg).is_some());

        let pipeline = Pipeline::new(
            OptimizationConfig::default()
                .with_smart(true)
                .with_hdr(HdrMode::Passthrough),
        );
        let out = pipeline.optimize(&jpeg, None).expect("hdr passthrough");
        assert_eq!(out.output_format, ImageFormat::JPEG);
        assert_eq!(out.data, jpeg, "explicit passthrough keeps original bytes");
        assert_eq!(out.savings_percent, 0.0);
    }

    #[test]
    fn test_hdr_auto_converts_via_sdr() {
        use optica_core::{HdrMode, Pipeline, detect_hdr};

        // Valid small JPEG + inject HDR marker so detect_hdr fires.
        let img = image::RgbImage::from_fn(48, 48, |x, y| {
            image::Rgb([(x * 3) as u8, (y * 3) as u8, 90])
        });
        let mut jpeg = Vec::new();
        {
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90);
            enc.encode(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
        }
        // Insert marker before EOI (still decodable as JPEG for most decoders).
        if jpeg.ends_with(b"\xff\xd9") {
            jpeg.truncate(jpeg.len() - 2);
        }
        jpeg.extend_from_slice(b"HDRGainMap");
        jpeg.extend_from_slice(b"\xff\xd9");
        assert!(detect_hdr(&jpeg).is_some());

        let pipeline = Pipeline::new(
            OptimizationConfig::default()
                .with_smart(false)
                .with_quality(80)
                .with_hdr(HdrMode::Auto),
        );
        let out = pipeline.optimize(&jpeg, None).expect("hdr auto convert");
        assert_eq!(out.output_format, ImageFormat::JPEG);
        assert!(out.data.starts_with(b"\xff\xd8\xff"));
        // Must re-encode (not byte-identical passthrough).
        assert_ne!(out.data, jpeg, "auto should convert via SDR path");
    }

    #[test]
    fn test_hdr_reencode_errors_when_backend_missing() {
        use optica_core::{HdrMode, Pipeline};

        let mut jpeg = b"\xff\xd8\xff\xe1\x00\x40".to_vec();
        jpeg.extend_from_slice(b"HDRGainMap");
        jpeg.extend_from_slice(b"\xff\xd9");

        let pipeline = Pipeline::new(OptimizationConfig::default().with_hdr(HdrMode::Reencode));
        let err = pipeline
            .optimize(&jpeg, None)
            .expect_err("reencode unavailable");
        let msg = err.to_string();
        assert!(
            msg.contains("HDR reencode") || msg.contains("not available"),
            "unexpected error: {msg}"
        );
    }

    #[test]
    fn test_hdr_sdr_mode_still_encodes_jpeg() {
        use optica_core::{HdrMode, Pipeline};

        // Real encodeable JPEG (tiny 1x1 via solid PNG→JPEG path instead)
        let img = image::RgbImage::from_fn(32, 32, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 4) as u8, 120])
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
        // Not HDR — sdr mode is no-op detect; just ensure hdr config doesn't break SDR
        let pipeline = Pipeline::new(
            OptimizationConfig::default()
                .with_smart(false)
                .with_quality(80)
                .with_hdr(HdrMode::Sdr),
        );
        let out = pipeline
            .optimize(&png, Some(ImageFormat::JPEG))
            .expect("sdr jpeg");
        assert!(out.data.starts_with(b"\xff\xd8\xff"));
    }

    #[test]
    fn test_smart_vivid_photo_stays_colorful() {
        use optica_core::Pipeline;

        // Saturated gradient with noise — mimics camera skin/sky chroma.
        let img = image::RgbImage::from_fn(160, 120, |x, y| {
            let r = 180 + (x % 40) as u8;
            let g = 60 + (y % 50) as u8;
            let b = 40 + ((x + y) % 35) as u8;
            // Mild spatial noise so JPEG has real work.
            let n = ((x.wrapping_mul(17) ^ y.wrapping_mul(31)) % 11) as u8;
            image::Rgb([
                r.saturating_add(n / 3),
                g.saturating_sub(n / 4),
                b.saturating_add(n / 5),
            ])
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();

        let pipeline = Pipeline::new(
            OptimizationConfig::default()
                .with_quality(75)
                .with_smart(true),
        );
        let out = pipeline
            .optimize(&png, Some(ImageFormat::JPEG))
            .expect("smart vivid jpeg");
        assert!(out.data.starts_with(b"\xff\xd8\xff"));
        assert!(out.optimized_size > 0);

        let decoded = image::load_from_memory(&out.data).expect("decode");
        let rgb = decoded.to_rgb8();
        // Mean channel spread should stay vivid (not collapsed to grey).
        let mut sat_sum = 0.0f64;
        let mut n = 0.0f64;
        for p in rgb.pixels() {
            let r = p[0] as f64;
            let g = p[1] as f64;
            let b = p[2] as f64;
            sat_sum += (r - g).abs() + (g - b).abs() + (r - b).abs();
            n += 1.0;
        }
        let mean_sat = sat_sum / n;
        assert!(
            mean_sat > 80.0,
            "smart JPEG washed colors: mean_sat={mean_sat:.1}"
        );
    }

    #[test]
    fn test_smart_keep_source_never_inflates() {
        use optica_core::Pipeline;

        // Already-tiny JPEG: smart keep-source must not emit a larger file.
        let img = image::RgbImage::from_fn(8, 8, |x, y| {
            image::Rgb([(x * 20) as u8, (y * 20) as u8, 100])
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();
        let jpeg = Pipeline::new(
            OptimizationConfig::default()
                .with_quality(90)
                .with_smart(false),
        )
        .optimize(&png, Some(ImageFormat::JPEG))
        .expect("seed jpeg");

        let smart = Pipeline::new(
            OptimizationConfig::default()
                .with_quality(75)
                .with_smart(true),
        );
        // None target → keep_source auto
        let out = smart.optimize(&jpeg.data, None).expect("smart auto");
        assert_eq!(out.output_format, ImageFormat::JPEG);
        assert!(
            out.optimized_size <= out.original_size,
            "smart keep-source must not inflate: {} > {}",
            out.optimized_size,
            out.original_size
        );
    }

    #[test]
    fn test_max_edge_applies_without_smart() {
        use optica_core::Pipeline;

        let png = synthetic_noisy_png(200, 200);
        let config = OptimizationConfig::default()
            .with_quality(70)
            .with_max_edge(Some(100))
            .with_smart(false);
        let pipeline = Pipeline::new(config);
        let result = pipeline
            .optimize(&png, Some(ImageFormat::JPEG))
            .expect("jpeg max_edge");

        assert!(result.data.starts_with(b"\xff\xd8\xff"));
        let decoded = image::load_from_memory(&result.data).expect("decode jpeg");
        assert!(
            decoded.width() <= 100 && decoded.height() <= 100,
            "expected max edge 100, got {}x{}",
            decoded.width(),
            decoded.height()
        );
    }

    #[test]
    fn test_jpeg_two_pass_produces_valid_jpeg() {
        use optica_core::Pipeline;

        let img = image::RgbImage::from_fn(96, 96, |x, y| {
            image::Rgb([
                (x.wrapping_mul(7) + y) as u8,
                (y.wrapping_mul(11)) as u8,
                (x.wrapping_add(y * 3)) as u8,
            ])
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();

        let mut cfg = OptimizationConfig::default().with_quality(75);
        cfg.jpeg.two_pass = true;
        cfg.jpeg.two_pass_step = 10;
        cfg.smart = false;
        let out = Pipeline::new(cfg)
            .optimize(&png, Some(ImageFormat::JPEG))
            .expect("two-pass jpeg");
        assert!(out.data.starts_with(b"\xff\xd8\xff"));
        assert!(out.optimized_size > 0);
        assert!(out.optimized_size < out.original_size);
    }

    #[test]
    fn test_jpeg_graphic_content_aware_encodes() {
        use optica_core::Pipeline;

        // Flat few-color UI-like image.
        let img = image::RgbImage::from_fn(64, 64, |x, y| {
            if x < 32 {
                image::Rgb([255, 0, 0])
            } else if y < 32 {
                image::Rgb([0, 255, 0])
            } else {
                image::Rgb([0, 0, 255])
            }
        });
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgb8,
            )
            .unwrap();

        let pipeline = Pipeline::new(OptimizationConfig::default().with_quality(70));
        let result = pipeline
            .optimize(&png, Some(ImageFormat::JPEG))
            .expect("graphic jpeg");
        assert_eq!(result.output_format, ImageFormat::JPEG);
        assert!(result.data.starts_with(b"\xff\xd8\xff"));
    }

    #[test]
    fn test_smart_auto_photo_png_prefers_webp() {
        use optica_core::Pipeline;

        // High-entropy photo PNG: oxipng barely helps; auto+smart should pick WebP.
        // (Smooth gradients like photo_grad crush well with oxipng alone — not the case.)
        let data = synthetic_noisy_png(192, 192);
        let pipeline = Pipeline::new(
            OptimizationConfig::default()
                .with_quality(75)
                .with_smart(true),
        );
        let out = pipeline
            .optimize(&data, None)
            .expect("smart auto photo png");
        assert_eq!(
            out.output_format,
            ImageFormat::WebP,
            "noisy photo PNG auto should pick WebP, got {} ({} → {} bytes)",
            out.output_format,
            out.original_size,
            out.optimized_size
        );
        assert!(out.data.starts_with(b"RIFF"), "WebP RIFF header");
        assert!(
            out.optimized_size < out.original_size / 2,
            "expected strong save: {} → {}",
            out.original_size,
            out.optimized_size
        );
    }

    #[test]
    fn test_forced_png_stays_png_even_for_photo() {
        use optica_core::Pipeline;

        let data = include_bytes!("../tests/fixtures/photo_grad.png");
        let pipeline = Pipeline::new(
            OptimizationConfig::default()
                .with_quality(75)
                .with_smart(true),
        );
        let out = pipeline
            .optimize(data, Some(ImageFormat::PNG))
            .expect("forced png");
        assert_eq!(out.output_format, ImageFormat::PNG);
        assert!(out.data.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn test_smart_auto_graphic_png_stays_png() {
        use optica_core::Pipeline;

        // UI/icons: auto remount is photo-only; graphics keep PNG (palette/lossless).
        let data = include_bytes!("../tests/fixtures/graphic_ui.png");
        let pipeline = Pipeline::new(
            OptimizationConfig::default()
                .with_quality(75)
                .with_smart(true),
        );
        let out = pipeline
            .optimize(data, None)
            .expect("smart auto graphic png");
        assert_eq!(
            out.output_format,
            ImageFormat::PNG,
            "graphic PNG auto should stay PNG, got {}",
            out.output_format
        );
        assert!(out.data.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn test_smart_auto_alpha_icon_stays_png() {
        use optica_core::Pipeline;

        let data = include_bytes!("../tests/fixtures/icon_alpha.png");
        let pipeline = Pipeline::new(
            OptimizationConfig::default()
                .with_quality(75)
                .with_smart(true),
        );
        let out = pipeline
            .optimize(data, None)
            .expect("smart auto alpha icon");
        assert_eq!(
            out.output_format,
            ImageFormat::PNG,
            "alpha icon auto should stay PNG (graphic), got {}",
            out.output_format
        );
        assert!(out.data.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn test_fixture_photo_to_jpeg_and_webp_shrinks() {
        use optica_core::Pipeline;

        let data = include_bytes!("../tests/fixtures/photo_grad.png");
        let pipeline = Pipeline::new(OptimizationConfig::default().with_quality(70));

        let jpeg = pipeline
            .optimize(data, Some(ImageFormat::JPEG))
            .expect("photo->jpeg");
        assert_eq!(jpeg.output_format, ImageFormat::JPEG);
        assert!(jpeg.data.starts_with(b"\xff\xd8\xff"));
        assert!(
            jpeg.optimized_size < jpeg.original_size,
            "JPEG should shrink photo fixture: {} >= {}",
            jpeg.optimized_size,
            jpeg.original_size
        );

        let webp = pipeline
            .optimize(data, Some(ImageFormat::WebP))
            .expect("photo->webp");
        assert_eq!(webp.output_format, ImageFormat::WebP);
        assert!(webp.data.starts_with(b"RIFF"));
        assert!(
            webp.optimized_size < webp.original_size,
            "WebP should shrink photo fixture: {} >= {}",
            webp.optimized_size,
            webp.original_size
        );
    }

    #[test]
    fn test_fixture_graphic_png_quantize_or_avif() {
        use optica_core::Pipeline;

        let data = include_bytes!("../tests/fixtures/graphic_ui.png");
        let pipeline = Pipeline::new(OptimizationConfig::default().with_quality(75));

        let png = pipeline
            .optimize(data, Some(ImageFormat::PNG))
            .expect("graphic png");
        assert_eq!(png.output_format, ImageFormat::PNG);
        assert!(png.data.starts_with(b"\x89PNG\r\n\x1a\n"));
        // Few-color UI should shrink or stay tiny.
        assert!(png.optimized_size <= png.original_size);

        let avif = pipeline
            .optimize(data, Some(ImageFormat::AVIF))
            .expect("graphic->avif");
        assert_eq!(avif.output_format, ImageFormat::AVIF);
        assert_eq!(ImageFormat::from_bytes(&avif.data), Some(ImageFormat::AVIF));
        assert!(avif.optimized_size > 0);
    }

    #[test]
    fn test_fixture_alpha_icon_to_webp_keeps_transparency_path() {
        use optica_core::Pipeline;

        let data = include_bytes!("../tests/fixtures/icon_alpha.png");
        assert_eq!(ImageFormat::from_bytes(data), Some(ImageFormat::PNG));

        let pipeline = Pipeline::new(OptimizationConfig::default().with_quality(80));
        let webp = pipeline
            .optimize(data, Some(ImageFormat::WebP))
            .expect("alpha->webp");
        assert_eq!(webp.output_format, ImageFormat::WebP);
        assert!(webp.data.starts_with(b"RIFF"));
        assert_eq!(&webp.data[8..12], b"WEBP");
        // Alpha UI often compresses well as lossless/lossy WebP.
        assert!(webp.optimized_size > 0);
    }

    #[test]
    fn test_config_avif_from_toml() {
        let toml_str = r#"
quality = 72

[avif]
mode = "lossy"
speed = 8
color_depth = 10
alpha_quality = 90
"#;
        let config: OptimizationConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(config.quality, 72);
        assert!(matches!(
            config.avif.mode,
            optica_core::config::CompressionMode::Lossy
        ));
        assert_eq!(config.avif.speed, 8);
        assert_eq!(config.avif.color_depth, 10);
        assert_eq!(config.avif.alpha_quality, Some(90));
    }
}
