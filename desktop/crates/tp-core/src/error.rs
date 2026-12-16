use crate::types::{DevConflict, ExternalMilestoneSubtask};

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("invalid server URL: {0}")]
    InvalidUrl(String),

    #[error("profile not found: {0}")]
    ProfileNotFound(String),

    #[error("profile storage error: {0}")]
    Storage(String),

    #[error("keyring error: {0}")]
    Keyring(String),

    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("api error ({status}): {message}")]
    Api { status: u16, message: String },

    #[error("{message}")]
    ConfigValidation {
        message: String,
        errors: Vec<String>,
    },

    #[error("unauthorized: {message}")]
    Unauthorized { message: String },

    #[error("{message}")]
    OtherSubtasksInProgress {
        message: String,
        count: usize,
        subtasks: Vec<ExternalMilestoneSubtask>,
    },

    #[error("{message}")]
    PortConflict {
        message: String,
        conflict: DevConflict,
    },

    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("sse stream error: {0}")]
    Sse(String),

    #[error("login error: {0}")]
    Login(String),

    #[error("update error: {0}")]
    Update(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}
