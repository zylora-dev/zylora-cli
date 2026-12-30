use thiserror::Error;

/// CLI-specific errors.
#[derive(Debug, Error)]
#[allow(dead_code)]
pub enum CliError {
    #[error("Not logged in. Run `zy login` first.")]
    NotAuthenticated,

    #[error("Config file not found at {path}")]
    ConfigNotFound { path: String },

    #[error("Project not initialized. Run `zy init` in your project directory.")]
    ProjectNotInitialized,

    #[error("{0}")]
    Api(ApiErrorDetail),

    /// The command was called in a way that cannot work (exit code 2).
    #[error("{0}")]
    Usage(String),

    /// Something named on the command line does not exist (exit code 4).
    #[error("{0}")]
    NotFound(String),

    #[error("{0}")]
    Other(String),
}

/// Structured API error from the server.
#[derive(Debug)]
#[allow(dead_code)]
pub struct ApiErrorDetail {
    pub status: u16,
    pub code: String,
    pub message: String,
    pub hint: Option<String>,
    pub request_id: Option<String>,
}

impl std::fmt::Display for ApiErrorDetail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)?;
        if self.status != 0 {
            write!(f, " ({})", self.status)?;
        }
        if let Some(ref rid) = self.request_id {
            write!(f, " [request_id: {rid}]")?;
        }
        if let Some(ref hint) = self.hint {
            write!(f, "\n  Next step: {hint}")?;
        }
        Ok(())
    }
}
