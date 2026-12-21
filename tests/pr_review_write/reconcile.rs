use super::*;
use std::fs;

fn user(actor: &str) -> ScriptedResponse {
    ScriptedResponse::json(
        "GET /bucket/api/v3/user HTTP/1.1",
        "200 OK",
        &json!({"login":actor}).to_string(),
    )
}

#[test]
fn portable_receipt_checks_only_with_get() {
    for reply in [false, true] {
        let (env, base, head) = fixture();
        let mut frames = script(&base, &head, "success");
        let id = if reply { 2 } else { 1 };
        let mut after = page(true, "alice");
        let mut raw = EDIT.to_owned();
        let mut split = String::new();
        if reply {
            let second = fragment()
                .replace("discussion_r1", "discussion_r2")
                .replace("commit-comment-1", "commit-comment-2")
                .replace("commit-commentContent-1", "commit-commentContent-2");
            after = after.replace(&fragment(), &format!("{}{second}", fragment()));
            let parent_panel = review_panel(1, &fragment());
            split = page(true, "alice").replace(
                &parent_panel,
                &format!("{parent_panel}{}", review_panel(2, &second)),
            );
            raw = EDIT.replace("/1?", "/2?");
            let n = frames.len();
            frames[n - 7].body = page(true, "alice");
            frames[n - 4].body = second;
            frames[n - 3].body = after.clone();
            frames[n - 2] = html("GET", &raw, "200 OK", &edit_form(id, "new body"));
        }
        let start = frames.len();
        let pr = || get_pr(&base, &head);
        let list = || html("GET", WEB, "200 OK", &after);
        let edit = || html("GET", &raw, "200 OK", &edit_form(id, "new body"));
        frames.extend([
            pr(),
            user("alice"),
            list(),
            edit(),
            pr(),
            pr(),
            user("bob"),
            pr(),
            html("GET", "/bucket/api/v3/user", "302 Found", "")
                .with_header("location", "/bucket/signin"),
            pr(),
            user("alice"),
            list(),
            html("GET", &raw, "200 OK", &edit_form(id, "edited")),
            pr(),
            user("alice"),
            list(),
            edit(),
            get_pr(&"f".repeat(40), &head),
        ]);
        frames.extend([
            get_pr(&"f".repeat(40), &head),
            html("GET", PR, "403 Forbidden", ""),
        ]);
        if reply {
            frames.extend([
                pr(),
                user("alice"),
                html("GET", WEB, "200 OK", &split),
                edit(),
            ]);
        } else {
            let third = fragment()
                .replace("discussion_r1", "discussion_r3")
                .replace("commit-comment-1", "commit-comment-3")
                .replace("commit-commentContent-1", "commit-commentContent-3");
            let ambiguous = after.replace(&fragment(), &format!("{}{third}", fragment()));
            frames.extend([
                pr(),
                user("alice"),
                html("GET", WEB, "200 OK", &page(false, "alice")),
                pr(),
                user("alice"),
                html("GET", WEB, "200 OK", &ambiguous),
                edit(),
                html(
                    "GET",
                    &EDIT.replace("/1?", "/3?"),
                    "200 OK",
                    &edit_form(3, "new body"),
                ),
            ]);
        }
        let (port, server) = spawn_scripted_server(frames);
        let receipt = env.path().join("handoff.json");
        let host = format!("127.0.0.1:{port}/bucket");
        let mut command = if reply {
            let mut c = env.repo_api_command(&host, "alice/project");
            c.current_dir(env.path())
                .env("GB_USER", "alice")
                .env("GB_PASSWORD", "password")
                .args([
                    "pr", "comment", "reply", "1", "--kind", "inline", "--id", "1", "--web",
                    "--body", "new body",
                ]);
            c
        } else {
            inline_command(&env, port, &[], env.path())
        };
        assert_success(
            &command
                .args(["--request-id", "private-request", "--receipt-out"])
                .arg(&receipt)
                .output()
                .unwrap(),
        );
        let bytes = fs::read_to_string(&receipt).unwrap();
        for secret in [
            "private-request",
            "new body",
            "password",
            "session=test",
            "127.0.0.1",
        ] {
            assert!(!bytes.contains(secret));
        }
        let receiver = GbTestEnv::new();
        let body = receiver.path().join("body");
        fs::write(&body, "new body\r\n").unwrap();
        let run = |repo: &str| {
            receiver
                .repo_api_command(&host, repo)
                .current_dir(receiver.path())
                .env("GB_WEB_COOKIE", "session=receiver")
                .args([
                    "--json-errors",
                    "pr",
                    "comment",
                    "reconcile",
                    "1",
                    "--json",
                    "--receipt",
                ])
                .arg(&receipt)
                .arg("--body-file")
                .arg(&body)
                .output()
                .unwrap()
        };
        let result = run("alice/project");
        assert_success(&result);
        assert_eq!(
            serde_json::from_slice::<Value>(&result.stdout).unwrap()["identity"]["id"],
            id
        );
        let failure = |repo: &str| {
            let output = run(repo);
            assert_failure(&output);
            let record: Value = serde_json::from_slice(&output.stderr).unwrap();
            let error = &record["error"];
            let message = error["message"].as_str().unwrap();
            assert_eq!(
                message
                    .matches("posted no comment and created no local reservation")
                    .count(),
                1,
                "{error}"
            );
            assert!(!message.contains("intent is reserved"));
            assert!(!message.contains("was submitted"), "{message}");
            error.clone()
        };
        let target = failure("alice/other");
        assert_eq!(target["code"], "review_write_unavailable");
        assert_eq!(target["cause"], "invalid_write_target");
        for reason in ["actor differs", "rejected or redirected"] {
            let error = failure("alice/project");
            assert_eq!(error["code"], "auth_error");
            assert!(error["message"].as_str().unwrap().contains(reason));
        }
        let check = |cause: &str, reason: &str| {
            let error = failure("alice/project");
            assert_eq!(error["cause"], cause, "{error}");
            assert!(
                error["message"].as_str().unwrap().contains(reason),
                "{error}"
            );
        };
        check("body_mismatch", "stored Markdown differs");
        check("invalid_write_target", "saved PR comparison changed");
        check(
            "invalid_write_target",
            "Saved comparison differs from receipt",
        );
        let denied = failure("alice/project");
        assert_eq!(denied["code"], "api_error");
        assert_eq!(denied["status"], 403);
        if reply {
            check(
                "invalid_write_target",
                "could not verify the selected position group",
            );
        } else {
            check("no_match", "No matching visible comment");
            check("ambiguous_match", "Multiple matching comments");
        }
        assert_eq!(fs::read_dir(receiver.path()).unwrap().count(), 1);
        let requests = server.join().unwrap();
        for request in &requests[start..] {
            assert_eq!(request.method, "GET");
            if request.target != PR {
                assert_eq!(request.headers["cookie"], "session=receiver");
                assert!(!request.headers.contains_key("authorization"));
            }
        }
        assert_eq!(fs::read_to_string(&receipt).unwrap(), bytes);
        fs::write(&body, "wrong").unwrap();
        assert_eq!(failure("alice/project")["cause"], "invalid_write_target");
    }
}

#[test]
fn existing_output_stops_before_submission() {
    let (env, base, head) = fixture();
    let mut frames = script(&base, &head, "success");
    frames.truncate(frames.len() - 5);
    let (port, server) = spawn_scripted_server(frames);
    let output = inline_command(&env, port, &[], env.path())
        .args(["--receipt-out", "README.md"])
        .output()
        .unwrap();
    assert_failure(&output);
    assert!(String::from_utf8_lossy(&output.stderr).contains("Intent reserved"));
    assert_eq!(
        fs::read_to_string(env.path().join("README.md")).unwrap(),
        "base\n"
    );
    assert_eq!(posts(&server.join().unwrap()), 0);
}
