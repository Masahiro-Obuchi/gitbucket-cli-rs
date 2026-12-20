use super::support::*;
use serde_json::{json, Value};
use tempfile::tempdir;

#[test]
#[ignore = "requires a Docker-backed GitBucket instance bootstrapped via scripts/e2e/bootstrap.sh"]
fn e2e_webhook_settings_against_live_instance() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    login(dir);
    let name = format!("e2e-hooks-{}", unique_suffix());
    let repo = format!("{}/{name}", required_env("GB_E2E_USER"));
    gb_output_with_env(dir, dir, &["repo", "create", &name]);
    let run = |args: &[&str]| -> Value {
        let mut cmd = vec!["-R", &repo, "webhook", "--json"];
        cmd.extend_from_slice(args);
        let out = gb_output_with_env(dir, dir, &cmd);
        assert!(!out.contains("fixture-private"));
        serde_json::from_str(&out).unwrap()
    };
    let result = std::panic::catch_unwind(|| {
        std::fs::write(
            dir.join("destination"),
            "http://127.0.0.1:65534/fixture-private",
        )
        .unwrap();
        std::fs::write(dir.join("secret"), "fixture-private").unwrap();
        assert_eq!(run(&["list"]), json!([]));
        let created = run(&[
            "create",
            "--url-file",
            "destination",
            "--secret-file",
            "secret",
        ]);
        let id = created["id"].as_i64().unwrap().to_string();
        assert_eq!(run(&["view", &id]), created);
        let changed = run(&[
            "edit",
            &id,
            "--secret-file",
            "secret",
            "--event",
            "issues",
            "--content-type",
            "form",
        ]);
        assert_eq!(changed["events"], json!(["issues"]));
        assert_eq!(changed["content_type"], "form");
        assert_eq!(run(&["edit", &id, "--clear-secret"]), changed);
        assert_eq!(run(&["delete", &id, "--yes"])["deleted"], true);
        assert_eq!(run(&["list"]), json!([]));
    });
    gb_output_with_env(dir, dir, &["repo", "delete", &repo, "--yes"]);
    if let Err(err) = result {
        std::panic::resume_unwind(err)
    }
}

#[tokio::test]
#[ignore = "requires the disposable root and validation users of the Docker fixture"]
async fn webhook_read_and_write_permissions_on_public_repository() {
    use reqwest::{Client, Method};
    let name = format!("hooks-access-{}", unique_suffix());
    let api = format!("{}/api/v3", required_env("GB_E2E_BASE_URL"));
    let repo = format!("{api}/repos/root/{name}");
    let client = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let admin = |method, url: &str| client.request(method, url).basic_auth("root", Some("root"));
    let user = |method| {
        client.request(method, format!("{repo}/hooks")).header(
            "Authorization",
            format!("token {}", required_env("GB_E2E_TOKEN")),
        )
    };
    admin(Method::POST, &format!("{api}/user/repos"))
        .json(&json!({"name":name,"private":false}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let payload = json!({"name":"web","config":{"url":"http://proxy:8090/accept","content_type":"json"},"events":["push"]});
    let read_hooks = || async {
        user(Method::GET)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Vec<Value>>()
            .await
            .unwrap()
    };
    let list = read_hooks().await;
    let before = user(Method::POST).json(&payload).send().await.unwrap();
    let rejected = read_hooks().await;
    let permission = admin(
        Method::PUT,
        &format!("{repo}/collaborators/{}", required_env("GB_E2E_USER")),
    )
    .json(&json!({"permission":"push"}))
    .send()
    .await
    .unwrap();
    let after = user(Method::POST).json(&payload).send().await.unwrap();
    let saved = read_hooks().await;
    // The 4.44 fixture deletes repositories via the owner's Web session.
    let temp = tempdir().unwrap();
    login(temp.path());
    let mut delete = gb_command();
    delete
        .current_dir(temp.path())
        .envs(e2e_env(temp.path()))
        .env("GB_WEB_USER", "root")
        .env("GB_PASSWORD", "root")
        .args(["repo", "delete", &format!("root/{name}"), "--yes"]);
    run_and_assert_success(&mut delete);
    assert!(list.is_empty());
    assert_eq!(rejected, list);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0]["events"], payload["events"]);
    for key in ["url", "content_type"] {
        assert_eq!(saved[0]["config"][key], payload["config"][key]);
    }
    assert!(
        before.status().is_client_error(),
        "reader write {}",
        before.status()
    );
    assert!(
        permission.status().is_success(),
        "collaborator {}",
        permission.status()
    );
    assert!(after.status().is_success(), "writer {}", after.status());
}
