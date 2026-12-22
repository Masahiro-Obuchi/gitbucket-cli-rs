//! CLI input/authentication and Git adapter composition for review mutations.
use super::{EditCommentKind, EditTargetArgs, PrCommentArgs, ReviewTargetArgs};
use crate::application::{pull_request::load_saved_pull_request, review_write::Writer};
use crate::cli::common::{create_web_session, RepoContext};
use crate::domain::{pull_request::CommitId, review_write::*};
use crate::error::Result;
use crate::git::{review_position, snapshot};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Create,
    Edit,
    Reply,
    Delete,
}

pub(super) struct InlineTarget {
    number: u64,
    id: u64,
    commit: Option<String>,
    json: bool,
}

impl TryFrom<ReviewTargetArgs> for InlineTarget {
    type Error = crate::error::GbError;

    fn try_from(target: ReviewTargetArgs) -> Result<Self> {
        if target.kind != "inline" || !target.web {
            return Err(invalid(
                "Inline operations require --kind inline and --web.",
            ));
        }
        let ReviewTargetArgs {
            number,
            id,
            commit,
            json,
            ..
        } = target;
        Ok(Self {
            number,
            id,
            commit,
            json,
        })
    }
}

impl TryFrom<EditTargetArgs> for InlineTarget {
    type Error = crate::error::GbError;

    fn try_from(target: EditTargetArgs) -> Result<Self> {
        if target.kind != EditCommentKind::Inline || !target.web {
            return Err(invalid("Inline edits require --kind inline and --web."));
        }
        let EditTargetArgs {
            number,
            id,
            commit,
            json,
            ..
        } = target;
        Ok(Self {
            number,
            id,
            commit,
            json,
        })
    }
}

pub(super) struct Request {
    number: u64,
    action: Action,
    id: Option<u64>,
    position: Option<(String, u64, Side)>,
    body: Option<String>,
    body_file: Option<PathBuf>,
    editor: bool,
    commit: Option<String>,
    base_commit: Option<String>,
    receipt_out: Option<PathBuf>,
    request_id: Option<String>,
    json: bool,
}

impl Request {
    pub fn with_receipt(mut self, path: Option<PathBuf>) -> Self {
        self.receipt_out = path;
        self
    }

    pub fn identified(
        target: InlineTarget,
        action: Action,
        body: Option<String>,
        body_file: Option<PathBuf>,
        editor: bool,
        request_id: Option<String>,
    ) -> Self {
        Self {
            number: target.number,
            action,
            id: Some(target.id),
            position: None,
            body,
            body_file,
            editor,
            commit: target.commit,
            base_commit: None,
            receipt_out: None,
            request_id,
            json: target.json,
        }
    }
    pub fn create(number: u64, args: PrCommentArgs) -> Result<Self> {
        let position = match (args.file, args.line, args.side, args.web) {
            (Some(path), Some(line), Some(side), true) => (path, line, side),
            _ => {
                return Err(invalid(
                    "Inline writes require --file, --line, --side and --web.",
                ))
            }
        };
        Ok(Self {
            number,
            action: Action::Create,
            id: None,
            position: Some(position),
            body: args.body,
            body_file: args.body_file,
            editor: args.editor,
            commit: args.commit,
            base_commit: args.base_commit,
            receipt_out: args.receipt_out,
            request_id: args.request_id,
            json: args.json,
        })
    }
}

pub(super) async fn run(
    host: &Option<String>,
    repo: &Option<String>,
    profile: &Option<String>,
    request: Request,
) -> Result<()> {
    let (json, number, action) = (request.json, request.number, request.action);
    let result = execute(host, repo, profile, request).await.map_err(|err| {
        if action == Action::Edit && err.edit_phase().is_none() {
            err.edit_preflight()
        } else {
            err
        }
    })?;
    if json {
        crate::output::print_json(&result)?;
    } else {
        println!(
            "✓ {} {} on PR #{}{}",
            result.action,
            result.identity,
            number,
            if result.reused {
                " (existing confirmed result)"
            } else {
                ""
            }
        );
        if let Some(row) = &result.review {
            println!("URL: {}", row.html_url);
        }
    }
    Ok(())
}

async fn execute(
    host: &Option<String>,
    repo: &Option<String>,
    profile: &Option<String>,
    request: Request,
) -> Result<crate::application::review_write::WriteResult> {
    let input = crate::cli::input::body(request.body, request.body_file, request.editor).await?;
    let editor = input.is_editor();
    let mut body = if request.action == Action::Delete || editor {
        None
    } else {
        let text = crate::cli::input::comment(input).await?;
        Some(normalized_body(&text)?)
    };

    let ctx = RepoContext::resolve(host, repo, profile)?;
    let pr = super::target::require_pull_request(&ctx, request.number).await?;
    if matches!(request.action, Action::Create | Action::Reply)
        && (pr.state != "open" || pr.merged == Some(true))
    {
        return Err(invalid(
            "New inline comments/replies require an open, unmerged PR.",
        ));
    }
    let saved = load_saved_pull_request(&ctx.client, &ctx.owner, &ctx.repo, request.number).await?;
    for (expected, saved_id, option, side) in [
        (
            request.base_commit,
            &saved.snapshot.base,
            "--base-commit",
            "base",
        ),
        (request.commit, &saved.snapshot.head, "--commit", "head"),
    ] {
        if let Some(expected) = expected {
            if CommitId::parse(&expected)? != *saved_id {
                return Err(invalid(format!(
                    "{option} does not match the saved PR {side}. No Web write was attempted."
                )));
            }
        }
    }

    let namespace = super::git::fetch_namespace(&super::git::target_identity(&ctx, request.number));
    snapshot::ensure_commits(
        &ctx.git_auth,
        &saved.snapshot,
        saved.base_repository.as_ref(),
        saved.head_repository.as_ref(),
        &format!("{}/{}", ctx.owner, ctx.repo),
        &namespace,
        true,
    )?;

    // Validate explicit file coordinates before asking for Web credentials.
    let line = if let Some((path, line, side)) = &request.position {
        Some(review_position::verify(
            &saved.snapshot,
            path,
            *line,
            *side,
        )?)
    } else {
        None
    };

    eprintln!("Notice: Inline writes use the verified Cookie Web actor and saved PR diff. CommitComment records can also be visible outside this PR. Replies add at a position group; no parent ID is stored.");
    let session = create_web_session(&ctx.client, &ctx.hostname, profile).await?;
    let writer = Writer {
        client: &ctx.client,
        session: &session,
        owner: &ctx.owner,
        repo: &ctx.repo,
        snapshot: &saved.snapshot,
    };

    let before = writer.rows().await?;
    let target = request
        .id
        .map(|id| writer.selected(&before, id))
        .transpose()?;
    let mut position = line.as_ref().map(|line| line.position.clone());
    let mut diff = line.map(|line| line.diff);
    if let Some(target) = target {
        if request.action != Action::Reply && target.author != session.principal() {
            return Err(invalid(
                "Editing/deleting is limited to your own inline comments.",
            ));
        }
        let actual = writer.current_position(target)?;
        let (line, side) = match (actual.new_line, actual.old_line) {
            (Some(line), _) => (line, Side::New),
            (None, Some(line)) => (line, Side::Old),
            _ => {
                return Err(invalid_position(PositionReason::FileLevelPosition, format!(
                    "Inline comment {} has no line. File-level comments cannot be used for inline writes.", target.identity.id
                )))
            }
        };
        let verified = review_position::verify(&saved.snapshot, &actual.path, line, side).map_err(
            |source| crate::error::GbError::Context {
                context: format!(
                    "Cannot verify inline comment {} on PR #{} against the saved comparison {}..{}",
                    target.identity.id,
                    request.number,
                    saved.snapshot.base.as_str(),
                    saved.snapshot.head.as_str()
                ),
                source: Box::new(source),
            },
        )?;
        if actual
            .old_line
            .is_some_and(|line| Some(line) != verified.position.old_line)
            || actual
                .new_line
                .is_some_and(|line| Some(line) != verified.position.new_line)
        {
            return Err(invalid_position(PositionReason::DisplayPositionMismatch, format!(
                "The displayed old/new lines for inline comment {} disagree with the saved Git diff. Inspect the PR after any recent push. No comment change was sent.", target.identity.id
            )));
        }
        position = Some(actual);
        diff = Some(verified.diff);
    }

    let position = position.ok_or_else(|| invalid("Missing verified inline position."))?;
    if editor {
        let seed = if request.action == Action::Edit {
            session
                .review_edit_body(
                    &ctx.owner,
                    &ctx.repo,
                    target.expect("identified edit").identity.id,
                )
                .await?
        } else {
            String::new()
        };
        let text =
            crate::cli::input::comment_seed(crate::cli::input::BodyInput::Editor, &seed).await?;
        body = Some(normalized_body(&text)?);
    }

    match request.action {
        Action::Create | Action::Reply => {
            writer
                .create(
                    &before,
                    &position,
                    diff.as_deref()
                        .ok_or_else(|| invalid("Missing verified diff snippet."))?,
                    body.as_deref().unwrap_or_default(),
                    target,
                    (
                        request.request_id.as_deref(),
                        request.receipt_out.as_deref(),
                    ),
                )
                .await
        }
        Action::Edit | Action::Delete => {
            writer
                .change(
                    target.ok_or_else(|| invalid("Missing explicit inline identity."))?,
                    &position,
                    body.as_deref(),
                )
                .await
        }
    }
}

pub(super) async fn reconcile(
    host: &Option<String>,
    repo: &Option<String>,
    profile: &Option<String>,
    number: u64,
    receipt: PathBuf,
    body_file: PathBuf,
    json: bool,
) -> Result<()> {
    use crate::config::review_receipt::Handoff;
    const RECOVERY: &str = "Reconciliation posted no comment and created no local reservation. Inspect the PR before submitting another comment";
    let result = async {
        let input = crate::cli::input::body(None, Some(body_file), false).await?;
        let body = normalized_body(&crate::cli::input::comment(input).await?)?;
        let handoff = Handoff::load(&receipt, &body)?;
        let ctx = RepoContext::resolve(host, repo, profile)?;
        let instance = ctx.client.web_url("");
        handoff.check_target(&instance, &format!("{}/{}", ctx.owner, ctx.repo), number)?;
        let saved = load_saved_pull_request(&ctx.client, &ctx.owner, &ctx.repo, number).await?;
        handoff.check_comparison(&saved.snapshot)?;
        let session =
            crate::api::web::GitBucketWebSession::existing(instance, &handoff.actor).await?;
        let writer = Writer {
            client: &ctx.client,
            session: &session,
            owner: &ctx.owner,
            repo: &ctx.repo,
            snapshot: &saved.snapshot,
        };
        writer.reconcile(handoff, &body).await
    }
    .await
    .map_err(|source| crate::error::GbError::Context {
        context: RECOVERY.into(),
        source: Box::new(source),
    })?;
    if json {
        crate::output::print_json(&result)?;
    } else {
        println!("✓ Verified {} on PR #{}", result.identity, number);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::InlineTarget;
    use crate::cli::pr::{EditCommentKind, EditTargetArgs, ReviewTargetArgs};

    #[test]
    fn inline_conversion_checks_kind_and_web_even_without_clap() {
        for (kind, web, valid) in [
            ("inline", true, true),
            ("inline", false, false),
            ("discussion", true, false),
        ] {
            let target = ReviewTargetArgs {
                number: 1,
                kind: kind.into(),
                id: 2,
                commit: None,
                web,
                json: false,
            };
            let edit = EditTargetArgs {
                number: 7,
                id: 3,
                web,
                json: true,
                commit: Some("head".into()),
                kind: if kind == "inline" {
                    EditCommentKind::Inline
                } else {
                    EditCommentKind::Discussion
                },
            };
            let edited = InlineTarget::try_from(edit);
            let result = InlineTarget::try_from(target);
            if valid {
                let edit = edited.unwrap();
                assert_eq!((edit.number, edit.id), (7, 3));
                assert_eq!(edit.commit.as_deref(), Some("head"));
                assert!(edit.json);
                let inline = result.unwrap();
                assert_eq!(inline.number, 1);
                assert_eq!(inline.id, 2);
            } else {
                assert!(edited.is_err());
                assert!(result.is_err());
            }
        }
    }
}
