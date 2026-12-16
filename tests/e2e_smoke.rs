#[path = "support/gb_cmd.rs"]
mod gb_cmd;

#[path = "e2e_smoke/support.rs"]
mod support;

#[cfg(unix)]
#[path = "support/editor.rs"]
mod editor;

#[cfg(unix)]
#[test]
fn editor_fixture() {
    editor::fixture();
}

#[path = "e2e_smoke/auth_config.rs"]
mod auth_config;
#[path = "e2e_smoke/issue.rs"]
mod issue;
#[path = "e2e_smoke/pr.rs"]
mod pr;
#[path = "e2e_smoke/repo_label_milestone.rs"]
mod repo_label_milestone;

#[path = "e2e_smoke/api_contract.rs"]
mod api_contract;

#[path = "e2e_smoke/pr_snapshot.rs"]
mod pr_snapshot;

#[path = "e2e_smoke/review_merge.rs"]
mod review_merge;

#[path = "e2e_smoke/webhook.rs"]
mod webhook;

#[test]
#[ignore = "requires the pinned Docker fixture and its private receiver"]
fn e2e_sample_webhook_delivery() {
    use support::*;
    let temp = tempfile::tempdir().unwrap();
    login(temp.path());
    let test = |route: &str| {
        std::fs::write(
            temp.path().join("url"),
            format!("http://proxy:8090/{route}"),
        )
        .unwrap();
        let mut cmd = gb_command();
        cmd.current_dir(temp.path())
            .envs(e2e_env(temp.path()))
            .args([
                "webhook",
                "test",
                "--url-file",
                "url",
                "--web",
                "--yes",
                "--json",
            ]);
        cmd
    };
    let delivered = run_and_assert_success(&mut test("accept"));
    let result: serde_json::Value = serde_json::from_str(&delivered).unwrap();
    assert_eq!(result["status"], 202);
    assert_eq!(result["host"], "proxy");
    let rejected = run_and_assert_failure(&mut test("reject"));
    assert!(rejected.contains("422"), "{rejected}");
    assert!(!rejected.contains("fixture-private"));
}
