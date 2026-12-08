use serde::{Deserialize, Serialize};

/// How to handle Apple / ISO gain-map HDR photos.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum HdrMode {
    /// Reencode when a mux backend exists; otherwise SDR convert (decode base + smart).
    /// Use [`HdrMode::Passthrough`] to keep original HDR bytes.
    #[default]
    Auto,
    /// Copy original bytes unchanged.
    Passthrough,
    /// Compress base + gain map and remux (errors if backend unavailable).
    Reencode,
    /// Decode to SDR and run the normal smart path (HDR look discarded intentionally).
    Sdr,
}

impl HdrMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Passthrough => "passthrough",
            Self::Reencode => "reencode",
            Self::Sdr => "sdr",
        }
    }
}

impl std::fmt::Display for HdrMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for HdrMode {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "passthrough" | "pass" | "copy" => Ok(Self::Passthrough),
            "reencode" | "re-encode" | "compress" => Ok(Self::Reencode),
            "sdr" | "flatten" => Ok(Self::Sdr),
            other => Err(format!(
                "invalid hdr mode '{other}' (use auto, passthrough, reencode, sdr)"
            )),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptimizationConfig {
    #[serde(default = "default_quality")]
    pub quality: u8,

    #[serde(default = "default_threads")]
    pub threads: usize,

    #[serde(default)]
    pub default_output: OutputFormat,

    #[serde(default)]
    pub preserve_metadata: bool,

    /// Perceptual quality search within the chosen format (TinyPNG-style).
    /// Default **on**: tries lower quality while the image still looks close enough.
    /// Disable with `smart = false` or CLI `--no-smart` for a single fixed-quality encode.
    #[serde(default = "default_true")]
    pub smart: bool,

    /// How to handle Apple / ISO gain-map HDR photos.
    /// Default **auto**: convert via SDR path until reencode ships; use `passthrough` to keep HDR.
    #[serde(default)]
    pub hdr: HdrMode,

    /// Downscale so the longest edge is at most this many pixels (None = no resize).
    #[serde(default)]
    pub max_edge: Option<u32>,

    #[serde(default)]
    pub png: PngConfig,

    #[serde(default)]
    pub jpeg: JpegConfig,

    #[serde(default)]
    pub webp: WebpConfig,

    #[serde(default)]
    pub avif: AvifConfig,
}

impl Default for OptimizationConfig {
    fn default() -> Self {
        Self {
            quality: default_quality(),
            threads: default_threads(),
            default_output: OutputFormat::default(),
            preserve_metadata: false,
            smart: true,
            hdr: HdrMode::default(),
            max_edge: None,
            png: PngConfig::default(),
            jpeg: JpegConfig::default(),
            webp: WebpConfig::default(),
            avif: AvifConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OutputFormat {
    /// Keep the source format (JPEG→JPEG, PNG→PNG, WebP→WebP, AVIF→AVIF).
    #[default]
    Auto,
    PNG,
    JPEG,
    WebP,
    AVIF,
}

impl std::fmt::Display for OutputFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auto => write!(f, "auto"),
            Self::PNG => write!(f, "png"),
            Self::JPEG => write!(f, "jpeg"),
            Self::WebP => write!(f, "webp"),
            Self::AVIF => write!(f, "avif"),
        }
    }
}

/// Compression intent.
///
/// - **PNG**:
///   - `Lossless` — oxipng only (no imagequant).
///   - `VisuallyLossless` / `Lossy` — optional imagequant palette + oxipng.
/// - **JPEG**:
///   - `Lossless` — near-lossless (q=100, 4:4:4), not bit-exact DCT.
///   - `VisuallyLossless` / `Lossy` — web quality band via `quality`.
/// - **WebP**: `Lossless` uses libwebp lossless; otherwise lossy with `quality`.
/// - **AVIF**: no true bit-exact lossless path; `Lossless` ≈ quality 100 (ravif).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CompressionMode {
    Lossless,
    #[default]
    VisuallyLossless,
    Lossy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PngConfig {
    #[serde(default)]
    pub mode: CompressionMode,

    #[serde(default = "default_true")]
    pub adaptive_filtering: bool,

    #[serde(default = "default_true")]
    pub palette_reduction: bool,

    #[serde(default = "default_true")]
    pub alpha_optimization: bool,

    #[serde(default = "default_true")]
    pub zlib_optimization: bool,

    #[serde(default)]
    pub oxipng_level: Option<u8>,

    /// Lossy palette via imagequant (TinyPNG-style). Off = oxipng-only.
    #[serde(default = "default_true")]
    pub quantize: bool,

    /// imagequant quality floor (0–100), further capped by global `quality`.
    #[serde(default = "default_png_quant_min")]
    pub quant_quality_min: u8,

    /// imagequant quality ceiling (0–100), further capped by global `quality`.
    #[serde(default = "default_png_quant_max")]
    pub quant_quality_max: u8,

    /// imagequant speed 1–10 (1 = best/slowest, 10 = fastest).
    #[serde(default = "default_png_quant_speed")]
    pub quant_speed: u8,

    /// Dithering level 0.0–1.0.
    #[serde(default = "default_one_f32")]
    pub quant_dither: f32,
}

impl Default for PngConfig {
    fn default() -> Self {
        Self {
            mode: CompressionMode::default(),
            adaptive_filtering: true,
            palette_reduction: true,
            alpha_optimization: true,
            zlib_optimization: true,
            oxipng_level: None,
            quantize: true,
            quant_quality_min: default_png_quant_min(),
            quant_quality_max: default_png_quant_max(),
            quant_speed: default_png_quant_speed(),
            quant_dither: default_one_f32(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JpegConfig {
    #[serde(default)]
    pub mode: CompressionMode,

    #[serde(default = "default_true")]
    pub progressive: bool,

    #[serde(default = "default_true")]
    pub optimize_huffman: bool,

    #[serde(default = "default_true")]
    pub optimize_scans: bool,

    #[serde(default = "default_true", alias = "trellis_quantization")]
    pub use_scans_in_trellis: bool,

    #[serde(default)]
    pub chroma_subsampling: ChromaSubsampling,

    /// Photo vs graphic: adjust quality floor and chroma (4:2:0 vs 4:4:4).
    #[serde(default = "default_true")]
    pub content_aware: bool,

    /// Encode at quality and quality−step; keep the smaller if perceptually close.
    /// Off by default: on D5100 photos two-pass often greys skin/sky for ~10% size.
    /// Enable in config when max compression matters more than peak color.
    #[serde(default)]
    pub two_pass: bool,

    /// Quality drop for the second pass (default 4).
    #[serde(default = "default_two_pass_step")]
    pub two_pass_step: u8,
}

impl Default for JpegConfig {
    fn default() -> Self {
        Self {
            mode: CompressionMode::default(),
            progressive: true,
            optimize_huffman: true,
            optimize_scans: true,
            use_scans_in_trellis: true,
            chroma_subsampling: ChromaSubsampling::Auto,
            content_aware: true,
            two_pass: false,
            two_pass_step: default_two_pass_step(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebpConfig {
    #[serde(default)]
    pub mode: CompressionMode,

    /// Prefer preserving alpha when present (RGBA encode).
    #[serde(default = "default_true")]
    pub alpha_optimization: bool,

    /// libwebp effort 0–6 (higher = slower, smaller).
    #[serde(default = "default_webp_method")]
    pub method: u8,

    /// Exact RGB (no YUV rounding) — better color fidelity with libwebp `exact`.
    #[serde(default = "default_true")]
    pub exact: bool,

    /// Second encode at lower quality; keep smaller (photos only).
    /// Default off for WebP — quality bias already matches JPEG look; 2-pass is slow at full res.
    #[serde(default)]
    pub two_pass: bool,

    #[serde(default = "default_two_pass_step")]
    pub two_pass_step: u8,
}

impl Default for WebpConfig {
    fn default() -> Self {
        Self {
            mode: CompressionMode::default(),
            alpha_optimization: true,
            method: default_webp_method(),
            exact: true,
            two_pass: false,
            two_pass_step: default_two_pass_step(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AvifConfig {
    #[serde(default)]
    pub mode: CompressionMode,

    /// ravif speed 1–10 (1 = slowest/smallest, 10 = fastest).
    #[serde(default = "default_avif_speed")]
    pub speed: u8,

    /// Internal encode bit depth: 8 or 10 (10 often better quality at similar size).
    #[serde(default = "default_avif_depth")]
    pub color_depth: u8,

    /// Alpha channel quality 1–100; `None` follows main `quality`.
    #[serde(default)]
    pub alpha_quality: Option<u8>,
}

impl Default for AvifConfig {
    fn default() -> Self {
        Self {
            mode: CompressionMode::default(),
            speed: default_avif_speed(),
            color_depth: default_avif_depth(),
            alpha_quality: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ChromaSubsampling {
    #[default]
    Auto,
    #[serde(alias = "keep")]
    Full,
    Yuv444,
    Yuv422,
    Yuv420,
}

fn default_quality() -> u8 {
    // Tuned on Nikon D5100 album: ~86% size save at solid PSNR; raise for print.
    75
}

fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

fn default_true() -> bool {
    true
}

fn default_webp_method() -> u8 {
    4
}

fn default_avif_speed() -> u8 {
    // 6 ≈ cavif “good” balance for still photos.
    6
}

fn default_avif_depth() -> u8 {
    8
}

fn default_two_pass_step() -> u8 {
    // Small step; strict perceptual gate still rejects dull candidates.
    4
}

fn default_png_quant_min() -> u8 {
    // Graphics-only path; high floor = vivid UI colors (was 85; greys icons less).
    90
}

fn default_png_quant_max() -> u8 {
    99
}

fn default_png_quant_speed() -> u8 {
    // 1 = best palette (slower).
    1
}

fn default_one_f32() -> f32 {
    // Mild dither — cuts banding without full Floyd–Steinberg mud.
    0.5
}

/// Keys `OptimizationConfig` understands, used to warn about typos.
const KNOWN_TOP_LEVEL: &[&str] = &[
    "quality",
    "threads",
    "default_output",
    "preserve_metadata",
    "smart",
    "hdr",
    "max_edge",
    "png",
    "jpeg",
    "webp",
    "avif",
];

const KNOWN_PNG: &[&str] = &[
    "mode",
    "adaptive_filtering",
    "palette_reduction",
    "alpha_optimization",
    "zlib_optimization",
    "oxipng_level",
    "quantize",
    "quant_quality_min",
    "quant_quality_max",
    "quant_speed",
    "quant_dither",
];

const KNOWN_JPEG: &[&str] = &[
    "mode",
    "progressive",
    "optimize_huffman",
    "optimize_scans",
    "use_scans_in_trellis",
    "trellis_quantization",
    "chroma_subsampling",
    "content_aware",
    "two_pass",
    "two_pass_step",
];

const KNOWN_WEBP: &[&str] = &[
    "mode",
    "alpha_optimization",
    "method",
    "exact",
    "two_pass",
    "two_pass_step",
];

const KNOWN_AVIF: &[&str] = &["mode", "speed", "color_depth", "alpha_quality"];

/// Warn about keys serde silently drops.
///
/// `optica.toml` shipped an `[svg]` section that no field matched; nothing ever
/// said so. A typo in a real key fails just as quietly.
fn warn_unknown_keys(contents: &str, path: &std::path::Path) {
    let Ok(table) = contents.parse::<toml::Table>() else {
        return; // a real parse error is reported by the caller
    };
    let report = |scope: &str, key: &str| {
        tracing::warn!(
            "{}: unknown config key `{scope}{key}` (ignored)",
            path.display()
        );
    };
    for (key, value) in &table {
        if !KNOWN_TOP_LEVEL.contains(&key.as_str()) {
            report("", key);
            continue;
        }
        let known = match key.as_str() {
            "png" => KNOWN_PNG,
            "jpeg" => KNOWN_JPEG,
            "webp" => KNOWN_WEBP,
            "avif" => KNOWN_AVIF,
            _ => continue,
        };
        if let Some(section) = value.as_table() {
            for sub in section.keys() {
                if !known.contains(&sub.as_str()) {
                    report(&format!("{key}."), sub);
                }
            }
        }
    }
}

impl OptimizationConfig {
    pub fn from_file(path: &std::path::Path) -> crate::Result<Self> {
        let contents = std::fs::read_to_string(path)?;
        warn_unknown_keys(&contents, path);
        let config: Self = toml::from_str(&contents)
            .map_err(|e| crate::OpticaError::Config(format!("Failed to parse config: {e}")))?;
        config.validated()
    }

    /// Clamp out-of-range values a hand-written TOML can carry, warning once per
    /// field so the user knows their setting did not take effect verbatim.
    fn validated(mut self) -> crate::Result<Self> {
        fn clamp_warn(name: &str, value: u8, lo: u8, hi: u8) -> u8 {
            let clamped = value.clamp(lo, hi);
            if clamped != value {
                tracing::warn!(
                    "config: {name} = {value} out of range {lo}..={hi}; using {clamped}"
                );
            }
            clamped
        }

        self.quality = clamp_warn("quality", self.quality, 1, 100);
        self.threads = self.threads.max(1);
        self.webp.method = clamp_warn("webp.method", self.webp.method, 0, 6);
        self.png.quant_speed = clamp_warn("png.quant_speed", self.png.quant_speed, 1, 10);
        self.png.quant_quality_min =
            clamp_warn("png.quant_quality_min", self.png.quant_quality_min, 0, 100);
        self.png.quant_quality_max =
            clamp_warn("png.quant_quality_max", self.png.quant_quality_max, 0, 100);
        if self.png.quant_quality_min > self.png.quant_quality_max {
            tracing::warn!(
                "config: png.quant_quality_min ({}) above max ({}); swapping",
                self.png.quant_quality_min,
                self.png.quant_quality_max
            );
            std::mem::swap(
                &mut self.png.quant_quality_min,
                &mut self.png.quant_quality_max,
            );
        }
        if !self.png.quant_dither.is_finite() {
            tracing::warn!("config: png.quant_dither is not a number; using 0.5");
            self.png.quant_dither = default_one_f32();
        }
        self.png.quant_dither = self.png.quant_dither.clamp(0.0, 1.0);
        self.avif.speed = clamp_warn("avif.speed", self.avif.speed, 1, 10);
        if !matches!(self.avif.color_depth, 8 | 10) {
            tracing::warn!(
                "config: avif.color_depth = {} (only 8 or 10); using 8",
                self.avif.color_depth
            );
            self.avif.color_depth = 8;
        }
        self.max_edge = self.max_edge.filter(|e| *e > 0);
        Ok(self)
    }

    pub fn with_quality(mut self, quality: u8) -> Self {
        self.quality = quality.clamp(0, 100);
        self
    }

    pub fn with_lossless(mut self) -> Self {
        self.png.mode = CompressionMode::Lossless;
        self.jpeg.mode = CompressionMode::Lossless;
        self.webp.mode = CompressionMode::Lossless;
        self.avif.mode = CompressionMode::Lossless;
        self
    }

    pub fn with_output_format(mut self, format: OutputFormat) -> Self {
        self.default_output = format;
        self
    }

    pub fn with_max_edge(mut self, edge: Option<u32>) -> Self {
        self.max_edge = edge.filter(|e| *e > 0);
        self
    }

    pub fn with_smart(mut self, smart: bool) -> Self {
        self.smart = smart;
        self
    }

    pub fn with_hdr(mut self, hdr: HdrMode) -> Self {
        self.hdr = hdr;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `case` keeps parallel tests off each other's file — a shared path made
    /// them read whichever TOML happened to be on disk.
    fn from_toml(case: &str, s: &str) -> OptimizationConfig {
        let dir = std::env::temp_dir().join(format!("optica-cfg-{}-{case}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("optica.toml");
        std::fs::write(&path, s).expect("write");
        let cfg = OptimizationConfig::from_file(&path).expect("load");
        let _ = std::fs::remove_dir_all(&dir);
        cfg
    }

    #[test]
    fn out_of_range_values_are_clamped_not_silently_used() {
        let cfg = from_toml(
            "clamp",
            r#"
quality = 240
threads = 0
[webp]
method = 9
[avif]
speed = 40
color_depth = 12
[png]
quant_speed = 99
quant_quality_min = 95
quant_quality_max = 40
quant_dither = 4.0
"#,
        );
        assert_eq!(cfg.quality, 100);
        assert_eq!(cfg.threads, 1);
        assert_eq!(cfg.webp.method, 6);
        assert_eq!(cfg.avif.speed, 10);
        assert_eq!(cfg.avif.color_depth, 8, "only 8 or 10 are valid");
        assert_eq!(cfg.png.quant_speed, 10);
        assert_eq!(
            (cfg.png.quant_quality_min, cfg.png.quant_quality_max),
            (40, 95),
            "inverted band must be swapped, not left broken"
        );
        assert_eq!(cfg.png.quant_dither, 1.0);
    }

    #[test]
    fn zero_max_edge_means_no_resize() {
        assert_eq!(from_toml("edge0", "max_edge = 0").max_edge, None);
        assert_eq!(
            from_toml("edge1920", "max_edge = 1920").max_edge,
            Some(1920)
        );
    }

    #[test]
    fn unknown_keys_do_not_fail_the_load() {
        // They are warned about (see warn_unknown_keys) but must stay tolerated
        // so an older config keeps working.
        let cfg = from_toml("unknown", "quality = 80\n[svg]\nxml_minification = true\n");
        assert_eq!(cfg.quality, 80);
    }

    #[test]
    fn known_key_lists_cover_every_serialized_field() {
        // The KNOWN_* lists are hand-maintained; a struct field added without
        // its list entry starts emitting false "unknown config key" warnings.
        // Serializing the defaults yields exactly the field names serde uses,
        // so the test is the single source of truth for the lists.
        let table: toml::Table =
            toml::from_str(&toml::to_string(&OptimizationConfig::default()).unwrap()).unwrap();
        let known: Vec<(&str, &[&str])> = vec![
            ("png", KNOWN_PNG),
            ("jpeg", KNOWN_JPEG),
            ("webp", KNOWN_WEBP),
            ("avif", KNOWN_AVIF),
        ];
        for (key, _) in &table {
            if !KNOWN_TOP_LEVEL.contains(&key.as_str()) {
                panic!("KNOWN_TOP_LEVEL is missing serialized field `{key}`");
            }
        }
        for (section, list) in known {
            if let Some(sub) = table.get(section).and_then(toml::Value::as_table) {
                for key in sub.keys() {
                    if !list.contains(&key.as_str()) {
                        panic!(
                            "KNOWN_{} is missing serialized field `{section}.{key}`",
                            section.to_uppercase()
                        );
                    }
                }
            }
        }
    }
}
