mod support;

use serde_json::Value;
use support::gb_cmd::GbTestEnv;
use support::mock_http::{spawn_scripted_server, ScriptedResponse};

fn pr(number: u64) -> ScriptedResponse {
    ScriptedResponse::json(
        &format!("GET /api/v3/repos/alice/project/pulls/{number} HTTP/1.1"),
        "200 OK",
        &serde_json::json!({"number":number,"title":"Feature","state":"open"}).to_string(),
    )
}

#[test]
fn pr_list_json_hydrates_pr_metadata_without_issue_collection_recovery() {
    let env = GbTestEnv::new();
    let first = serde_json::json!({"number":1,"title":"Listed PR","state":"open","head":{"ref":"feature/list","repo":{"name":"project","full_name":"alice/project"}},"base":{"ref":"main","repo":{"name":"project","full_name":"alice/project"}}});
    let mut second = first.clone();
    second["number"] = serde_json::json!(2);
    second["head"]["repo"]["full_name"] = serde_json::json!("bob/fork");
    let (port, server) = spawn_scripted_server(vec![
        ScriptedResponse::json(
            "GET /api/v3/repos/alice/project/pulls?state=open HTTP/1.1",
            "200 OK",
            &serde_json::json!([first.clone(), second.clone()]).to_string(),
        ),
        ScriptedResponse::json(
            "GET /api/v3/repos/alice/project/pulls/2 HTTP/1.1",
            "200 OK",
            &second.to_string(),
        ),
        ScriptedResponse::json(
            "GET /api/v3/repos/alice/project/pulls/1 HTTP/1.1",
            "200 OK",
            &first.to_string(),
        ),
    ]);
    let output = env
        .repo_api_command(format!("127.0.0.1:{port}"), "alice/project")
        .args(["pr", "list", "--json"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value.as_array().unwrap().len(), 2);
    assert_eq!(value[0]["number"], 2);
    assert_eq!(value[0]["head"]["repo"]["full_name"], "bob/fork");
    assert_eq!(server.join().unwrap().len(), 3);
}

#[test]
fn pr_close_sends_closed_state_patch() {
    let env = GbTestEnv::new();
    let (port, server) = spawn_scripted_server(vec![
        pr(9),
        ScriptedResponse::json(
            "PATCH /api/v3/repos/alice/project/pulls/9 HTTP/1.1",
            "200 OK",
            r#"{"number":9,"title":"Feature","state":"closed","labels":[]}"#,
        ),
    ]);

    let output = env
        .repo_api_command(format!("127.0.0.1:{port}"), "alice/project")
        .args(["pr", "close", "9"])
        .output()
        .unwrap();

    let requests = server.join().unwrap();
    let request = requests.last().unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(request.method, "PATCH");
    assert_eq!(request.target, "/api/v3/repos/alice/project/pulls/9");
    let body: Value = serde_json::from_str(&request.body).unwrap();
    assert_eq!(body["state"], "closed");
    assert!(body["title"].is_null());
    assert!(body["body"].is_null());
}

#[test]
fn pr_merge_sends_expected_payload() {
    let env = GbTestEnv::new();
    let open = serde_json::json!({"number":5,"title":"Feature","state":"open","merged":false,"head":{"ref":"topic","sha":"1111111111111111111111111111111111111111"}});
    let mut closed = open.clone();
    closed["state"] = serde_json::json!("closed");
    closed["merged"] = serde_json::json!(true);
    let get = |value: &Value| {
        ScriptedResponse::json(
            "GET /api/v3/repos/alice/project/pulls/5 HTTP/1.1",
            "200 OK",
            &value.to_string(),
        )
    };
    let (port, server) = spawn_scripted_server(vec![
        get(&open),
        get(&open),
        ScriptedResponse::json(
            "PUT /api/v3/repos/alice/project/pulls/5/merge HTTP/1.1",
            "200 OK",
            r#"{"merged":true,"sha":"2222222222222222222222222222222222222222","message":"merged"}"#,
        ),
        get(&closed),
    ]);
    let output = env
        .repo_api_command(format!("127.0.0.1:{port}"), "alice/project")
        .args(["pr", "merge", "5", "--message", "Ship it"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 4);
    let request = &requests[2];
    assert_eq!(request.method, "PUT");
    let body: Value = serde_json::from_str(&request.body).unwrap();
    assert_eq!(body, serde_json::json!({"commit_message":"Ship it"}));
    assert!(String::from_utf8_lossy(&output.stdout).contains("client checks; not atomic"));
}

#[test]
fn pr_comment_sends_expected_payload() {
    let env = GbTestEnv::new();
    let (port, server) = spawn_scripted_server(vec![
        pr(5),
        ScriptedResponse::json(
            "POST /api/v3/repos/alice/project/issues/5/comments HTTP/1.1",
            "200 OK",
            r#"{"id":12,"body":"Please rebase","html_url":"http://127.0.0.1/alice/project/pull/5#comment-12"}"#,
        ),
    ]);

    let output = env
        .repo_api_command(format!("127.0.0.1:{port}"), "alice/project")
        .args(["pr", "comment", "5", "--body", "Please rebase"])
        .output()
        .unwrap();

    let requests = server.join().unwrap();
    let request = requests.last().unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(request.method, "POST");
    assert_eq!(
        request.target,
        "/api/v3/repos/alice/project/issues/5/comments"
    );
    let body: Value = serde_json::from_str(&request.body).unwrap();
    assert_eq!(body["body"], "Please rebase");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("Added comment 12 on PR #5"),
        "stdout: {stdout}"
    );
    assert!(
        stdout.contains("URL: http://127.0.0.1/alice/project/pull/5#comment-12"),
        "stdout: {stdout}"
    );
}

#[test]
fn pr_comment_json_prints_comment_object() {
    let env = GbTestEnv::new();
    let (port, server) = spawn_scripted_server(vec![
        pr(5),
        ScriptedResponse::json(
            "POST /api/v3/repos/alice/project/issues/5/comments HTTP/1.1",
            "200 OK",
            r#"{"id":12,"body":"Please rebase","html_url":"http://127.0.0.1/alice/project/pull/5#comment-12"}"#,
        ),
    ]);

    let output = env
        .repo_api_command(format!("127.0.0.1:{port}"), "alice/project")
        .args(["pr", "comment", "5", "--body", "Please rebase", "--json"])
        .output()
        .unwrap();

    let _requests = server.join().unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(stdout["id"], 12);
    assert_eq!(stdout["body"], "Please rebase");
    assert_eq!(
        stdout["html_url"],
        "http://127.0.0.1/alice/project/pull/5#comment-12"
    );
}

#[test]
fn pr_comment_list_json_prints_comments() {
    let env = GbTestEnv::new();
    let (port, server) = spawn_scripted_server(vec![
        pr(5),
        ScriptedResponse::json(
            "GET /api/v3/repos/alice/project/issues/5/comments?per_page=100 HTTP/1.1",
            "200 OK",
            r#"[
            {"id":10,"body":"First","user":{"login":"alice"}},
            {"id":12,"body":"Second","user":{"login":"bob"}}
        ]"#,
        ),
    ]);

    let output = env
        .repo_api_command(format!("127.0.0.1:{port}"), "alice/project")
        .args([
            "pr",
            "comment",
            "list",
            "5",
            "--kind",
            "discussion",
            "--json",
        ])
        .output()
        .unwrap();

    let requests = server.join().unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(requests.len(), 2);
    let stdout: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(stdout["comments"][0]["id"], 10);
    assert_eq!(stdout["comments"][0]["body"], "First");
    assert_eq!(stdout["comments"][1]["user"]["login"], "bob");
}

#[test]
fn pr_comment_edit_last_updates_authenticated_users_latest_comment() {
    let env = GbTestEnv::new();
    let (port, server) = spawn_scripted_server(vec![
        pr(5),
        ScriptedResponse::json(
            "GET /api/v3/user HTTP/1.1",
            "200 OK",
            r#"{"login":"alice"}"#,
        ),
        ScriptedResponse::json(
            "GET /api/v3/repos/alice/project/issues/5/comments?per_page=100 HTTP/1.1",
            "200 OK",
            r#"[
                {"id":10,"body":"Older","user":{"login":"alice"}},
                {"id":12,"body":"Latest","user":{"login":"alice"}}
            ]"#,
        ),
        ScriptedResponse::json(
            "PATCH /api/v3/repos/alice/project/issues/comments/12 HTTP/1.1",
            "200 OK",
            r#"{"id":12,"body":"Edited"}"#,
        ),
    ]);

    let output = env
        .repo_api_command(format!("127.0.0.1:{port}"), "alice/project")
        .args(["pr", "comment", "5", "--edit-last", "--body", "Edited"])
        .output()
        .unwrap();

    let requests = server.join().unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[3].method, "PATCH");
    assert_eq!(
        requests[3].target,
        "/api/v3/repos/alice/project/issues/comments/12"
    );
    let body: Value = serde_json::from_str(&requests[3].body).unwrap();
    assert_eq!(body["body"], "Edited");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("Edited comment 12 on PR #5"),
        "stdout: {}",
        String::from_utf8_lossy(&output.stdout)
    );
}

#[test]
fn pr_merge_accepts_gitbucket_enveloped_response() {
    let env = GbTestEnv::new();
    let open = serde_json::json!({"number":9,"title":"Feature","state":"open","head":{"ref":"topic","sha":"1111111111111111111111111111111111111111"}});
    let mut closed = open.clone();
    closed["state"] = serde_json::json!("closed");
    closed["merged"] = serde_json::json!(true);
    let get = |pr: &Value| {
        ScriptedResponse::json(
            "GET /api/v3/repos/alice/project/pulls/9 HTTP/1.1",
            "200 OK",
            &pr.to_string(),
        )
    };
    let (port, server) = spawn_scripted_server(vec![
        get(&open),
        get(&open),
        ScriptedResponse::json(
            "PUT /api/v3/repos/alice/project/pulls/9/merge HTTP/1.1",
            "200 OK",
            r#"{"status":200,"body":"{\"sha\":\"2222222222222222222222222222222222222222\",\"merged\":true,\"message\":\"Pull Request successfully merged\"}","headers":{}}"#,
        ),
        get(&closed),
    ]);

    let output = env
        .repo_api_command(format!("127.0.0.1:{port}"), "alice/project")
        .args(["pr", "merge", "9", "-m", "merge body"])
        .output()
        .unwrap();

    let requests = server.join().unwrap();
    let request = &requests[2];

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(request.method, "PUT");
    assert_eq!(request.target, "/api/v3/repos/alice/project/pulls/9/merge");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Merged pull request #9"));
}

#[test]
fn discussion_edit_verifies_membership_author_and_exact_saved_body() {
    const LIST: &str = "GET /api/v3/repos/alice/project/issues/5/comments?per_page=100 HTTP/1.1";
    let list = |author: &str, body: &str| {
        ScriptedResponse::json(
            LIST,
            "200 OK",
            &serde_json::json!([{"id":12,"user":{"login":author},"body":body}]).to_string(),
        )
    };
    let desired = " Edited\n";
    const PATCH: &str = "PATCH /api/v3/repos/alice/project/issues/comments/12 HTTP/1.1";
    let original = || list("alice", "old");
    let saved = || list("alice", desired);
    let absent = || ScriptedResponse::json(LIST, "200 OK", "[]");
    let denied = || ScriptedResponse::json(LIST, "403 Forbidden", "{}");
    let patch =
        |status| ScriptedResponse::json(PATCH, status, r#"{"id":12,"user":{"login":"alice"}}"#);
    let edit = |status, readback| vec![original(), original(), patch(status), readback];
    let preflight = |cause| Some(("preflight", "not_attempted", Some(cause), None));
    let uncertain = |status| Some(("verification", "unverified", None, status));
    let rejected = |status| Some(("submission", "failed", None, Some(status)));
    let duplicate = ScriptedResponse::json(
        LIST,
        "200 OK",
        r#"[{"id":12,"user":{"login":"alice"},"body":"old"},{"id":12,"user":{"login":"bob"},"body":"other"}]"#,
    );
    let unknown = ScriptedResponse::json(LIST, "200 OK", r#"[{"id":12,"body":"old"}]"#);
    let mut cases = vec![
        ("success", edit("200 OK", saved()), None),
        ("noop", vec![saved(), saved()], None),
        (
            "wrong user",
            vec![list("bob", "old")],
            preflight("discussion_author_unverified"),
        ),
        (
            "unknown",
            vec![unknown],
            preflight("discussion_author_unverified"),
        ),
        (
            "absent",
            vec![absent()],
            preflight("discussion_comment_not_found"),
        ),
        (
            "duplicate",
            vec![duplicate],
            preflight("discussion_comment_ambiguous"),
        ),
        (
            "preflight denied",
            vec![denied()],
            Some(("preflight", "not_attempted", None, Some(403))),
        ),
        (
            "changed",
            vec![original(), list("alice", "concurrent")],
            preflight("discussion_comment_changed"),
        ),
        (
            "vanished",
            vec![original(), absent()],
            preflight("discussion_comment_not_found"),
        ),
        (
            "missing after patch",
            edit("200 OK", absent()),
            uncertain(None),
        ),
        (
            "wrong body",
            edit("200 OK", list("alice", "Edited")),
            uncertain(None),
        ),
        (
            "changed author",
            edit("200 OK", list("bob", desired)),
            uncertain(None),
        ),
        (
            "read failure",
            edit("200 OK", denied()),
            uncertain(Some(403)),
        ),
        (
            "patch timeout",
            edit("408 Request Timeout", original()),
            uncertain(Some(408)),
        ),
        ("gateway failure", edit("502 Bad Gateway", saved()), None),
        (
            "both failed",
            edit("502 Bad Gateway", denied()),
            uncertain(Some(502)),
        ),
        (
            "unreadable response",
            vec![
                original(),
                original(),
                ScriptedResponse::json(PATCH, "200 OK", "{"),
                saved(),
            ],
            None,
        ),
    ];
    // A concurrent writer could save the desired body. A rejection ends the
    // operation before any readback can override the server's decision.
    for (code, status) in [
        (403, "403 Forbidden"),
        (405, "405 Method Not Allowed"),
        (413, "413 Content Too Large"),
        (415, "415 Unsupported Media Type"),
    ] {
        cases.push((
            status,
            vec![original(), original(), patch(status)],
            rejected(code),
        ));
    }
    for (code, status) in [(403, "403 Forbidden"), (413, "413 Content Too Large")] {
        cases.push((
            status,
            vec![original(), original(), patch(status).truncated()],
            rejected(code),
        ));
    }
    for (code, status) in [(408, "408 Request Timeout"), (502, "502 Bad Gateway")] {
        for (body, expected) in [(saved(), None), (original(), uncertain(Some(code)))] {
            cases.push((
                status,
                vec![original(), original(), patch(status).truncated(), body],
                expected,
            ));
        }
    }
    cases.push((
        "truncated readback",
        edit("200 OK", denied().truncated()),
        uncertain(Some(403)),
    ));
    for (case, responses, expected) in cases {
        let sent = responses.iter().any(|r| r.expected_request_line == PATCH);
        let env = GbTestEnv::new();
        let mut frames = vec![
            pr(5),
            ScriptedResponse::json(
                "GET /api/v3/user HTTP/1.1",
                "200 OK",
                r#"{"login":"alice"}"#,
            ),
        ];
        frames.extend(responses);
        let (port, server) = spawn_scripted_server(frames);
        let output = env
            .repo_api_command(format!("127.0.0.1:{port}"), "alice/project")
            .args([
                "pr",
                "comment",
                "edit",
                "5",
                "--kind",
                "discussion",
                "--id",
                "12",
                "--body",
                desired,
                "--json",
                "--json-errors",
            ])
            .output()
            .unwrap();
        let requests = server.join().unwrap();
        assert_eq!(
            requests.iter().filter(|r| r.method == "PATCH").count(),
            usize::from(sent),
            "{case}"
        );
        if sent {
            assert_eq!(
                serde_json::from_str::<Value>(&requests[4].body).unwrap()["body"],
                desired
            );
        }
        if let Some((phase, outcome, cause, status)) = expected {
            assert!(!output.status.success(), "{case}");
            let error = serde_json::from_slice::<Value>(&output.stderr).unwrap();
            let err = &error["error"];
            assert_eq!(err["phase"], phase, "{case}: {error}");
            assert_eq!(err["outcome"], outcome, "{case}: {error}");
            if let Some(cause) = cause {
                assert_eq!(err["cause"], cause, "{case}: {error}");
            }
            if let Some(status) = status {
                assert_eq!(err["status"], status, "{case}: {error}");
            }
        } else {
            assert!(
                output.status.success(),
                "{case}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                serde_json::from_slice::<Value>(&output.stdout).unwrap(),
                serde_json::json!({
                    "status":"verified","action":"edit","repository":"alice/project","pr_number":5,"comment_id":12,
                    "author":"alice","kind":"discussion","body":desired,"verification":{"target":true,"author":true,"body":true}
                })
            );
        }
    }
}

#[test]
fn discussion_edit_rejects_inline_options_and_stays_edit_only() {
    for (action, kind, extra) in [
        ("edit", "discussion", vec!["--web"]),
        ("edit", "discussion", vec!["--commit", "abc"]),
        ("edit", "inline", vec![]),
        ("reply", "discussion", vec!["--web"]),
        ("delete", "discussion", vec!["--web"]),
    ] {
        let output = GbTestEnv::new()
            .command()
            .args(["pr", "comment", action, "5", "--kind", kind, "--id", "12"])
            .args(extra)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        if action == "edit" && kind == "discussion" {
            assert!(String::from_utf8_lossy(&output.stderr).contains("only valid for inline edits"));
        }
    }
}

#[test]
fn comment_edit_input_failure_is_preflight_for_both_kinds() {
    let env = GbTestEnv::new();
    for kind in ["inline", "discussion"] {
        let mut cmd = env.repo_api_command("127.0.0.1:1", "alice/project");
        cmd.args([
            "--json-errors",
            "pr",
            "comment",
            "edit",
            "5",
            "--kind",
            kind,
            "--id",
            "12",
            "--body-file",
        ])
        .arg(env.path().join("missing-body.md"));
        if kind == "inline" {
            cmd.arg("--web");
        }
        let output = cmd.output().unwrap();
        assert!(!output.status.success());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["error"]["code"], "io_error");
        assert_eq!(error["error"]["phase"], "preflight");
        assert_eq!(error["error"]["outcome"], "not_attempted");
    }
}
