# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0] - 2026-12-08

### Added

- Initial public 0.1.0 source tree with the `optica` CLI, `optica-server` web UI/API, and reusable `optica-core` engine.
- MIT licensing, contributor/security documentation, pull-request template, CI workflow, Docker build, and reproducible Rust 1.89.0 toolchain pin.
- Regression coverage for 16-bit PNG depth/layout preservation, resize behavior, safe output naming, metadata stripping on fallback, malformed input handling, and forced same-format never-inflate behavior.
- API documentation in `docs/api.md`.

### Changed

- Workspace version reset to 0.1.0 with MSRV-aware resolver 3 and Rust 1.89.
- The minimal CLI (`--no-default-features`) builds JPEG/PNG/WebP without libheif or dav1d; AVIF and HEIC are explicit default-on CLI features.
- The native server now binds to loopback unless `HOST` is explicitly set; Docker keeps container-wide binding while documentation uses loopback port publishing.
- CLI configuration loading honors `--config`, then `OPTICA_CONFIG`, then `./optica.toml`.
- Documentation now states the actual upload, batch-response, metadata, HDR, perceptual-search, and security behavior.

### Fixed

- 16-bit PNG images are not palette-quantized, automatically remounted to WebP, or reduced in bit depth/color layout by oxipng.
- Resizing preserves RGB16/RGBA16 image types instead of forcing RGBA8.
- Smart forced same-format optimization applies the never-inflate fallback even when no quality candidates exist.
- Requested resizing is not discarded by original-byte same-format fallbacks.
- Removed dead CLI demo flags while keeping the API-only `glitch` field available for the web/API demo path.
