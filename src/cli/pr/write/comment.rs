use crate::cli::common::RepoContext;
use crate::cli::issue_like::latest_comment_by_current_user;
use crate::error::{GbError, Result};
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
    let comments = ctx
        .client
        .list_issue_comments(&ctx.owner, &ctx.repo, number)
        .await?;
    let mut matches = comments.iter().filter(|comment| comment.id == id);
    let Some(comment) = matches.next().filter(|_| matches.next().is_none()) else {
        return Err(GbError::Other(format!(
            "Expected one discussion comment {id} on PR #{number}"
        )));
    };
    if author.trim().is_empty()
        || comment
            .user
            .as_ref()
            .is_none_or(|user| user.login != author)
    {
        return Err(GbError::Other(format!(
            "Cannot verify ownership of discussion comment {id}"
        )));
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
    let ctx = RepoContext::resolve(hostname, cli_repo, cli_profile)?;
    let (number, id) = (target.number, target.id);
    super::super::target::require_pull_request(&ctx, number).await?;
    let user = ctx.client.current_user().await?;
    let author = &user.login;
    let read = || discussion_body(&ctx, number, id, author);
    let original = read().await?;
    let body = crate::cli::input::comment_seed(input, &original).await?;
    let current = read().await?;
    if current != body {
        if current != original {
            return Err(GbError::Other(format!(
                "Discussion comment {id} changed during editing"
            )));
        }
        // A lost response may still mean the edit was saved. Never replay the PATCH.
        let update = ctx
            .client
            .update_issue_comment(
                &ctx.owner,
                &ctx.repo,
                id,
                &CreateComment { body: body.clone() },
            )
            .await;
        let saved = read().await;
        if !matches!(&saved, Ok(value) if value == &body) {
            let context = format!("Cannot verify saved body for discussion comment {id} on PR #{number}. Inspect it before retrying.");
            let source = match update.err().or_else(|| saved.err()) {
                Some(source) => GbError::Context {
                    context,
                    source: Box::new(source),
                },
                None => GbError::Other(context),
            };
            return Err(GbError::Unverified {
                source: Box::new(source),
            });
        }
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
