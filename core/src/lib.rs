pub mod config;
pub mod error;
pub mod eval;
pub mod format;
mod formats;
pub(crate) mod hdr;
pub mod pipeline;
pub(crate) mod policy;
pub(crate) mod smart;

pub use config::{HdrMode, OptimizationConfig};
pub use error::{OpticaError, Result};
pub use format::ImageFormat;
pub use hdr::{
    HdrInfo, HdrKind, HdrMeta, HdrPackage, RemuxError, RemuxStatus, detect_hdr,
    extract_hdr_package, reencode_backend_available, remux_backend_status, try_identity_remux,
};
pub use pipeline::orchestrator::{OptimizeOptions, Pipeline};
pub use pipeline::results::{BatchItem, BatchResult, OptimizationResult};
