use crate::cli::common::RepoContext;
use crate::cli::issue_like::latest_comment_by_current_user;
use crate::error::{discussion_cause, EditPhase, GbError, Result};
use crate::models::comment::{Comment, CreateComment};
use crate::output;

pub(in crate::cli::pr) async fn comment(
    hostname: &Option<String>,
    cli_repo: &Option<String>,
    cli_profile: &Option<String>,
    number: u64,
    body: crate::cli::input::BodyInput,
    edit_last: bool,
    json: bool,
) -> Result<()> {
    let ctx = RepoContext::resolve(hostname, cli_repo, cli_profile)?;

    let editing = edit_last && body.is_editor();
    let existing = if editing {
        super::super::target::require_pull_request(&ctx, number).await?;
        Some(
            latest_comment_by_current_user(&ctx.client, &ctx.owner, &ctx.repo, number, "PR")
                .await?,
        )
    } else {
        None
    };
    let seed = existing
        .as_ref()
        .and_then(|comment| comment.body.as_deref())
        .unwrap_or_default();
    let body_text = crate::cli::input::comment_seed(body, seed).await?;

    if !editing {
        super::super::target::require_pull_request(&ctx, number).await?;
    }

    let comment_body = CreateComment { body: body_text };
    if edit_last {
        let comment = match existing {
            Some(comment) => comment,
            None => {
                latest_comment_by_current_user(&ctx.client, &ctx.owner, &ctx.repo, number, "PR")
                    .await?
            }
        };

        let comment = ctx
            .client
            .update_issue_comment(&ctx.owner, &ctx.repo, comment.id, &comment_body)
            .await?;
        print_comment_result(&comment, number, true, json)?;
    } else {
        let comment = ctx
            .client
            .create_pr_comment(&ctx.owner, &ctx.repo, number, &comment_body)
            .await?;
        print_comment_result(&comment, number, false, json)?;
    }
    Ok(())
}

fn print_comment_result(comment: &Comment, pr_number: u64, edited: bool, json: bool) -> Result<()> {
    if json {
        return output::print_json(comment);
    }

    let action = if edited { "Edited" } else { "Added" };
    println!("✓ {} comment {} on PR #{}", action, comment.id, pr_number);
    if let Some(url) = comment.html_url.as_deref().filter(|url| !url.is_empty()) {
        println!("URL: {}", url);
    }
    Ok(())
}

async fn discussion_body(ctx: &RepoContext, number: u64, id: u64, author: &str) -> Result<String> {
    let comment = ctx
        .client
        .discussion_for_edit(&ctx.owner, &ctx.repo, number, id)
        .await?
        .ok_or_else(|| GbError::Discussion {
            cause: discussion_cause::NOT_FOUND,
            message: format!("Discussion comment {id} was not found on PR #{number}"),
        })?;
    if author.trim().is_empty()
        || comment
            .user
            .as_ref()
            .is_none_or(|user| user.login != author)
    {
        return Err(GbError::Discussion {
            cause: discussion_cause::AUTHOR_UNVERIFIED,
            message: format!("Cannot verify ownership of discussion comment {id}"),
        });
    }
    comment
        .body
        .clone()
        .ok_or_else(|| GbError::Other(format!("Missing body for discussion comment {id}")))
}

pub(in crate::cli::pr) async fn edit_discussion(
    hostname: &Option<String>,
    cli_repo: &Option<String>,
    cli_profile: &Option<String>,
    target: super::super::EditTargetArgs,
    input: crate::cli::input::BodyInput,
) -> Result<()> {
    let (number, id) = (target.number, target.id);
    let (ctx, author, body, needs_update) = async {
        let ctx = RepoContext::resolve(hostname, cli_repo, cli_profile)?;
        super::super::target::require_pull_request(&ctx, number).await?;
        let author = ctx.client.current_user().await?.login.clone();
        let original = discussion_body(&ctx, number, id, &author).await?;
        let body = crate::cli::input::comment_seed(input, &original).await?;
        let current = discussion_body(&ctx, number, id, &author).await?;
        let needs_update = current != body;
        if needs_update && current != original {
            return Err(GbError::Discussion {
                cause: discussion_cause::CHANGED,
                message: format!("Discussion comment {id} changed during editing"),
            });
        }
        Ok((ctx, author, body, needs_update))
    }
    .await
    .map_err(GbError::edit_preflight)?;
    if needs_update {
        // A lost response may still mean the edit was saved. Never replay the PATCH.
        // The REST client never follows redirects.
        let update = ctx
            .client
            .update_issue_comment(
                &ctx.owner,
                &ctx.repo,
                id,
                &CreateComment { body: body.clone() },
            )
            .await
            .map_err(GbError::direct_edit_error);
        verify_discussion_edit(
            number,
            id,
            &body,
            update,
            discussion_body(&ctx, number, id, &author),
        )
        .await?;
    }
    if target.json {
        return output::print_json(&serde_json::json!({
            "status":"verified", "action":"edit", "repository":format!("{}/{}",ctx.owner,ctx.repo),
            "pr_number":number,"kind":"discussion","comment_id":id,"author":author,"body":body,
            "verification":{"target":true,"author":true,"body":true}
        }));
    }
    println!("✓ Verified discussion comment {id} on PR #{number}");
    Ok(())
}

async fn verify_discussion_edit(
    number: u64,
    id: u64,
    body: &str,
    update: Result<Comment>,
    readback: impl std::future::Future<Output = Result<String>>,
) -> Result<()> {
    let submission_error = match update {
        Err(error) if error.is_edit_rejection() => {
            return Err(error.edit_error(EditPhase::Submission))
        }
        other => other.err(),
    };
    let saved = readback.await;
    if !matches!(&saved, Ok(value) if value == body) {
        let context = format!("Cannot verify saved body for discussion comment {id} on PR #{number}. Inspect it before retrying.");
        let source = match submission_error.or_else(|| saved.err()) {
            Some(source) => GbError::Context {
                context,
                source: Box::new(source),
            },
            None => GbError::Other(context),
        };
        return Err(source.edit_error(EditPhase::Verification));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn explicit_rejection_takes_precedence_over_concurrent_edits() {
        for saved in ["original", "requested"] {
            let rejection = GbError::Api {
                status: 403,
                message: "denied".into(),
            };
            let mut read = false;
            let error = verify_discussion_edit(5, 12, "requested", Err(rejection), async {
                read = true;
                Ok(saved.to_owned())
            })
            .await
            .unwrap_err();
            assert!(!read);
            assert_eq!(error.status(), Some(403));
            assert_eq!(error.outcome(), Some("failed"));
            assert!(matches!(error.edit_phase(), Some(EditPhase::Submission)));
        }
    }

    #[tokio::test]
    async fn lost_response_can_be_confirmed_by_readback() {
        let lost = GbError::Io(std::io::ErrorKind::UnexpectedEof.into());
        verify_discussion_edit(5, 12, "requested", Err(lost), async {
            Ok("requested".to_owned())
        })
        .await
        .unwrap();
    }
}
