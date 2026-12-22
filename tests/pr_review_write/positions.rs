use super::*;

fn before_reply(base: &str, head: &str, conversation: &str) -> Vec<ScriptedResponse> {
    with_verified_web_session(vec![
        get_pr(base, head),
        get_pr(base, head),
        html("POST", "/bucket/signin", "200 OK", "")
            .with_header("set-cookie", "session=test; Path=/"),
        html("GET", WEB, "200 OK", conversation),
    ])
}

#[test]
fn replies_explain_unusable_display_positions_without_posting() {
    let (env, base, head) = fixture();
    let visible = page(true, "bob");
    let with_lines = |attributes: &str| visible.replace("newline=\"1\"", attributes);
    for (conversation, reason) in [
        (with_lines("oldline=\"1\""), "line_not_in_diff"),
        (
            with_lines("oldline=\"1\" newline=\"1\""),
            "display_position_mismatch",
        ),
        (with_lines(""), "file_level_position"),
        (
            visible.replace("new file.txt", "absent.txt"),
            "file_not_in_diff",
        ),
        (
            visible.replace("commit-comment-box inline-comment", "commit-comment-box"),
            "outdated_position",
        ),
    ] {
        let (port, server) = spawn_scripted_server(before_reply(&base, &head, &conversation));
        let output = identified(&env, port, "reply");
        assert_failure(&output);
        let record: Value = serde_json::from_slice(&output.stderr).unwrap();
        let error = &record["error"];
        assert_eq!(error["code"], "review_write_unavailable");
        assert_eq!(error["cause"], "invalid_write_target");
        assert_eq!(error["reason"], reason, "{error}");
        if reason == "line_not_in_diff" {
            let message = error["message"].as_str().unwrap();
            assert!(message.contains("old line 1"), "{message}");
            assert!(message.contains("comment 1"), "{message}");
        }
        assert_eq!(posts(&server.join().unwrap()), 0);
    }
}

#[test]
fn replies_keep_the_old_side_for_a_deleted_file() {
    let (env, _, base) = fixture();
    run_git(env.path(), &["rm", "new file.txt"]);
    run_git(env.path(), &["commit", "-m", "delete"]);
    let head = git_output(env.path(), &["rev-parse", "HEAD"]);
    let conversation = page(true, "bob").replace("newline=\"1\"", "oldline=\"1\"");
    let mut frames = before_reply(&base, &head, &conversation);
    frames.extend([
        get_pr(&base, &head),
        get_pr(&base, &head),
        html(
            "POST",
            &format!("/bucket/alice/project/commit/{head}/comment/_data/new"),
            "403 Forbidden",
            "denied",
        ),
    ]);
    let (port, server) = spawn_scripted_server(frames);
    let output = identified(&env, port, "reply");
    assert_failure(&output);
    let requests = server.join().unwrap();
    assert_eq!(posts(&requests), 1);
    let body = &requests.last().unwrap().body;
    assert!(body.contains("oldLineNumber=1"));
    assert!(!body.contains("newLineNumber="));
}
