//! A relay failure with its [`ErrorCode`], so a client can show the person what to do next
//! (`code` and `hint` beside `error` on the wire; Linear CAM-2822).

pub use astrolabe_protocol::ErrorCode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayError {
    pub code: ErrorCode,
    pub message: String,
    /// What the client needs to act on it (`data` beside `error` on the wire).
    pub data: Option<serde_json::Value>,
}

impl RelayError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

/// A plain message is an [`ErrorCode::Internal`] failure; a site that knows better says so.
impl From<String> for RelayError {
    fn from(message: String) -> Self {
        Self::new(ErrorCode::Internal, message)
    }
}

impl From<&str> for RelayError {
    fn from(message: &str) -> Self {
        Self::new(ErrorCode::Internal, message)
    }
}

impl std::fmt::Display for RelayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RelayError {}
