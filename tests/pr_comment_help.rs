mod support;
use support::gb_cmd::{assert_success, GbTestEnv};

#[test]
fn comment_list_help_uses_comment_json_fields() {
    let env = GbTestEnv::new();

    for help in ["-h", "--help"] {
        let output = env
            .command()
            .args(["pr", "comment", "list", help])
            .output()
            .unwrap();
        assert_success(&output);

        let text = String::from_utf8_lossy(&output.stdout);
        assert!(text.contains("--json-fields"), "{text}");
        assert!(
            text.contains("comments,review_comments,comment_coverage"),
            "{text}"
        );
        assert!(!text.contains("title,user.login"), "{text}");
    }
}

#[test]
fn both_help_forms_distinguish_sources_and_output_fields() {
    let env = GbTestEnv::new();
    for flag in ["-h", "--help"] {
        for (args, discussion, default, selection) in [
            (
                vec!["pr", "view"],
                "discussion (comment_details)",
                "default all",
                "omits unrequested comment arrays",
            ),
            (
                vec!["pr", "comment", "list"],
                "discussion (JSON: comments)",
                "[default: all]",
                "Use --kind to limit fetching",
            ),
        ] {
            let output = env.command().args(args).arg(flag).output().unwrap();
            assert_success(&output);
            let text = String::from_utf8_lossy(&output.stdout);
            assert!(!text.contains("discussion (default)"), "{text}");
            for term in [
                discussion,
                "review_comments",
                "comment_coverage",
                default,
                selection,
            ] {
                assert!(text.contains(term), "{text}");
            }
            if flag == "--help" {
                for term in ["count of 0", "null count", "unavailable or not requested"] {
                    assert!(text.contains(term), "{text}");
                }
            }
        }
    }
}
