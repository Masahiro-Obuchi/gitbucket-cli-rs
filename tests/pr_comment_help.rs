mod support;
use support::gb_cmd::GbTestEnv;

fn check_comment_help(args: &[&str], expected: &[&str], excluded: &[&str]) {
    let env = GbTestEnv::new();
    for flag in ["-h", "--help"] {
        let text = env.help(args, flag);
        for &term in
            expected
                .iter()
                .chain(&["--json-fields", "review_comments", "comment_coverage"])
        {
            assert!(text.contains(term), "missing {term} in {text}");
        }
        for &term in excluded.iter().chain(&["discussion (default)"]) {
            assert!(!text.contains(term), "unexpected {term} in {text}");
        }
        if flag == "--help" {
            for term in ["count of 0", "null count", "unavailable or not requested"] {
                assert!(text.contains(term), "missing {term} in {text}");
            }
        }
    }
}

#[test]
fn view_help_distinguishes_requested_comment_arrays() {
    check_comment_help(
        &["pr", "view"],
        &[
            "discussion (comment_details)",
            "default all",
            "omits unrequested comment arrays",
        ],
        &[],
    );
}

#[test]
fn comment_list_help_uses_comment_json_fields() {
    check_comment_help(
        &["pr", "comment", "list"],
        &[
            "discussion (JSON: comments)",
            "[default: all]",
            "Use --kind to limit fetching",
            "comments,review_comments,comment_coverage",
        ],
        &["title,user.login"],
    );
}
