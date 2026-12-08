use std::sync::Arc;
use std::time::Instant;

use rayon::prelude::*;

use crate::OpticaError;
use crate::config::{OptimizationConfig, OutputFormat};
use crate::error::Result;
use crate::format::ImageFormat;
use crate::hdr::{detect_hdr, optimize_hdr};
use crate::pipeline::results::{BatchItem, BatchResult, OptimizationResult};
use crate::smart::optimize_smart;

#[cfg(feature = "avif")]
use super::super::formats::optimize_avif;
#[cfg(feature = "heic")]
use super::super::formats::optimize_heic;
use super::super::formats::{optimize_jpeg, optimize_png, optimize_webp};

/// Shared optimization engine. Thread pool is created once and reused.
#[derive(Clone)]
pub struct Pipeline {
    config: OptimizationConfig,
    pool: Arc<rayon::ThreadPool>,
}

/// Per-call options that do not rebuild the pool.
#[derive(Debug, Clone, Default)]
pub struct OptimizeOptions<'a> {
    pub target_format: Option<ImageFormat>,
    /// When set, overrides `Pipeline`'s stored config for this call only.
    pub config: Option<&'a OptimizationConfig>,
    /// Demo preprocess: RGB channel rotate (applied after decode, before encode).
    pub glitch: bool,
}

impl Pipeline {
    pub fn new(config: OptimizationConfig) -> Self {
        let threads = config.threads.max(1);
        let pool = Arc::new(
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap_or_else(|_| {
                    rayon::ThreadPoolBuilder::new()
                        .build()
                        .expect("rayon thread pool")
                }),
        );

        Self { config, pool }
    }

    pub fn config(&self) -> &OptimizationConfig {
        &self.config
    }

    pub fn optimize(
        &self,
        data: &[u8],
        target_format: Option<ImageFormat>,
    ) -> Result<OptimizationResult> {
        self.optimize_with(
            data,
            OptimizeOptions {
                target_format,
                config: None,
                glitch: false,
            },
        )
    }

    pub fn optimize_with(
        &self,
        data: &[u8],
        opts: OptimizeOptions<'_>,
    ) -> Result<OptimizationResult> {
        let config = opts.config.unwrap_or(&self.config);
        let input_format = ImageFormat::from_bytes(data)
            .ok_or_else(|| OpticaError::UnsupportedFormat("Unknown image format".into()))?;

        let start = Instant::now();

        // Auto → keep source format. Explicit -f / default_output overrides.
        let output_format = resolve_output(opts.target_format, config.default_output, input_format);
        let keep_source =
            opts.target_format.is_none() && matches!(config.default_output, OutputFormat::Auto);

        // Apple / ISO gain-map HDR: handle before SDR bake (smart would strip aux).
        // Glitch forces the normal SDR path (intentional destructive preprocess).
        if !opts.glitch
            && let Some(info) = detect_hdr(data)
            && let Some(result) = optimize_hdr(data, &info, config, opts.target_format, start)?
        {
            return Ok(result);
        }

        // Optional smart quality search within one format (auto may remount
        // photo PNG → WebP inside smart; forced -f keeps the chosen container).
        if config.smart && !opts.glitch {
            return optimize_smart(
                data,
                input_format,
                output_format,
                keep_source,
                config,
                false,
                start,
            );
        }

        tracing::debug!(
            "Optimizing: {input_format:?} -> {output_format:?} ({} bytes, glitch={})",
            data.len(),
            opts.glitch
        );

        match input_format {
            ImageFormat::PNG => optimize_png(data, output_format, config, opts.glitch),
            ImageFormat::JPEG => optimize_jpeg(data, output_format, config, opts.glitch),
            ImageFormat::WebP => optimize_webp(data, output_format, config, opts.glitch),
            ImageFormat::AVIF => {
                #[cfg(feature = "avif")]
                {
                    optimize_avif(data, output_format, config, opts.glitch)
                }
                #[cfg(not(feature = "avif"))]
                {
                    let _ = (data, output_format, config, opts.glitch);
                    Err(OpticaError::UnsupportedFormat(
                        "AVIF support was not compiled in (enable feature `avif`)".into(),
                    ))
                }
            }
            ImageFormat::HEIC => {
                #[cfg(feature = "heic")]
                {
                    optimize_heic(data, output_format, config, opts.glitch)
                }
                #[cfg(not(feature = "heic"))]
                {
                    let _ = (data, output_format, config, opts.glitch);
                    Err(OpticaError::UnsupportedFormat(
                        "HEIC support was not compiled in (enable feature `heic`)".into(),
                    ))
                }
            }
        }
    }

    pub fn optimize_file(
        &self,
        path: &std::path::Path,
        target_format: Option<ImageFormat>,
    ) -> Result<OptimizationResult> {
        let data = std::fs::read(path)?;
        self.optimize(&data, target_format)
    }

    pub fn optimize_batch(
        &self,
        paths: &[std::path::PathBuf],
        output_format: Option<ImageFormat>,
    ) -> BatchResult {
        let named: Vec<(String, std::path::PathBuf)> = paths
            .iter()
            .map(|p| (p.display().to_string(), p.clone()))
            .collect();

        let start = Instant::now();
        let items: Vec<BatchItem> = self.pool.install(|| {
            named
                .par_iter()
                .map(|(name, path)| {
                    let result = std::fs::read(path)
                        .map_err(OpticaError::from)
                        .and_then(|data| {
                            self.optimize_with(
                                &data,
                                OptimizeOptions {
                                    target_format: output_format,
                                    config: None,
                                    glitch: false,
                                },
                            )
                        });
                    BatchItem {
                        name: name.clone(),
                        result,
                    }
                })
                .collect()
        });

        BatchResult::from_items(items, start.elapsed().as_millis() as u64)
    }

    /// Parallel in-memory batch using the same [`OptimizeOptions`] as single-file.
    pub fn optimize_batch_bytes(
        &self,
        items: &[(String, Vec<u8>)],
        opts: OptimizeOptions<'_>,
    ) -> BatchResult {
        let start = Instant::now();
        let items: Vec<BatchItem> = self.pool.install(|| {
            items
                .par_iter()
                .map(|(name, data)| BatchItem {
                    name: name.clone(),
                    result: self.optimize_with(data, opts.clone()),
                })
                .collect()
        });

        BatchResult::from_items(items, start.elapsed().as_millis() as u64)
    }
}

fn resolve_output(
    target: Option<ImageFormat>,
    default_output: OutputFormat,
    input_format: ImageFormat,
) -> ImageFormat {
    let resolved = match target {
        Some(fmt) => fmt,
        None => match default_output {
            OutputFormat::PNG => ImageFormat::PNG,
            OutputFormat::JPEG => ImageFormat::JPEG,
            OutputFormat::WebP => ImageFormat::WebP,
            OutputFormat::AVIF => ImageFormat::AVIF,
            // Keep the source container (JPEG stays JPEG, …).
            OutputFormat::Auto => input_format,
        },
    };
    // HEIC is decode-only — never emit .heic; default photo export is JPEG.
    if matches!(resolved, ImageFormat::HEIC) {
        ImageFormat::JPEG
    } else {
        resolved
    }
}
