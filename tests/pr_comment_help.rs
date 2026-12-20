mod support;
use support::gb_cmd::{assert_success, GbTestEnv};

#[test]
fn kind_help_advertises_all_as_the_default() {
    let env = GbTestEnv::new();
    for (args, default_help) in [
        (vec!["pr", "view", "--help"], "default all"),
        (vec!["pr", "comment", "list", "--help"], "[default: all]"),
    ] {
        let output = env.command().args(args).output().unwrap();
        assert_success(&output);
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(text.contains(default_help), "{text}");
        assert!(!text.contains("discussion (default)"), "{text}");
    }
}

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
        for (args, discussion, default) in [
            (
                vec!["pr", "view"],
                "discussion (comment_details)",
                "default all",
            ),
            (
                vec!["pr", "comment", "list"],
                "discussion (JSON: comments)",
                "[default: all]",
            ),
        ] {
            let output = env.command().args(args).arg(flag).output().unwrap();
            assert_success(&output);
            let text = String::from_utf8_lossy(&output.stdout);
            for term in [discussion, "review_comments", "comment_coverage", default] {
                assert!(text.contains(term), "{text}");
            }
            if flag == "--help" {
                assert!(text.contains("count") && text.contains("null"), "{text}");
            }
        }
    }
}
