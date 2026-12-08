//! HTTP API: optimize / batch / health / config / metrics.

mod error;
mod handlers;
mod parse;
mod state;

pub use handlers::{batch_optimize, health, metrics, optimize, public_config};
pub use state::{AppState, MAX_CONCURRENT_JOBS, MAX_UPLOAD_BYTES, MULTIPART_OVERHEAD_BYTES};
