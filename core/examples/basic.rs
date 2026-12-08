use optica_core::{OptimizationConfig, Pipeline};

fn main() -> anyhow::Result<()> {
    let config = OptimizationConfig::default();
    let pipeline = Pipeline::new(config);

    let img = image::RgbaImage::from_fn(256, 256, |x, y| {
        let r = (x as u8).wrapping_mul(y as u8);
        let g = (x as u8).wrapping_add(y as u8);
        let b = 128u8;
        image::Rgba([r, g, b, 255])
    });

    let mut png_buf = Vec::new();
    let encoder = image::codecs::png::PngEncoder::new(&mut png_buf);
    image::ImageEncoder::write_image(
        encoder,
        img.as_raw(),
        img.width(),
        img.height(),
        image::ExtendedColorType::Rgba8,
    )?;

    println!("Original: {} bytes", png_buf.len());

    let result = pipeline.optimize(&png_buf, None)?;

    println!(
        "Optimized: {:?} -> {:?}, {} bytes ({:.1}% smaller, {}ms)",
        result.original_format,
        result.output_format,
        result.optimized_size,
        result.savings_percent,
        result.duration_ms,
    );

    Ok(())
}
