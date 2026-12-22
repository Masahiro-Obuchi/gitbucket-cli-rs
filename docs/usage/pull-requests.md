# Pull requests

Use `gb pr --help` and `gb pr <command> --help` for the options supported by the installed binary. See [repository selection](commands.md#repository-selection) for `-R`, profiles, and Git remote discovery.

## List and view

```sh
gb pr list --state open
gb pr list --state all --json --no-pager
gb pr view 42 --json-fields number,title,state,head.sha
gb pr view 42 --comments
gb pr view 42 --web
```

Lists accept `open`, `closed`, or `all`. JSON lists fetch canonical details for each PR so the result identifies fork heads correctly. Numbered commands such as ordinary view, edit, and discussion require a detail object and check the returned PR number. Use `--json-fields` to select fields from the JSON output. See [pagination](../reference/automation.md#collection-pagination) and [field selection](../reference/automation.md#field-selection).

## Create

```sh
# From the local feature/report branch
git push -u origin feature/report
gb pr create --title 'Add a report' --body-file report.md
gb pr create --head alice:feature/report --base main --title 'Add a report' --detect-existing
```

The target repository's default branch is used when `--base` is omitted. An inferred head requires a published branch matching the current local commit. An explicit `--head BRANCH` or `--head OWNER:BRANCH` selects published content. `--head-owner` supplies the fork owner separately. The optional `--detect-existing` flag checks canonical open PRs for the same head and base. See [PR creation input and checks](input-and-display.md#pr-creation) and [existing PR detection](../reference/automation.md#canonical-pr-identity).

## Edit, close, and reopen

```sh
gb pr edit 42 --title 'Update the report' --body-file report.md
gb pr edit 42 --add-label reviewed --remove-label reviewing
gb pr edit 42 --add-assignee alice --web
gb pr close 42
gb pr reopen 42
```

Title, body, and state use the PR REST endpoint. Label changes use REST and preserve unrelated labels. Assignee changes require explicit `--web` and verified Web authentication. Combined edits apply title and body first, then labels, then assignees. If a step fails, inspect the PR before retrying. Earlier changes can remain in place. See [Web operation routes](../reference/gitbucket-compatibility.md#web-operations).

Create missing [labels](commands.md#label-commands) before adding them. An unknown addition or an empty label name stops the entire edit. Omit the flag when no labels are needed. Empty entries in comma-separated lists are also rejected. Adding an attached label or removing an unattached or nonexistent label succeeds without changing that label. Other requested edits still run. If both flags name the same label, addition wins.

Each removal has its own progress entry. All additions share one POST and one `label.add` entry. If that step fails or is unverified, read the current labels with `gb api repos/OWNER/REPO/issues/42/labels` and retry only the missing changes.

## Discussion and review comments

```sh
gb pr comment 42 --body 'Please clarify the inputs.'
gb pr comment 42 --edit-last --editor
gb pr comment list 42 --kind all --json
gb pr comment list 42 --kind discussion --json-fields comments,comment_coverage
gb pr comment list 42 --json-fields comment_coverage
gb pr comment list 42 --json-fields comment_coverage.discussion.count,comment_coverage.review.count
gb pr comment edit 42 --kind discussion --id 123 --body-file update.md --json
gb pr view 42 --comments --kind review
```

In list JSON, read both `comments` (discussion only) and `review_comments` (visible reviews). In view JSON, discussion appears in `comment_details`. Check `comment_coverage.discussion.count` and `comment_coverage.review.count` even on exit 0. A null count means the source was unavailable or excluded. Use its `status` and `reason` to tell which.

To edit a specific discussion comment, use its ID from the discussion list. The CLI checks that the comment belongs to this PR and to the authenticated API user, then verifies the saved body. Omit `--web` and commit options. An inline comment with the same ID is a separate record.

Comment lists and PR views with `--comments` show ordinary discussion and visible inline and commit comments by default. Use `--kind discussion` or `--kind review` to select one source. `--edit-last` selects the authenticated user's latest ordinary comment. See [review output and coverage](../reference/review-comments.md) and [inline create, edit, reply, and delete](../reference/review-writes.md).

### Reply to an inline comment

In a local clone, choose the ID of a visible, current `inline` record from `review_comments[].identity.id`. Confirm the PR is open and unmerged. Use a new private receipt filename and a stable request ID for each intended reply.

```sh
gb pr comment reply 42 --kind inline --id 123 --web --body-file reply.md \
  --request-id review-42-reply-123 --receipt-out reply-123.json --json
```

The ID selects the record. File and line arguments are for new comments. GitBucket can display a position after a push that no longer matches the saved diff. An old-side line is valid for deletions. Inspect the PR if the position is rejected. A reply is grouped by position, so verification can also fail after posting. [Check the original submission](../reference/review-writes.md#verify-a-handoff-without-posting) before retrying.

## Review without switching branches

Run these commands in a local clone with `jq` installed. Keep both IDs from the same fetch.

```sh
snapshot=$(gb pr fetch 42 --json) &&
BASE_SHA=$(printf '%s' "$snapshot" | jq -er '.base_commit_id') &&
HEAD_SHA=$(printf '%s' "$snapshot" | jq -er '.head_commit_id') &&
git --no-replace-objects diff "$BASE_SHA" "$HEAD_SHA"
```

After reviewing the diff, replace the example path and line with a changed line on the new side and write your comment in `review.md`.

```sh
gb pr comment 42 --file src/lib.rs --line 18 --side new \
  --base-commit "${BASE_SHA:?}" --commit "${HEAD_SHA:?}" --body-file review.md --web --json
```

If either saved commit has changed before submission, review the new comparison before posting. See [inline verification and retries](../reference/review-writes.md). Use [a handoff receipt](../reference/review-writes.md#verify-a-handoff-without-posting) to verify a previous submission from another environment.

## Check out and diff

```sh
gb pr checkout 42
gb pr diff 42 --no-pager
```

Both commands use the PR's saved commit IDs. Checkout requires a clean index and worktree and protects existing branches. Diff uses the saved commits independently of local edits. See [saved commits and fetch behavior](../reference/pull-request-snapshots.md).

## Merge

```sh
gb pr merge 42 --match-head-commit 0123456789abcdef0123456789abcdef01234567
```

Replace the example SHA with the full commit ID you reviewed. GitBucket 4.44.0 permits client-side head checks and readback. The merge is still subject to a race on the server. See [merge checks and review decisions](../reference/merge.md).
