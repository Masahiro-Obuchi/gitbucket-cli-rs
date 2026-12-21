use super::client::ApiClient;
use crate::{
    error::{GbError, Result},
    models::webhook::{Hook, HookSettings},
};
use serde_json::json;
use std::collections::HashSet;

pub struct Hooks<'a> {
    pub client: &'a ApiClient,
    pub path: String,
}

// Receiver URLs and signing secrets may appear even in decode errors.
pub(super) fn safe_error(mut error: GbError) -> GbError {
    let cause = error.cause_code().unwrap_or("request_failed");
    match &mut error {
        GbError::Request { detail, status, .. } => {
            *detail = match status {
                Some(code) => format!("Webhook request failed (HTTP {code}, {cause})"),
                None => format!("Webhook request failed ({cause})"),
            };
        }
        GbError::Api { message, .. } => *message = "Webhook request rejected".into(),
        _ => {}
    }
    error
}

fn verification_failed(error: GbError) -> GbError {
    GbError::Unverified {
        source: Box::new(GbError::Context {
            context: "Webhook write unverified. Inspect repository settings before retrying".into(),
            source: Box::new(error),
        }),
    }
}

fn failed() -> GbError {
    GbError::Other("Webhook read failed or incomplete. Check repository and permissions.".into())
}
fn uncertain() -> GbError {
    GbError::Unverified {
        source: Box::new(GbError::Other(
            "Webhook write unverified. Inspect the repository settings before retrying.".into(),
        )),
    }
}

impl Hooks<'_> {
    pub async fn list(&self) -> Result<Vec<Hook>> {
        let (hooks, headers, _) = self
            .client
            .get_with_headers::<Vec<Hook>>(&self.path)
            .await
            .map_err(safe_error)?;
        let mut ids = HashSet::new();
        if headers.contains_key("link")
            || headers.contains_key("x-next-page")
            || hooks
                .iter()
                .any(|h| !ids.insert(h.id) || h.summary().is_err())
        {
            return Err(failed());
        }
        Ok(hooks)
    }

    pub async fn view(&self, id: i32) -> Result<Hook> {
        let listed = self
            .list()
            .await?
            .into_iter()
            .find(|h| h.id == id)
            .ok_or_else(|| GbError::Other("Webhook not found in this repository".into()))?;
        let detail: Hook = self
            .client
            .get(&format!("{}/{id}", self.path))
            .await
            .map_err(safe_error)?;
        if listed != detail {
            return Err(failed());
        }
        Ok(detail)
    }

    pub async fn ensure_unchanged(&self, original: &Hook, changed: &'static str) -> Result<()> {
        if self.view(original.id).await? != *original {
            return Err(GbError::Other(changed.into()));
        }
        Ok(())
    }

    pub async fn save(
        &self,
        desired: HookSettings,
        secret: Option<String>,
        id: Option<i32>,
    ) -> Result<Hook> {
        desired.host()?;
        let mut body = json!({"name":"web","config":desired.config,"events":desired.events});
        if let Some(value) = secret {
            body["config"]["secret"] = value.into();
        }
        let stored: Hook = if let Some(id) = id {
            self.client
                .patch(&format!("{}/{id}", self.path), &body)
                .await
        } else {
            self.client.post(&self.path, &body).await
        }
        .map_err(safe_error)?;
        if stored.id <= 0
            || id.is_some_and(|id| id != stored.id)
            || stored.settings != desired
            || self.view(stored.id).await.map_err(verification_failed)? != stored
        {
            return Err(uncertain());
        }
        Ok(stored)
    }

    pub async fn delete(&self, id: i32) -> Result<()> {
        self.client
            .delete(&format!("{}/{id}", self.path))
            .await
            .map_err(safe_error)?;
        if self
            .list()
            .await
            .map_err(verification_failed)?
            .iter()
            .any(|h| h.id == id)
        {
            return Err(uncertain());
        }
        Ok(())
    }
}
