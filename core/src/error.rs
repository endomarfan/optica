use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum OpticaError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("Image decode error: {0}")]
    Decode(String),

    #[error("Image encode error: {0}")]
    Encode(String),

    #[error("Unsupported format: {0}")]
    UnsupportedFormat(String),

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("File not found: {0}")]
    FileNotFound(PathBuf),

    #[error("Optimization skipped: {0}")]
    Skipped(String),

    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, OpticaError>;
