//! Issue and PR label intent is applied as deltas, never as a full-set replacement.
use std::collections::BTreeSet;

use crate::api::label::validate_label_segment;
use crate::cli::common::RepoContext;
use crate::error::{GbError, Result};

pub(crate) struct LabelChanges {
    target: &'static str,
    add: BTreeSet<String>,
    remove: BTreeSet<String>,
}

impl LabelChanges {
    pub(crate) fn new(target: &'static str, add: Vec<String>, remove: Vec<String>) -> Result<Self> {
        for (flag, names) in [("--add-label", &add), ("--remove-label", &remove)] {
            for name in names {
                if name.is_empty() {
                    return Err(GbError::Other(format!(
                        "Label names must not be empty. Remove empty entries or omit {flag} when no labels are needed."
                    )));
                }
                validate_label_segment(name)?;
            }
        }
        let add: BTreeSet<_> = add.into_iter().collect();
        let remove = remove
            .into_iter()
            .filter(|name| !add.contains(name))
            .collect();
        Ok(Self {
            target,
            add,
            remove,
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.add.is_empty() && self.remove.is_empty()
    }

    /// Fail before a metadata mutation if an addition would implicitly create a
    /// repository label (a non-GitHub behavior of the pinned server's add route).
    pub(crate) async fn preflight(&self, ctx: &RepoContext) -> Result<()> {
        let target = self.target;
        for name in &self.add {
            let label = ctx.client.get_label(&ctx.owner, &ctx.repo, name).await.map_err(|err| match err {
                GbError::Api { status, message } => GbError::Api { status, message: format!("Checking requested label {name:?} before edits: {message}. No {target} changes were applied; additions require an existing repository label.") },
                other => other,
            })?;
            if label.name != *name {
                return Err(GbError::Other(format!(
                    "{target} label lookup returned another name. No changes were applied."
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn verify(&self, labels: &[crate::models::label::Label]) -> Result<()> {
        let names: BTreeSet<_> = labels.iter().map(|label| label.name.clone()).collect();
        if !self.add.is_subset(&names) || !self.remove.is_disjoint(&names) {
            return Err(GbError::Other(format!("Stored {} labels do not confirm the requested additions/removals. Inspect the {} before retrying; changes may already be applied.", self.target, self.target)));
        }
        Ok(())
    }

    pub(crate) async fn apply(&self, ctx: &RepoContext, number: u64) -> Result<()> {
        let mut progress = crate::operation::Progress::default();
        self.plan(ctx, number, &mut progress)
            .await?
            .execute(ctx, number, &mut progress)
            .await
    }

    pub(crate) async fn plan(
        &self,
        ctx: &RepoContext,
        number: u64,
        progress: &mut crate::operation::Progress,
    ) -> Result<LabelPlan<'_>> {
        let current: BTreeSet<_> = ctx
            .client
            .list_issue_labels(&ctx.owner, &ctx.repo, number)
            .await?
            .into_iter()
            .map(|label| label.name.clone())
            .collect();
        let removals: Vec<_> = self
            .remove
            .iter()
            .filter(|name| current.contains(*name))
            .collect();
        let steps: Vec<_> = removals
            .iter()
            .map(|name| {
                progress.plan(
                    format!("label.remove:{name}"),
                    crate::operation::Route::Rest,
                )
            })
            .collect();
        let additions: Vec<_> = self.add.difference(&current).cloned().collect();
        let add_step = (!additions.is_empty())
            .then(|| progress.plan("label.add", crate::operation::Route::Rest));
        Ok(LabelPlan {
            changes: self,
            removals: removals.into_iter().zip(steps).collect(),
            additions,
            add_step,
        })
    }
}

pub(crate) struct LabelPlan<'a> {
    changes: &'a LabelChanges,
    removals: Vec<(&'a String, usize)>,
    additions: Vec<String>,
    add_step: Option<usize>,
}

impl LabelPlan<'_> {
    pub(crate) async fn execute(
        self,
        ctx: &RepoContext,
        number: u64,
        progress: &mut crate::operation::Progress,
    ) -> Result<()> {
        let Self {
            changes,
            removals,
            additions,
            add_step,
        } = self;
        let read_labels = || ctx.client.list_issue_labels(&ctx.owner, &ctx.repo, number);
        let last = removals.last().map(|(_, step)| *step);
        for (name, step) in removals {
            progress
                .run(
                    step,
                    ctx.client
                        .remove_issue_label(&ctx.owner, &ctx.repo, number, name),
                    |_| async {
                        let actual = read_labels().await?;
                        if actual.iter().any(|label| label.name == *name) {
                            return Err(GbError::Other(format!(
                                "Label {name:?} is still attached."
                            )));
                        }
                        if add_step.is_none() && last == Some(step) {
                            changes.verify(&actual)?;
                        }
                        Ok(())
                    },
                )
                .await?;
        }
        if let Some(step) = add_step {
            progress
                .run(
                    step,
                    ctx.client
                        .add_issue_labels(&ctx.owner, &ctx.repo, number, additions),
                    |_| async {
                        let actual = read_labels().await?;
                        changes.verify(&actual)?;
                        Ok(())
                    },
                )
                .await?;
        }
        Ok(())
    }
}

pub(crate) fn nonempty_label_names(values: Vec<String>) -> Vec<String> {
    // Surrounding whitespace is part of a label's identity; trimming could
    // select a different existing label for an addition or removal.
    values
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect()
}
