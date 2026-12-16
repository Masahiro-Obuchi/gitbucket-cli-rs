use std::io::{Seek, SeekFrom};

use crate::application::pull_request::load_saved_pull_request;
use crate::cli::common::RepoContext;
use crate::error::{GbError, Result};
use crate::git::{snapshot, GitCommandExt};

use super::git::{fetch_namespace, target_identity};

async fn prepare_comparison(
    hostname: &Option<String>,
    cli_repo: &Option<String>,
    cli_profile: &Option<String>,
    number: u64,
) -> Result<(String, crate::domain::pull_request::PullRequestSnapshot)> {
    let ctx = RepoContext::resolve(hostname, cli_repo, cli_profile)?;
    let saved = load_saved_pull_request(&ctx.client, &ctx.owner, &ctx.repo, number).await?;
    let namespace = fetch_namespace(&target_identity(&ctx, number));
    let repository = format!("{}/{}", ctx.owner, ctx.repo);
    snapshot::ensure_commits(
        &ctx.git_auth,
        &saved.snapshot,
        saved.base_repository.as_ref(),
        saved.head_repository.as_ref(),
        &repository,
        &namespace,
        true,
    )?;
    Ok((repository, saved.snapshot))
}

pub(super) async fn fetch(
    hostname: &Option<String>,
    cli_repo: &Option<String>,
    cli_profile: &Option<String>,
    number: u64,
    json: bool,
) -> Result<()> {
    let (repository, comparison) =
        prepare_comparison(hostname, cli_repo, cli_profile, number).await?;
    let base = comparison.base.as_str();
    let head = comparison.head.as_str();
    if json {
        return crate::output::print_json(&serde_json::json!({
            "repository": repository,
            "pr_number": number,
            "base_commit_id": base,
            "head_commit_id": head,
            "verified": true,
        }));
    }
    println!("{repository}#{number}\nBase: {base}\nHead: {head}");
    Ok(())
}

pub(super) async fn diff(
    hostname: &Option<String>,
    cli_repo: &Option<String>,
    cli_profile: &Option<String>,
    number: u64,
    no_pager: bool,
) -> Result<()> {
    let (_, comparison) = prepare_comparison(hostname, cli_repo, cli_profile, number).await?;
    // 4.44's base.sha is the saved comparison starting commit. Compare exact trees;
    // never recalculate against moving tips or substitute an unverified .diff.
    let mut patch = tempfile::tempfile()?;
    let output = snapshot::command()
        .args([
            "--no-pager",
            "diff",
            "--binary",
            "--full-index",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--find-renames",
            "--no-relative",
            "--ignore-submodules=none",
            "--submodule=short",
            comparison.base.as_str(),
            comparison.head.as_str(),
            "--",
        ])
        .bounded_output_to_file(patch.try_clone()?)?;
    if !output.status.success() {
        return Err(GbError::DiffUnavailable {
            number, cause: "git_diff_failed", message: "Git could not compare the verified saved commit trees. No partial diff was printed.".into(),
        });
    }
    patch.seek(SeekFrom::Start(0))?;
    crate::output::page_reader(&mut patch, no_pager)?;
    Ok(())
}
