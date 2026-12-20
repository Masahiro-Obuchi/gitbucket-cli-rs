mod support;
use serde_json::{json, Value};
use support::{
    gb_cmd::{assert_failure, assert_success, GbTestEnv},
    mock_http::{spawn_scripted_server, with_verified_web_session, ScriptedResponse},
};

const PR: &str = "/bucket/api/v3/repos/alice/project/pulls/1";
const DISCUSSION: &str = "/bucket/api/v3/repos/alice/project/issues/1/comments?per_page=100";
const WEB: &str = "/bucket/alice/project/pull/1";
const PAGE: &str = include_str!("fixtures/gitbucket-4.44-review-conversation.html");

fn pr(sha: &str) -> Value {
    json!({"number":1,"title":"PR","state":"open","head":{"ref":"topic","sha":sha},"base":{"ref":"main"}})
}

fn get(path: &str, value: &Value) -> ScriptedResponse {
    ScriptedResponse::json(
        &format!("GET {path} HTTP/1.1"),
        "200 OK",
        &value.to_string(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    All,
    NoComments,
    ReviewFailed,
    DiscussionFailed,
    BothFailed,
    ReviewOnly,
    BadLayout,
    Expired,
    RedirectLogin,
    HttpError,
    PublicHttp,
    HeadChanged,
    MissingForkDetails,
    Collision,
    PartialLayout,
    PublicWhitespace,
    PublicRead,
}

impl Scenario {
    fn is_public(self) -> bool {
        matches!(
            self,
            Self::PublicRead | Self::PublicWhitespace | Self::PublicHttp
        )
    }

    fn snapshots(self) -> (Vec<ScriptedResponse>, Vec<ScriptedResponse>) {
        let raw = pr(&"a".repeat(40));
        let initial = get(PR, &raw);
        let recheck = get(PR, &raw);
        match self {
            Self::MissingForkDetails => {
                let fallback = || {
                    get(
                        "/bucket/api/v3/repos/alice/project/pulls?state=all",
                        &json!([raw]),
                    )
                };
                let empty = ScriptedResponse::json(&format!("GET {PR} HTTP/1.1"), "200 OK", "");
                (
                    vec![empty, fallback()],
                    vec![get(PR, &Value::Null), fallback()],
                )
            }
            Self::Collision => {
                let mut metadata = raw;
                metadata["review_comments"] = json!("server metadata");
                (vec![get(PR, &metadata)], vec![recheck])
            }
            Self::HeadChanged => (vec![initial], vec![get(PR, &pr(&"b".repeat(40)))]),
            Self::BadLayout
            | Self::PartialLayout
            | Self::Expired
            | Self::HttpError
            | Self::RedirectLogin
            | Self::PublicHttp
            | Self::ReviewFailed
            | Self::BothFailed => (vec![initial], vec![]),
            Self::All
            | Self::NoComments
            | Self::DiscussionFailed
            | Self::ReviewOnly
            | Self::PublicWhitespace
            | Self::PublicRead => (vec![initial], vec![recheck]),
        }
    }

    fn review_only(self) -> bool {
        matches!(
            self,
            Scenario::ReviewOnly
                | Scenario::BadLayout
                | Scenario::Expired
                | Scenario::RedirectLogin
                | Scenario::HttpError
                | Scenario::PublicHttp
                | Scenario::HeadChanged
        )
    }
}

fn script(mode: Scenario) -> Vec<ScriptedResponse> {
    let (mut frames, recheck) = mode.snapshots();
    if !mode.review_only() {
        frames.push(match mode {
            Scenario::NoComments | Scenario::ReviewFailed => get(DISCUSSION, &json!([])),
            Scenario::DiscussionFailed | Scenario::BothFailed => ScriptedResponse::json(
                &format!("GET {DISCUSSION} HTTP/1.1"),
                "500 Internal Server Error",
                "{}",
            ),
            _ => get(
                DISCUSSION,
                &json!([{"id":1,"body":"ordinary body","user":{"login":"alice"}}]),
            ),
        });
    }
    if matches!(
        mode,
        Scenario::PublicHttp | Scenario::ReviewFailed | Scenario::BothFailed
    ) {
        frames.push(ScriptedResponse::html(
            &format!("GET {WEB} HTTP/1.1"),
            "500 Internal Server Error",
            "{}",
        ));
        return frames;
    }
    if !mode.is_public() {
        frames.push(ScriptedResponse::html(
            &format!("GET {WEB} HTTP/1.1"),
            "401 Unauthorized",
            "",
        ));
        frames.push(
            ScriptedResponse::html("POST /bucket/signin HTTP/1.1", "200 OK", "")
                .with_header("set-cookie", "session=fixture; HttpOnly; Path=/"),
        );
    }
    let status = match mode {
        Scenario::Expired => "403 Forbidden",
        Scenario::RedirectLogin => "302 Found",
        Scenario::HttpError => "500 Internal Server Error",
        _ => "200 OK",
    };
    let partial = PAGE.replace(
        "class=\"commit-comment-box inline-comment\" id=\"discussion_r2\"",
        "class=\"new-review-box\" id=\"discussion_r2\"",
    );
    let whitespace = PAGE.replace("new file.txt", " new file.txt ");
    let page = ScriptedResponse::html(
        &format!("GET {WEB} HTTP/1.1"),
        status,
        if mode == Scenario::NoComments {
            r#"<ul id="pullreq-tab"><li class="active"><a href="/alice/project/pull/1">Conversation</a></li></ul><div id="comment-list"><div class="panel issue-comment-box"><div id="issueContent"></div></div></div>"#
        } else if mode == Scenario::BadLayout {
            "<html>unknown</html>"
        } else if mode == Scenario::PartialLayout {
            &partial
        } else if mode == Scenario::PublicWhitespace {
            &whitespace
        } else {
            PAGE
        },
    );
    if mode == Scenario::RedirectLogin {
        frames.push(page.with_header("location", "/bucket/signin"));
        frames.push(ScriptedResponse::html(
            "GET /bucket/signin HTTP/1.1",
            "200 OK",
            "<form>Sign in</form>",
        ));
    } else {
        frames.push(page);
    }
    frames.extend(recheck);
    with_verified_web_session(frames)
}

#[derive(Clone, Copy, Debug)]
enum CommentCommand {
    List,
    View,
}

impl CommentCommand {
    fn args(self) -> [&'static str; 4] {
        match self {
            Self::List => ["pr", "comment", "list", "1"],
            Self::View => ["pr", "view", "1", "--comments"],
        }
    }

    fn discussion_field(self) -> &'static str {
        match self {
            Self::List => "comments",
            Self::View => "comment_details",
        }
    }
}

fn run(
    mode: Scenario,
    kind: CommentCommand,
) -> (
    std::process::Output,
    Vec<support::mock_http::CapturedRequest>,
) {
    run_json(mode, kind, &["--json"])
}

fn run_json(
    mode: Scenario,
    kind: CommentCommand,
    format: &[&str],
) -> (
    std::process::Output,
    Vec<support::mock_http::CapturedRequest>,
) {
    let env = GbTestEnv::new();
    let (port, server) = spawn_scripted_server(script(mode));
    let mut command = env.repo_api_command(format!("127.0.0.1:{port}/bucket"), "alice/project");
    command
        .env("GB_USER", "alice")
        .env("GB_PASSWORD", "fixture-password")
        .arg("--json-errors");
    command.args(kind.args());
    if mode.is_public() {
        command.env_remove("GB_USER").env_remove("GB_PASSWORD");
    }
    if mode.review_only() {
        command.args(["--kind", "review"]);
    }
    command.args(format);
    let output = command.output().unwrap();
    (output, server.join().unwrap())
}

fn normalized_json(output: &std::process::Output) -> Value {
    assert_success(output);
    let mut value = serde_json::from_slice(&output.stdout).unwrap();
    normalize_target(&mut value);
    value
}

fn normalize_target(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for (name, value) in object {
                if matches!(name.as_str(), "instance" | "html_url") {
                    if let Some(text) = value.as_str() {
                        let url = url::Url::parse(text).unwrap();
                        *value = json!(format!(
                            "https://example.test{}{}",
                            url.path(),
                            url.fragment()
                                .map(|fragment| format!("#{fragment}"))
                                .unwrap_or_default()
                        ));
                    }
                } else {
                    normalize_target(value);
                }
            }
        }
        Value::Array(array) => {
            for value in array {
                normalize_target(value);
            }
        }
        _ => {}
    }
}

#[test]
fn view_and_list_share_review_collection_with_typed_ids_and_explicit_limits() {
    let (list, requests) = run(Scenario::All, CommentCommand::List);
    let list = normalized_json(&list);
    let (view, _) = run(Scenario::All, CommentCommand::View);
    let view = normalized_json(&view);
    assert_eq!(view["comment_details"], list["comments"]);
    assert_eq!(view["review_comments"], list["review_comments"]);
    assert_eq!(view["comment_coverage"], list["comment_coverage"]);
    assert_eq!(list["comments"][0]["id"], 1);
    assert_eq!(
        list["review_comments"][0]["identity"],
        json!({"kind":"inline","instance":"https://example.test/bucket","repository":"alice/project","id":1})
    );
    assert_eq!(list["review_comments"].as_array().unwrap().len(), 5);
    assert!(list["review_comments"][0]["pull_request"].is_null());
    assert_eq!(list["review_comments"][0]["visible_on_pull_request"], 1);
    assert_eq!(
        list["comment_coverage"]["review"]["status"],
        "complete_for_scope"
    );
    assert!(list["comment_coverage"]["historical_review_complete"].is_null());
    assert_eq!(
        list["review_comments"][0]["body"]["format"],
        "rendered_html"
    );
    assert!(list["review_comments"][0]["body"]["markdown"].is_null());
    assert_eq!(requests.iter().filter(|r| r.method != "GET").count(), 1); // Sign-in only.
    let web = requests
        .iter()
        .find(|r| r.target == WEB && r.headers.contains_key("cookie"))
        .unwrap();
    assert!(!web.headers.contains_key("authorization"));
    assert!(web
        .headers
        .get("cookie")
        .unwrap()
        .contains("session=fixture"));
}

#[test]
fn explicit_review_filter_does_not_fetch_discussion_and_empty_fork_details_can_recover() {
    let (output, requests) = run(Scenario::ReviewOnly, CommentCommand::List);
    assert_success(&output);
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(value["comments"].is_null());
    assert_eq!(
        value["comment_coverage"]["discussion"]["status"],
        "not_requested"
    );
    assert!(!requests
        .iter()
        .any(|r| r.target.contains("/issues/1/comments")));
    let (output, _) = run(Scenario::MissingForkDetails, CommentCommand::View);
    assert_success(&output);
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(value["head"].is_null());
    assert_eq!(value["review_comments"].as_array().unwrap().len(), 5);
    let (output, requests) = run(Scenario::ReviewOnly, CommentCommand::View);
    assert_success(&output);
    let view: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(view.get("comment_details").is_none());
    assert_eq!(
        view["comment_coverage"]["discussion"]["status"],
        "not_requested"
    );
    assert!(!requests
        .iter()
        .any(|r| r.target.contains("/issues/1/comments")));
}

#[test]
fn layout_auth_http_and_head_change_fail_without_partial_json_or_mutation() {
    for (mode, code, cause) in [
        (
            Scenario::BadLayout,
            "review_comments_unavailable",
            Some("unsupported_markup"),
        ),
        (Scenario::Expired, "auth_error", None),
        (Scenario::RedirectLogin, "auth_error", None),
        (Scenario::HttpError, "api_error", None),
        (Scenario::PublicHttp, "api_error", None),
        (
            Scenario::HeadChanged,
            "review_comments_unavailable",
            Some("head_changed"),
        ),
    ] {
        let (output, requests) = run(mode, CommentCommand::List);
        assert_failure(&output);
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["error"]["code"], code);
        if let Some(cause) = cause {
            assert_eq!(error["error"]["cause"], cause);
        }
        if mode == Scenario::HttpError {
            assert_eq!(error["error"]["status"], 500);
        }
        assert_eq!(
            requests.iter().filter(|r| r.method != "GET").count(),
            if mode == Scenario::PublicHttp { 0 } else { 1 }
        );
    }
}

#[test]
fn discussion_filter_reports_coverage_without_web_credentials() {
    let env = GbTestEnv::new();
    let (port, server) = spawn_scripted_server(vec![
        get(PR, &json!({"number":1,"title":"ordinary","state":"open"})),
        get(
            "/bucket/api/v3/repos/alice/project/issues/1/comments?per_page=100",
            &json!([{"id":1,"body":"ordinary"}]),
        ),
    ]);
    let output = env
        .repo_api_command(format!("127.0.0.1:{port}/bucket"), "alice/project")
        .args([
            "pr",
            "comment",
            "list",
            "1",
            "--kind",
            "discussion",
            "--json",
        ])
        .output()
        .unwrap();
    assert_success(&output);
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["comments"], json!([{"id":1,"body":"ordinary"}]));
    assert!(value["review_comments"].is_null());
    assert_eq!(
        value["comment_coverage"]["review"]["status"],
        "not_requested"
    );
    assert!(output.stderr.is_empty());
    assert!(server.join().unwrap().iter().all(|r| r.method == "GET"));
}

#[test]
fn default_all_distinguishes_empty_discussion_from_missing_web_credentials() {
    let env = GbTestEnv::new();
    for format in [
        vec!["--json"],
        vec!["--json-fields", "comments,comment_coverage.review.reason"],
        vec![],
    ] {
        let (port, server) = spawn_scripted_server(vec![
            get(PR, &pr(&"a".repeat(40))),
            get(DISCUSSION, &json!([])),
            ScriptedResponse::html(&format!("GET {WEB} HTTP/1.1"), "401 Unauthorized", ""),
            get("/bucket/api/v3/user", &json!({"login":"alice"})),
        ]);
        let output = env
            .repo_api_command(format!("127.0.0.1:{port}/bucket"), "alice/project")
            .env_remove("GB_PASSWORD")
            .args(["pr", "comment", "list", "1"])
            .args(&format)
            .output()
            .unwrap();
        assert_success(&output);
        match format.as_slice() {
            ["--json"] => {
                let value: Value = serde_json::from_slice(&output.stdout).unwrap();
                assert_eq!(value["comments"], json!([]));
                assert_eq!(
                    value["comment_coverage"]["discussion"]["status"],
                    "complete"
                );
                assert!(value["review_comments"].is_null());
                assert_eq!(value["comment_coverage"]["review"]["status"], "unavailable");
                assert_eq!(
                    value["comment_coverage"]["review"]["reason"],
                    "web_password_required"
                );
            }
            ["--json-fields", _] => {
                let value: Value = serde_json::from_slice(&output.stdout).unwrap();
                assert_eq!(
                    value,
                    json!({"comments": [], "comment_coverage":{"review":{"reason":"web_password_required"}}})
                );
            }
            _ => {
                let text = String::from_utf8_lossy(&output.stdout);
                assert!(text.contains("gb auth web-login"));
                assert!(text.contains("Set GB_PASSWORD"));
            }
        }
        assert!(server
            .join()
            .unwrap()
            .iter()
            .all(|request| request.method == "GET"));
    }
}

#[test]
fn default_all_preserves_reviews_when_discussion_fails() {
    let env = GbTestEnv::new();
    let raw = pr(&"a".repeat(40));
    let (port, server) = spawn_scripted_server(vec![
        get(PR, &raw),
        ScriptedResponse::json(&format!("GET {DISCUSSION} HTTP/1.1"), "403 Forbidden", "{}"),
        ScriptedResponse::html(&format!("GET {WEB} HTTP/1.1"), "200 OK", PAGE),
        get(PR, &raw),
    ]);
    let output = env
        .repo_api_command(format!("127.0.0.1:{port}/bucket"), "alice/project")
        .args(["pr", "view", "1", "--comments", "--json"])
        .output()
        .unwrap();
    assert_success(&output);
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(value["comment_details"].is_null());
    assert_eq!(
        value["comment_coverage"]["discussion"]["status"],
        "unavailable"
    );
    assert_eq!(
        value["comment_coverage"]["discussion"]["reason"],
        "access_denied"
    );
    assert_eq!(value["review_comments"].as_array().unwrap().len(), 5);
    assert_eq!(
        value["comment_coverage"]["review"]["status"],
        "complete_for_scope"
    );
    assert_eq!(server.join().unwrap().len(), 4);
}

#[test]
fn default_all_fails_if_neither_source_can_be_read() {
    let env = GbTestEnv::new();
    let (port, server) = spawn_scripted_server(vec![
        get(PR, &pr(&"a".repeat(40))),
        ScriptedResponse::json(&format!("GET {DISCUSSION} HTTP/1.1"), "403 Forbidden", "{}"),
        ScriptedResponse::html(
            &format!("GET {WEB} HTTP/1.1"),
            "500 Internal Server Error",
            "",
        ),
    ]);
    let output = env
        .repo_api_command(format!("127.0.0.1:{port}/bucket"), "alice/project")
        .args(["pr", "comment", "list", "1", "--json"])
        .output()
        .unwrap();
    assert_failure(&output);
    assert!(output.stdout.is_empty());
    assert_eq!(server.join().unwrap().len(), 3);
}

#[test]
fn inline_kind_cannot_accidentally_select_a_mutation_or_be_used_without_comments() {
    for args in [
        vec!["pr", "view", "1", "--kind", "all"],
        vec![
            "pr",
            "comment",
            "1",
            "--kind",
            "review",
            "--body",
            "must not post",
        ],
        vec!["pr", "comment", "list", "1", "--kind", "unknown"],
    ] {
        let env = GbTestEnv::new();
        let output = env.command().args(args).output().unwrap();
        assert_failure(&output);
        assert_eq!(output.status.code(), Some(2));
    }
}

#[test]
fn public_reviews_need_no_password_and_do_not_start_a_cookie_session() {
    let (output, requests) = run(Scenario::PublicRead, CommentCommand::List);
    assert_success(&output);
    let value: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["review_comments"].as_array().unwrap().len(), 5);
    assert_eq!(
        value["comment_coverage"]["review_access"],
        "token_or_public"
    );
    assert!(value["comment_coverage"]["web_actor"].is_null());
    assert!(requests.iter().all(|request| request.method == "GET"));
}

#[test]
fn view_review_augmentation_does_not_overwrite_existing_server_metadata() {
    let (output, _) = run(Scenario::Collision, CommentCommand::View);
    assert_failure(&output);
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("without losing server data"));
}

#[test]
fn unrecognized_review_group_preserves_only_the_verified_discussion() {
    for kind in [CommentCommand::List, CommentCommand::View] {
        let (output, _) = run(Scenario::PartialLayout, kind);
        assert_success(&output);
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        let field = kind.discussion_field();
        assert_eq!(value[field][0]["body"], "ordinary body");
        assert!(value["review_comments"].is_null());
        assert_eq!(value["comment_coverage"]["review"]["status"], "unavailable");
        assert_eq!(
            value["comment_coverage"]["review"]["reason"],
            "unsupported_markup"
        );
    }
}

#[test]
fn view_and_list_preserve_whitespace_in_rendered_review_paths() {
    for kind in [CommentCommand::List, CommentCommand::View] {
        let (output, requests) = run(Scenario::PublicWhitespace, kind);
        assert_success(&output);
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            value["review_comments"][0]["position"]["path"],
            " new file.txt "
        );
        assert_eq!(
            value["review_comments"][1]["position"]["path"],
            " new file.txt "
        );
        assert!(requests.iter().all(|request| request.method == "GET"));
    }
}

fn request_sequence(requests: &[support::mock_http::CapturedRequest]) -> Vec<(&str, &str)> {
    requests
        .iter()
        .map(|r| (r.method.as_str(), r.target.as_str()))
        .collect()
}

#[test]
fn coverage_counts_match_returned_arrays_before_field_selection() {
    for kind in [CommentCommand::List, CommentCommand::View] {
        for (mode, discussion, review) in [
            (Scenario::All, Some(1), Some(5)),
            (Scenario::NoComments, Some(0), Some(0)),
            (Scenario::ReviewFailed, Some(0), None),
            (Scenario::DiscussionFailed, None, Some(5)),
            (Scenario::ReviewOnly, None, Some(5)),
        ] {
            let (out, requests) = run(mode, kind);
            let data = normalized_json(&out);
            let coverage = &data["comment_coverage"];
            for (source, field, expected) in [
                ("discussion", kind.discussion_field(), discussion),
                ("review", "review_comments", review),
            ] {
                assert_eq!(
                    coverage[source].get("count"),
                    Some(&json!(expected)),
                    "{mode:?} {source}"
                );
                assert_eq!(data[field].as_array().map(Vec::len), expected);
                if expected.is_none() && !mode.review_only() {
                    assert_eq!(data.get(field), Some(&Value::Null));
                    assert_eq!(coverage[source]["status"], "unavailable");
                    assert!(coverage[source]["reason"].is_string());
                }
            }
            let counts = json!({"comment_coverage": {
                "discussion": {"count": discussion},
                "review": {"count": review},
            }});
            for (fields, expected) in [
                ("comment_coverage", json!({"comment_coverage": coverage})),
                (
                    "comment_coverage.discussion.count,comment_coverage.review.count",
                    counts,
                ),
            ] {
                let (selected, projected_requests) =
                    run_json(mode, kind, &["--json-fields", fields]);
                let projection = normalized_json(&selected);
                assert_eq!(projection, expected, "{mode:?} {fields}");
                assert_eq!(
                    request_sequence(&requests),
                    request_sequence(&projected_requests),
                    "{mode:?} {fields}"
                );
            }
        }
        let (failed, _) = run(Scenario::BothFailed, kind);
        assert_eq!(failed.status.code(), Some(1));
        assert!(failed.stdout.is_empty());
    }
}
