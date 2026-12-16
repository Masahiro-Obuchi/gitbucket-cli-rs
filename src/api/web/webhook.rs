use super::{transport, GitBucketWebSession, Policy};
use crate::{
    error::{GbError, Result},
    models::webhook::Config,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct TestResult {
    url: String,
    response: Delivery,
}
#[derive(Deserialize)]
struct Delivery {
    status: u16,
}

fn unknown() -> GbError {
    GbError::Unverified {
        source: Box::new(GbError::Other(
            "Webhook test delivery unverified. Check receiver logs before retrying.".into(),
        )),
    }
}

impl GitBucketWebSession {
    pub(crate) async fn test_webhook(
        &self,
        owner: &str,
        repo: &str,
        config: &Config,
        secret: &str,
    ) -> Result<u16> {
        // A 307/308 must never replay the form or forward the signing secret.
        let client = crate::limits::http_builder()?
            .cookie_provider(self.cookies.clone())
            .redirect(Policy::none())
            .build()?;
        let endpoint = crate::api::url::normalize_origin_path_or_url(
            &format!("/{owner}/{repo}/settings/hooks/test"),
            &self.base_url,
        )?;
        let request = client
            .post(endpoint)
            .header("X-Requested-With", "XMLHttpRequest")
            .form(&[
                ("url", config.url.as_str()),
                ("ctype", config.content_type.as_str()),
                ("token", secret),
            ]);
        let (response, context) = transport::send(request, true, &self.secrets)
            .await
            .map_err(|_| unknown())?;
        if !response.status().is_success() {
            return Err(unknown());
        }
        let bytes = transport::read(response, &context, &self.secrets)
            .await
            .map_err(|_| unknown())?;
        let result: TestResult = serde_json::from_slice(&bytes).map_err(|_| unknown())?;
        if result.url != config.url || !(200..600).contains(&result.response.status) {
            return Err(unknown());
        }
        Ok(result.response.status)
    }
}
