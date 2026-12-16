mod auth;
mod context;
mod edit_values;
pub(crate) mod labels;
mod repo_resolution;
mod web;

pub use auth::{resolve_credential, resolve_hostname, validate_selected_profile};
pub use context::{HostContext, RepoContext};
pub use edit_values::{
    merge_named_values, normalize_edit_state, normalize_list_state, normalize_str_vec,
};
pub use repo_resolution::parse_owner_repo;
pub use web::{create_web_session, preflight_assignees, update_issue_assignees_via_web};
pub(crate) use web::{create_web_session_with_prompt, save_web_password, selected_web_user};
