use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use optica_core::Pipeline;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use super::error::ApiError;

/// Largest accepted image payload per file.
/// Must match the SPA's `MAX_BYTES`.
pub const MAX_UPLOAD_BYTES: u64 = 50 * 1024 * 1024;
/// Transport slack for multipart headers/boundaries, so a file of exactly
/// `MAX_UPLOAD_BYTES` is not rejected with a raw 413. The whole request may
/// therefore reach `MAX_UPLOAD_BYTES + MULTIPART_OVERHEAD_BYTES` for one file.
pub const MULTIPART_OVERHEAD_BYTES: u64 = 1024 * 1024;
/// Matches `ImageFormat::from_bytes` sniff threshold.
pub const MIN_IMAGE_BYTES: usize = 12;
/// Concurrent optimize jobs (smart encode is heavy; CLI caps similarly).
pub const MAX_CONCURRENT_JOBS: usize = 2;
/// Concurrent requests allowed to buffer a body in memory.
///
/// The transport cap bounds one request body; without this, N connections each
/// buffer up to that cap before any job permit is taken.
pub const MAX_CONCURRENT_UPLOADS: usize = 4;
/// Hard cap for batch multipart files.
pub const MAX_BATCH_FILES: usize = 20;

pub struct AppState {
    pub pipeline: Pipeline,
    /// Limits concurrent CPU-bound optimize work.
    pub jobs: Arc<Semaphore>,
    /// Limits how much upload data can sit in memory at once.
    pub uploads: Arc<Semaphore>,
    pub total_successes: AtomicU64,
    pub total_bytes_saved: AtomicU64,
    /// True when the server runs with OPTICA_TOKEN — surfaced in /api/v1/config
    /// so the SPA knows to ask for the token before optimizing.
    pub auth_required: bool,
}

impl AppState {
    pub fn new(pipeline: Pipeline) -> Self {
        Self {
            pipeline,
            jobs: Arc::new(Semaphore::new(MAX_CONCURRENT_JOBS)),
            uploads: Arc::new(Semaphore::new(MAX_CONCURRENT_UPLOADS)),
            total_successes: AtomicU64::new(0),
            total_bytes_saved: AtomicU64::new(0),
            auth_required: false,
        }
    }

    pub fn with_auth_required(mut self, required: bool) -> Self {
        self.auth_required = required;
        self
    }

    pub(super) fn record_success(&self, original: u64, optimized: u64) {
        self.total_successes.fetch_add(1, Ordering::Relaxed);
        if original > optimized {
            self.total_bytes_saved
                .fetch_add(original - optimized, Ordering::Relaxed);
        }
    }

    pub(super) fn try_acquire_job(&self) -> Result<OwnedSemaphorePermit, ApiError> {
        self.jobs
            .clone()
            .try_acquire_owned()
            .map_err(|_| ApiError::busy())
    }

    /// Taken **before** the multipart body is read into memory.
    pub(super) fn try_acquire_upload(&self) -> Result<OwnedSemaphorePermit, ApiError> {
        self.uploads
            .clone()
            .try_acquire_owned()
            .map_err(|_| ApiError::busy())
    }
}
