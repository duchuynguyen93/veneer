use thiserror::Error;

/// Failure of a platform backend call.
#[derive(Debug, Error)]
pub enum BackendError {
    #[error("cannot write setting: {0}")]
    Write(String),
    #[error("cannot restart Explorer: {0}")]
    Explorer(String),
}

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("image error: {0}")]
    Image(#[from] image::ImageError),
    #[error("snapshot schema version {0} is newer than this build understands")]
    UnsupportedSnapshot(u32),
    #[error("the record of your original look is gone, but Veneer has changed this PC before")]
    SnapshotLost,
    #[error("backend error: {0}")]
    Backend(#[from] BackendError),
}
