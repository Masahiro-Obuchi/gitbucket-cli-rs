use crate::error::{GbError, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, PartialEq, Deserialize)]
pub struct Hook {
    pub id: i32,
    #[serde(flatten)]
    pub settings: HookSettings,
}

#[derive(Clone, PartialEq, Deserialize)]
pub struct HookSettings {
    pub events: BTreeSet<String>,
    pub config: Config,
}
#[derive(Clone, PartialEq, Deserialize, Serialize)]
pub struct Config {
    pub url: String,
    pub content_type: String,
}

#[derive(Serialize)]
pub struct Summary<'a> {
    pub id: i32,
    pub host: String,
    pub events: &'a BTreeSet<String>,
    pub content_type: &'a str,
}

pub fn valid_event(s: &str) -> bool {
    matches!(
        s,
        "commit_comment"
            | "create"
            | "delete"
            | "deployment"
            | "deployment_status"
            | "fork"
            | "gollum"
            | "issue_comment"
            | "issues"
            | "member"
            | "page_build"
            | "public"
            | "pull_request"
            | "pull_request_review_comment"
            | "push"
            | "release"
            | "status"
            | "team_add"
            | "watch"
    )
}

impl Config {
    pub fn host(&self) -> Result<String> {
        let invalid = || GbError::Other("Invalid webhook settings or unsupported event".into());
        let url = url::Url::parse(&self.url).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "http" | "https")
            || !matches!(self.content_type.as_str(), "json" | "form")
        {
            return Err(invalid());
        }
        Ok(url.host_str().ok_or_else(invalid)?.into())
    }
}
impl HookSettings {
    pub fn host(&self) -> Result<String> {
        if self.events.is_empty() || !self.events.iter().all(|e| valid_event(e)) {
            return Err(GbError::Other("Unsupported webhook event".into()));
        }
        self.config.host()
    }
}

impl Hook {
    pub fn summary(&self) -> Result<Summary<'_>> {
        if self.id <= 0 {
            return Err(GbError::Other("Invalid webhook ID".into()));
        }
        Ok(Summary {
            id: self.id,
            host: self.settings.host()?,
            events: &self.settings.events,
            content_type: &self.settings.config.content_type,
        })
    }
}
