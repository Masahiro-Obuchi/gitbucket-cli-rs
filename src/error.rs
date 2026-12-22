use thiserror::Error;

pub(crate) mod discussion_cause {
    pub const NOT_FOUND: &str = "discussion_comment_not_found";
    pub const AMBIGUOUS: &str = "discussion_comment_ambiguous";
    pub const AUTHOR_UNVERIFIED: &str = "discussion_author_unverified";
    pub const CHANGED: &str = "discussion_comment_changed";
}

/// Phase of a failed edit by comment ID. Only the target mutation counts,
/// not session creation, local Git fetches, or printing the final result.
#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EditPhase {
    Preflight,
    Submission,
    Verification,
}

impl EditPhase {
    fn outcome(self) -> &'static str {
        match self {
            Self::Preflight => "not_attempted",
            Self::Submission => "failed",
            Self::Verification => "unverified",
        }
    }
}

#[derive(Error, Debug)]
pub enum GbError {
    #[error("{source}")]
    CommentEdit {
        phase: EditPhase,
        source: Box<GbError>,
    },
    #[error("{message}")]
    Discussion {
        cause: &'static str,
        message: String,
    },
    #[error("Editor failed: {message}")]
    Editor {
        cause: &'static str,
        status: Option<i32>,
        message: String,
    },
    #[error("Pull request merge check failed: {message}")]
    MergeCheck {
        cause: &'static str,
        message: String,
    },
    #[error("Interactive input requires terminal stdin/stderr and is disabled with --json-errors. Supply all required options or explicit confirmation flags.")]
    InputRequired,
    #[error("GitBucket Web sign-in requires a password. Set GB_PASSWORD for this operation or run `gb auth web-login` in a terminal to save a password.")]
    WebPasswordRequired,
    #[error("OS credential store: {message}")]
    CredentialStore {
        cause: &'static str,
        message: &'static str,
    },
    #[error("Pager exited unsuccessfully (status {status:?})")]
    Pager { status: Option<i32> },
    #[error("Inline review write unavailable: {message}")]
    ReviewWrite {
        cause: &'static str,
        message: String,
    },
    #[error("Inline review write unavailable: {message}")]
    ReviewPosition {
        reason: crate::domain::review_write::PositionReason,
        message: String,
    },
    #[error("Review comments unavailable: {message}")]
    ReviewUnavailable {
        cause: &'static str,
        message: String,
    },
    #[error("Cannot confirm a complete collection: {message} No partial results were returned.")]
    Pagination {
        cause: &'static str,
        message: String,
    },
    #[error("{context}: {source}")]
    Context {
        source: Box<GbError>,
        context: String,
    },
    #[error("git {operation} {reason}{}{}", .source.as_ref().map(|error| format!(": {error}")).unwrap_or_default(), if *.mutating { ". Inspect local Git state before retrying; local changes may already be applied." } else { "" })]
    Git {
        operation: &'static str,
        reason: &'static str,
        source: Option<std::io::Error>,
        mutating: bool,
    },
    #[error("Operation cancelled")]
    Cancelled,
    #[error("{operation}: {detail} ({phase}){}", if *.mutating { ". Outcome is unverified; inspect the target before retrying. No automatic retry was attempted." } else { "" })]
    Request {
        source: Box<GbError>,
        operation: String,
        phase: &'static str,
        status: Option<u16>,
        mutating: bool,
        detail: String,
    },
    #[error("{source}")]
    Unverified { source: Box<GbError> },
    #[error("{source}. Operations: {}. Inspect the target before retrying; unverified requests may already be applied.", crate::operation::describe(.operations))]
    Operation {
        source: Box<GbError>,
        operations: Vec<crate::operation::Operation>,
    },
    #[error("Authentication error: {0}")]
    Auth(String),

    #[error("API error ({status}): {message}")]
    Api { status: u16, message: String },

    #[error("Configuration error: {0}")]
    Config(String),

    #[error("Not authenticated. Run `gb auth login` first.")]
    NotAuthenticated,

    #[error("Repository not found. Specify with --repo OWNER/REPO or run from a git repository.")]
    RepoNotFound,

    #[error("Diff unavailable for pull request #{number}: {message}")]
    DiffUnavailable {
        number: u64,
        cause: &'static str,
        message: String,
    },

    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("TOML serialization error: {0}")]
    TomlSer(#[from] toml::ser::Error),

    #[error("TOML deserialization error: {0}")]
    TomlDe(#[from] toml::de::Error),

    #[error("URL parse error: {0}")]
    UrlParse(#[from] url::ParseError),

    #[error("Prompt error: {0}")]
    Dialoguer(#[from] dialoguer::Error),

    #[error("{0}")]
    Other(String),
}

impl GbError {
    pub fn edit_error(self, phase: EditPhase) -> Self {
        Self::CommentEdit {
            phase,
            source: Box::new(self),
        }
    }

    pub fn edit_preflight(self) -> Self {
        self.edit_error(EditPhase::Preflight)
    }

    pub fn edit_phase(&self) -> Option<EditPhase> {
        match self {
            Self::CommentEdit { phase, .. } => Some(*phase),
            Self::Context { source, .. } => source.edit_phase(),
            _ => None,
        }
    }

    fn edit_rejection_status(status: u16) -> bool {
        matches!(status, 400 | 401 | 403 | 404 | 405 | 413 | 415 | 422)
    }

    /// Only for the edit request itself. Never unwrap redirected or readback errors.
    pub(crate) fn direct_edit_error(self) -> Self {
        match self {
            Self::Request {
                phase: "body",
                mutating: true,
                status: Some(status),
                operation,
                ..
            } if Self::edit_rejection_status(status) => Self::Api {
                status,
                message: format!("{operation}: edit rejected; response body unavailable"),
            },
            other => other,
        }
    }

    pub fn is_edit_rejection(&self) -> bool {
        matches!(self, Self::Auth(_))
            || matches!(self, Self::Api { status, .. } if Self::edit_rejection_status(*status))
    }

    // Operation and Unverified own progress and outcome, but the underlying
    // error supplies the exit code, cause and HTTP status.
    fn diagnostic_source(&self) -> &Self {
        match self {
            Self::CommentEdit { source, .. }
            | Self::Context { source, .. }
            | Self::Operation { source, .. }
            | Self::Unverified { source } => source.diagnostic_source(),
            _ => self,
        }
    }

    pub fn child_exit_code(&self) -> Option<i32> {
        match self.diagnostic_source() {
            Self::Pager { status } | Self::Editor { status, .. } => *status,
            _ => None,
        }
    }
    pub fn code(&self) -> &'static str {
        match self {
            GbError::Editor { .. } => "editor_failed",
            GbError::MergeCheck { .. } => "merge_check_failed",
            GbError::InputRequired => "input_required",
            GbError::WebPasswordRequired => "web_password_required",
            GbError::CredentialStore { .. } => "credential_store_error",
            GbError::Pager { .. } => "pager_failed",
            GbError::ReviewWrite { .. } | GbError::ReviewPosition { .. } => {
                "review_write_unavailable"
            }
            GbError::ReviewUnavailable { .. } => "review_comments_unavailable",
            GbError::Pagination { .. } => "pagination_incomplete",
            GbError::Git {
                reason: "timed out",
                ..
            } => "git_timeout",
            GbError::Git {
                reason: "cancelled",
                ..
            } => "cancelled",
            GbError::Git { .. } => "io_error",
            GbError::Cancelled => "cancelled",
            GbError::Request { source, .. }
            | GbError::Operation { source, .. }
            | GbError::Unverified { source }
            | GbError::CommentEdit { source, .. }
            | GbError::Context { source, .. } => source.code(),
            GbError::Auth(_) => "auth_error",
            GbError::Api { .. } => "api_error",
            GbError::Config(_) => "config_error",
            GbError::NotAuthenticated => "not_authenticated",
            GbError::RepoNotFound => "repo_not_found",
            GbError::DiffUnavailable { .. } => "diff_unavailable",
            GbError::Http(_) => "http_error",
            GbError::Io(_) => "io_error",
            GbError::Json(_) => "json_error",
            GbError::TomlSer(_) => "toml_serialization_error",
            GbError::TomlDe(_) => "toml_deserialization_error",
            GbError::UrlParse(_) => "url_parse_error",
            GbError::Dialoguer(_) => "prompt_error",
            GbError::Discussion { .. } | GbError::Other(_) => "error",
        }
    }

    pub fn cause_code(&self) -> Option<&'static str> {
        match self.diagnostic_source() {
            GbError::Discussion { cause, .. } | GbError::Editor { cause, .. } => Some(cause),
            GbError::MergeCheck { cause, .. } => Some(cause),
            GbError::InputRequired => Some("interactive_input_disabled"),
            GbError::CredentialStore { cause, .. } => Some(cause),
            GbError::Pager { .. } => Some("nonzero_exit"),
            GbError::ReviewWrite { cause, .. } => Some(cause),
            GbError::ReviewPosition { .. } => Some("invalid_write_target"),
            GbError::ReviewUnavailable { cause, .. } => Some(cause),
            GbError::Pagination { cause, .. } => Some(cause),
            GbError::Cancelled => Some("cancelled"),
            GbError::Git {
                reason: "timed out",
                ..
            } => Some("timeout"),
            GbError::Git {
                reason: "cancelled",
                ..
            } => Some("cancelled"),
            GbError::Request { source, phase, .. } => Some(match source.as_ref() {
                GbError::Http(error) if error.is_timeout() => "timeout",
                GbError::Http(error) if error.is_connect() => "connect_failed",
                GbError::Cancelled => "cancelled",
                GbError::Json(_) => "invalid_json",
                _ if *phase == "body" => "body_read_failed",
                _ => "request_failed",
            }),
            GbError::DiffUnavailable { cause, .. } => Some(cause),
            _ => None,
        }
    }

    pub fn status(&self) -> Option<u16> {
        match self.diagnostic_source() {
            GbError::Request { status, .. } => *status,
            GbError::Api { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// Preserve the specific position diagnostic through contextual wrappers.
    pub fn position_reason(&self) -> Option<crate::domain::review_write::PositionReason> {
        if let Self::ReviewPosition { reason, .. } = self {
            return Some(*reason);
        }
        let source = std::error::Error::source(self)?;
        source
            .downcast_ref::<Self>()
            .or_else(|| source.downcast_ref::<Box<Self>>().map(Box::as_ref))?
            .position_reason()
    }

    pub fn operations(&self) -> Option<&[crate::operation::Operation]> {
        match self {
            Self::CommentEdit { source, .. } | Self::Context { source, .. } => source.operations(),
            Self::Operation { operations, .. } => Some(operations),
            _ => None,
        }
    }

    pub fn outcome(&self) -> Option<&'static str> {
        match self {
            Self::CommentEdit { phase, .. } => Some(phase.outcome()),
            Self::Context { source, .. } => source.outcome(),
            Self::Request { mutating: true, .. } | Self::Unverified { .. } => Some("unverified"),
            Self::Git {
                mutating: true,
                reason: "timed out" | "cancelled" | "output read failed",
                ..
            } => Some("unverified"),
            Self::Operation { source, operations } => {
                if operations
                    .iter()
                    .any(|operation| operation.status == crate::operation::Status::Unverified)
                {
                    Some("unverified")
                } else {
                    source.outcome()
                }
            }
            _ => None,
        }
    }
}

pub type Result<T> = std::result::Result<T, GbError>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operation::{Progress, Route};

    #[test]
    fn redirected_failure_keeps_status_without_becoming_a_direct_rejection() {
        let mut progress = Progress::default();
        progress.plan("edit", Route::Web);
        let error = progress.error(GbError::Unverified {
            source: Box::new(GbError::Api {
                status: 403,
                message: "redirected".into(),
            }),
        });
        assert_eq!(error.status(), Some(403));
        assert_eq!(error.outcome(), Some("unverified"));
        assert_eq!(error.operations().unwrap()[0].operation, "edit");
        assert!(!error.is_edit_rejection());
    }

    #[test]
    fn edit_and_context_preserve_nested_operation_diagnostics() {
        let mut progress = Progress::default();
        progress.plan("edit", Route::Web);
        let error = GbError::Context {
            context: "input".into(),
            source: Box::new(
                progress
                    .error(GbError::Editor {
                        cause: "nonzero_exit",
                        status: Some(7),
                        message: "editor exited".into(),
                    })
                    .edit_preflight(),
            ),
        };
        assert_eq!(error.code(), "editor_failed");
        assert_eq!(error.cause_code(), Some("nonzero_exit"));
        assert_eq!(error.child_exit_code(), Some(7));
        assert_eq!(error.operations().unwrap()[0].operation, "edit");
        assert_eq!(error.outcome(), Some("not_attempted"));
        assert!(matches!(error.edit_phase(), Some(EditPhase::Preflight)));
    }
}
