mod support;
use serde_json::{json, Value};
use support::{
    gb_cmd::GbTestEnv,
    mock_http::{spawn_scripted_server, CapturedRequest, ScriptedResponse},
};

const URL: &str = "https://sensitive:sensitive@example.org/sensitive?sensitive#sensitive";
fn hook(event: &str) -> Value {
    json!({"id":7,"events":[event],"config":{"content_type":"json","url":URL,"secret":"sensitive"}})
}
fn response(method: &str, path: &str, status: &str, value: Value) -> ScriptedResponse {
    ScriptedResponse::json(
        &format!("{method} /bucket/api/v3/repos/a/b/hooks{path} HTTP/1.1"),
        status,
        &value.to_string(),
    )
}
fn list(value: Value) -> ScriptedResponse {
    response("GET", "", "200 OK", value)
}
fn view(event: &str) -> Vec<ScriptedResponse> {
    view_hook(hook(event))
}
fn view_hook(value: Value) -> Vec<ScriptedResponse> {
    vec![list(json!([value])), response("GET", "/7", "200 OK", value)]
}
fn run(
    args: &[&str],
    responses: Vec<ScriptedResponse>,
    ok: bool,
) -> (String, Vec<CapturedRequest>) {
    let env = GbTestEnv::new();
    let (port, server) = spawn_scripted_server(responses);
    let out = env
        .repo_api_command(format!("127.0.0.1:{port}/bucket"), "a/b")
        .arg("webhook")
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(!stdout.contains("sensitive") && !stderr.contains("sensitive"));
    assert_eq!(out.status.success(), ok, "{stderr}");
    (stdout, server.join().unwrap())
}
#[test]
fn reads_only_safe_fields() {
    assert_eq!(
        run(&["list", "--json"], vec![list(json!([]))], true)
            .0
            .trim(),
        "[]"
    );
    for args in [&["view", "7", "--json"][..], &["view", "7"]] {
        assert!(run(args, view("push"), true).0.contains("example.org"));
    }
    run(
        &["list", "--json"],
        vec![response(
            "GET",
            "",
            "403 Forbidden",
            json!({"message":"sensitive"}),
        )],
        false,
    );
}
#[test]
fn rejects_foreign_id_and_requires_explicit_changes() {
    run(&["delete", "7", "--yes"], vec![list(json!([]))], false);
    run(&["delete", "7"], view("push"), false);
    run(&["edit", "7", "--event", "issues"], view("push"), false);
    run(&["edit", "7", "--event", "push"], view("push"), true);
}
#[test]
fn edit_preserves_url_and_format() {
    let mut script = view("push");
    script.extend(view("push"));
    script.push(response("PATCH", "/7", "200 OK", hook("issues")));
    script.extend(view("issues"));
    let (_, requests) = run(
        &["edit", "7", "--event", "issues", "--clear-secret"],
        script,
        true,
    );
    let body: Value = serde_json::from_str(&requests[4].body).unwrap();
    assert_eq!(body["config"], json!({"url":URL,"content_type":"json"}));
    assert_eq!(body["events"], json!(["issues"]));
}
#[test]
fn create_checks_saved_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("url");
    std::fs::write(&path, URL).unwrap();
    for event in ["push", "issues"] {
        let mut script = vec![response("POST", "", "200 OK", hook("push"))];
        script.extend(view(event));
        run(
            &["create", "--url-file", path.to_str().unwrap(), "--json"],
            script,
            event == "push",
        );
    }
}

#[test]
fn delete_requires_verified_absence() {
    for remaining in [json!([]), json!([hook("push")])] {
        let mut script = view("push");
        script.extend(view("push"));
        let mut deleted = response("DELETE", "/7", "204 No Content", Value::Null);
        deleted.body.clear();
        script.push(deleted);
        let absent = remaining == json!([]);
        script.push(list(remaining));
        run(&["delete", "7", "--yes", "--json"], script, absent);
    }
}

#[test]
fn refuses_partial_lists_and_detail_mismatch() {
    let mut partial = list(json!([]));
    partial
        .headers
        .push(("link".into(), "</more>; rel=\"next\"".into()));
    run(&["list"], vec![partial], false);
    run(
        &["view", "7"],
        vec![
            list(json!([hook("push")])),
            response("GET", "/7", "200 OK", hook("issues")),
        ],
        false,
    );
}

#[test]
fn disconnected_create_is_unverified() {
    let env = GbTestEnv::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("url");
    std::fs::write(&path, URL).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let mut stream = support::mock_http::accept_with_timeout(&listener);
        assert_eq!(support::mock_http::read_request(&mut stream).method, "POST");
    });
    let out = env
        .repo_api_command(address.to_string(), "a/b")
        .args(["webhook", "create", "--url-file", path.to_str().unwrap()])
        .output()
        .unwrap();
    server.join().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unverified"));
}

#[test]
fn test_requires_explicit_authorization_and_confirmation() {
    let env = GbTestEnv::new();
    for flag in ["--web", "--yes"] {
        let out = env
            .repo_api_command("127.0.0.1:1", "a/b")
            .args(["webhook", "test", "--url-file", "-", flag])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(if flag == "--web" {
                "--yes"
            } else {
                "--web"
            })
        );
    }
}

#[test]
fn test_sends_once_and_discards_receiver_details() {
    let env = GbTestEnv::new();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("url");
    std::fs::write(&path, URL).unwrap();
    for (response, ok, expected, format) in [
        (
            json!({"status":202,"body":"sensitive"}),
            true,
            "202",
            "form",
        ),
        (
            json!({"status":403,"headers":["sensitive"]}),
            false,
            "403",
            "json",
        ),
        (
            json!({"error":"sensitive timeout"}),
            false,
            "unverified",
            "json",
        ),
    ] {
        let (port, server) =
            spawn_scripted_server(support::mock_http::with_verified_web_session(vec![
                ScriptedResponse::html("POST /bucket/signin HTTP/1.1", "200 OK", "signed in")
                    .with_header("set-cookie", "JSESSIONID=hook; Path=/; HttpOnly"),
                ScriptedResponse::json(
                    "POST /bucket/a/b/settings/hooks/test HTTP/1.1",
                    "200 OK",
                    &json!({"url":URL,"response":response}).to_string(),
                ),
            ]));
        let out = env
            .repo_api_command(format!("127.0.0.1:{port}/bucket"), "a/b")
            .env("GB_USER", "alice")
            .env("GB_PASSWORD", "dummy-password")
            .args([
                "webhook",
                "test",
                "--url-file",
                path.to_str().unwrap(),
                "--web",
                "--yes",
                "--json",
            ])
            .args(if format == "form" {
                &["--content-type", "form"][..]
            } else {
                &[]
            })
            .output()
            .unwrap();
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(!all.contains("sensitive"));
        assert_eq!(out.status.success(), ok, "{all}");
        assert!(all.contains(expected), "{all}");
        let requests = server.join().unwrap();
        let form = &requests.last().unwrap().body;
        assert!(form.contains(&format!("ctype={format}")) && form.contains("token="));
    }
}

fn json_failure(args: &[&str], script: Vec<ScriptedResponse>) -> Value {
    json_failure_with_requests(args, script).0
}

fn json_failure_with_requests(
    args: &[&str],
    script: Vec<ScriptedResponse>,
) -> (Value, Vec<CapturedRequest>) {
    let env = GbTestEnv::new();
    let (port, server) = spawn_scripted_server(script);
    let out = env
        .repo_api_command(format!("127.0.0.1:{port}/bucket"), "a/b")
        .args(["--json-errors", "webhook"])
        .args(args)
        .output()
        .unwrap();
    let requests = server.join().unwrap();
    assert!(!out.status.success() && out.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("sensitive"));
    (
        serde_json::from_slice::<Value>(&out.stderr).unwrap()["error"].clone(),
        requests,
    )
}

#[test]
fn webhook_delete_requires_input_in_json_error_mode() {
    assert_eq!(
        json_failure(&["delete", "7"], view("push"))["code"],
        "input_required"
    );
}

#[test]
fn webhook_errors_preserve_status_and_write_outcome() {
    let dir = tempfile::tempdir().unwrap();
    let url = dir.path().join("url");
    std::fs::write(&url, URL).unwrap();
    let create = ["create", "--url-file", url.to_str().unwrap()];
    for (args, method, status, code, uncertain) in [
        (&["list"][..], "GET", "401 Unauthorized", 401, false),
        (&create, "POST", "403 Forbidden", 403, false),
        (&create, "POST", "500 Internal Server Error", 500, true),
        (&create, "POST", "200 OK", 200, true),
    ] {
        let err = json_failure(
            args,
            vec![response(method, "", status, json!({"message":"sensitive"}))],
        );
        assert_eq!(err["status"], code);
        assert_eq!(err.get("outcome").is_some(), uncertain);
        if code == 200 {
            assert_eq!(err["cause"], "invalid_json");
        } else {
            assert_eq!(err["code"], "api_error");
        }
    }
    let err = json_failure(
        &create,
        vec![
            response("POST", "", "200 OK", hook("push")),
            response("GET", "", "403 Forbidden", json!("sensitive")),
        ],
    );
    assert_eq!(err["status"], 403);
    assert_eq!(err["outcome"], "unverified");
}

#[test]
fn form_encoding_round_trips_and_unknown_settings_stop_edits() {
    let mut hook = hook("push");
    hook["config"]["content_type"] = json!("form");
    let mut script = view("push");
    script.extend(view("push"));
    script.push(response("PATCH", "/7", "200 OK", hook.clone()));
    script.extend(view_hook(hook.clone()));
    let (output, requests) = run(
        &[
            "edit",
            "7",
            "--content-type",
            "form",
            "--clear-secret",
            "--json",
        ],
        script,
        true,
    );
    let body: Value = serde_json::from_str(&requests[4].body).unwrap();
    assert_eq!(body["config"]["content_type"], "form");
    assert_eq!(
        serde_json::from_str::<Value>(&output).unwrap()["content_type"],
        "form"
    );
    assert!(run(&["view", "7"], view_hook(hook.clone()), true)
        .0
        .contains("\tform\t"));

    hook["config"]["content_type"] = json!("sensitive");
    let error = json_failure(&["edit", "7", "--clear-secret"], vec![list(json!([hook]))]);
    assert!(error["message"]
        .as_str()
        .unwrap()
        .contains("Webhook read failed"));
    let invalid = GbTestEnv::new()
        .repo_api_command("127.0.0.1:1", "a/b")
        .args(["webhook", "edit", "7", "--content-type", "xml"])
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("json, form"));
}

#[test]
fn edit_and_delete_stop_if_rechecking_the_hook_fails() {
    for (args, operation) in [
        (&["edit", "7", "--clear-secret"][..], "update"),
        (&["delete", "7", "--yes"][..], "deletion"),
    ] {
        let mut new_url = hook("push");
        new_url["config"]["url"] = json!("https://example.org/changed");
        let mut new_format = hook("push");
        new_format["config"]["content_type"] = json!("form");
        for changed in [new_url, new_format, hook("issues")] {
            let mut script = view("push");
            script.extend(view_hook(changed));
            let error = json_failure(args, script);
            assert_eq!(
                error["message"],
                format!("Webhook changed before {operation}")
            );
        }

        let mut missing = view("push");
        missing.push(list(json!([])));
        assert_eq!(
            json_failure(args, missing)["message"],
            "Webhook not found in this repository"
        );

        let mut denied = view("push");
        denied.push(response("GET", "", "403 Forbidden", json!("sensitive")));
        assert_eq!(json_failure(args, denied)["status"], 403);
    }
}

#[test]
fn non_string_content_types_stop_edit_and_delete_before_writing() {
    for args in [&["edit", "7", "--clear-secret"], &["delete", "7", "--yes"]] {
        for format in ["json", "form"] {
            let mut valid = hook("push");
            valid["config"]["content_type"] = json!(format);
            let mut malformed = valid.clone();
            malformed["config"]["content_type"] = json!({(format):null});
            // A view reads the list and detail, once initially and again before writing.
            for index in 0..4 {
                let mut script = view_hook(valid.clone());
                script.extend(view_hook(valid.clone()));
                script.truncate(index);
                script.push(view_hook(malformed.clone()).remove(index % 2));
                let (error, requests) = json_failure_with_requests(args, script);
                assert_eq!(requests.len(), index + 1);
                assert!(requests.iter().all(|request| request.method == "GET"));
                assert_eq!(
                    error["cause"], "invalid_json",
                    "{args:?} {format} GET {index}: {error}"
                );
            }
        }
    }
}
