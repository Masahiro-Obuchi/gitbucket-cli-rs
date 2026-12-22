# GitBucket command patterns

The examples use POSIX shell syntax. Substitute the confirmed instance URL, repository, and profile. These examples assume an explicitly selected profile. If none was selected, omit `--profile "${profile:?}"` from the function and verify the effective profile before proceeding. For scripts, capture the exit status, stdout, and stderr separately.

## Verify the target

Check credential scope before the online probe. Use the same host, repository, profile, and credential environment for the operation and its readback.

```sh
gb_bin=$(command -v gb)
"${gb_bin:?}" --version
"${gb_bin:?}" --json-errors auth status --help

host='https://bucket.example/gitbucket'
repo='alice/project'
profile='work'

gb_target() {
    "${gb_bin:?}" -H "${host:?}" -R "${repo:?}" --profile "${profile:?}" --json-errors "$@"
}

gb_target auth status --json
gb_target issue view 7 --json --no-pager
gb_target pr view 42 --json --no-pager
```

Verify that `gb_bin` is an absolute path to the expected executable. Stop on failed checks. Run the examples in the same shell and keep these values fixed through readback. If the shell changes, restore the function and verify the target and actor again.

If the requested profile is unclear, `gb config list --json` can show saved defaults without printing credentials. It lists the full inventory. Report the entries relevant to the requested target.

For an issue change, read the issue and any referenced labels, assignees, or milestone first. A non-null `pull_request` field in the Issue API response identifies a PR. If the resource type is unclear, verify it before changing it. Once the requested effect is authorized, use the narrow operation. For example, `gb_target issue edit 7 --add-label triage` adds one existing label while leaving unrelated labels in place. The readback is `gb_target issue view 7 --json --no-pager` on the same target.

## Check a saved Web password

For a confirmed Web username and full instance URL, check the local store independently of the REST configuration.

```sh
web_user='alice'
gb_target auth web-status --user "$web_user" --json
```

Read `instance`, `user`, and `saved` on success. A successful `saved: false` means the entry is absent. A `credential_store_error` leaves its presence unknown. The check reports local storage and ignores `GB_PASSWORD`.

To resolve the Web username through REST, use the same instance, profile, and credential environment as the online status check. Check the returned `user` against the intended Web account. Use `GB_WEB_USER` for a different Web account only when the user has authorized it.

```sh
gb_target auth web-status --json
```

## Create a PR from a published branch

Verify the base repository and the published head selected by the user. An explicit `--head BRANCH` selects a published branch in the base repository. `--head OWNER:BRANCH` selects a published branch in the named owner's repository of the same name, which can be a fork. To use the current local branch, omit `--head` and let `gb` verify that the local commit matches the published ref. Omit `--base` to use the target repository's default branch. Keep any Git push within the authorized task.

Use `--detect-existing` if reusing an open PR with the same refs satisfies the request. After authorization, supply the actual title and Markdown body.

```sh
gb_target pr create \
  --head feature/report --title 'Add the report' \
  --body-file report.md --detect-existing --json
```

`--detect-existing` checks canonical head/base identity through complete pagination. It can return an existing PR with a different title or body, and the JSON object does not distinguish creation from reuse. Verify any requested fields and report the PR number and URL without assuming a new PR was created.

## Read a PR and its review conversation

```sh
gb_target pr comment list 42 \
  --kind all --json --no-pager
gb_target pr diff 42 --no-pager
```

| JSON source | `pr comment list` | `pr view --comments` | Successful coverage |
| --- | --- | --- | --- |
| Ordinary discussion | `comments` | `comment_details` | `discussion.status = complete` |
| Visible inline and whole-commit comments | `review_comments` | `review_comments` | `review.status = complete_for_scope` |

Use `gb_target pr comment list 42 --json-fields comment_coverage` for counts without bodies. Read `discussion.count` and `review.count` inside that object. For example, report “1 discussion comment and 5 visible reviews” even when both arrays contain ID 1. If discussion is empty and review is `unavailable`, report “0 discussion comments, reviews unknown” with the failure reason. For `not_requested`, say the source was skipped. On older versions count only successfully read arrays. Fetch full JSON if a needed array was omitted. The API field `comments` in PR view can contain a different number. Visible reviews can lack original Markdown, positions or historical records.

For a verified discussion target use `gb_target pr comment edit 42 --kind discussion --id 123 --body-file update.md --json` with the ordinary record's `id`. Check the PR, authenticated author and saved text. A review's `identity.id` belongs to a separate ID space.

Use `--json-fields` to select what the CLI prints. Nested paths keep their object structure, and missing fields are omitted. When selecting comment arrays, include `comment_coverage`. Use `--kind discussion` to fetch only discussion.

```sh
gb_target pr view 42 \
  --json-fields number,base.sha,head.sha --no-pager
gb_target pr comment list 42 \
  --kind discussion --json-fields comments,comment_coverage --no-pager
```

`pr diff` prints a raw patch against the saved base and head commits. It requires a local Git repository and may fetch and retain Git objects. A private HTTP(S) Git fetch with `GB_TOKEN` also needs the matching `GB_USER`. SSH uses the local Git credentials. Capture large patches directly to a file. `pr checkout` changes local workspace state and belongs to an authorized checkout task.

## Post an inline review comment

Use this only when the user wants an inline comment at an identifiable position. Use `gb_target pr fetch 42 --json` in the local clone to obtain and verify the saved base and head commits without checkout. A shallow clone can still lack intermediate history. Inspect the saved diff and select the path and old or new **file** line. Check the saved pair again before writing. If it changed, inspect the new comparison and confirm the intended position before submitting. For renames use the destination path. For deleted files use the original path and old side. If the saved comparison or position is unavailable, report that blocker.

Set `reviewed_base` and `reviewed_head` from `base_commit_id` and `head_commit_id` in that same fetch result and choose a distinct `request_id` for this submission. Set `receipt_path` to a new private filename for each submission. After authorization, use the verified Web credentials.

```sh
gb_target pr comment 42 \
  --file src/report.rs --line 18 --side new --base-commit "${reviewed_base:?}" --commit "${reviewed_head:?}" \
  --body-file review.md --request-id "${request_id:?}" --receipt-out "${receipt_path:?}" --web --json
```

Both saved commits are checked before submission. A GitBucket server without atomic change guards can still race with a push. The result includes the comment's qualified identity and verification status.

To edit or reply, use the ID from a current, visible inline record with `--kind inline`. An edit changes that record in every view where it appears. A reply adds a comment to the current position group without a stored parent ID. Ask before converting a requested inline comment into a general discussion comment.

## Reply or edit by ID

Choose one authorized operation. For an inline reply, check that the PR is open and unmerged. Use the same clone and credentials throughout.

```sh
gb_target pr comment reply --help
gb_target pr comment list 42 --kind all --json --no-pager
gb_target pr fetch 42 --json
```

Check review coverage. Select `inline_id` from `review_comments[].identity.id` with `identity.kind=inline`. Check that `position.outdated` is false, a file and line are present and `position.commit_id` matches the fetched `head_commit_id`. Set `reviewed_head` to that full ID. Stop if the comparison changed. A visible comment may have moved after a push. Inspect the saved diff if the displayed side or line cannot be verified.

Choose a distinct stable `request_id` for this reply and a new private `receipt_path`. Do not copy `--file`, `--line`, `--side` or `--base-commit` from the creation example. Keep the exact submitted body for readback.

```sh
gb_target pr comment reply 42 --kind inline --id "${inline_id:?}" \
  --commit "${reviewed_head:?}" --web --body-file reply.md \
  --request-id "${request_id:?}" --receipt-out "${receipt_path:?}" --json
```

For an edit to your own ordinary discussion comment, instead select `discussion_id` from `comments[].id` after checking discussion coverage and the REST author.

```sh
gb_target pr comment edit 42 --kind discussion --id "${discussion_id:?}" \
  --body-file update.md --json
```

If the edit result is unclear, read back that same ID, author and body. For a reply, a group mismatch can occur after a successful POST. Avoid reposting. Reconcile using the original reply body (`reply.md` in this example) and its matching receipt. Report unresolved outcomes without including credentials or private comment text.

## Reconcile an uncertain write

- **Issue or PR edit.** Read the same target again and compare the specific requested fields. For a partial result, identify each confirmed, failed, or unverified step before considering another mutation.
- **Ordinary comment.** Capture the existing comment IDs before posting when you need to reconcile an uncertain result. For readback, use `gb_target issue view NUMBER --comments --json --no-pager` (`comment_details`) or `gb_target pr comment list NUMBER --kind discussion --json --no-pager` (`comments`). Look for a new ID with the verified author and submitted body. An older match, ambiguous readback, or incomplete list leaves the outcome unresolved. Use `--edit-last` only when the intended target is the authenticated actor's latest ordinary comment.
- **Inline create or reply.** Use `gb_target pr comment reconcile 42 --receipt "${receipt_path:?}" --body-file "${original_body_file:?}" --json` for GET-only verification. Set `original_body_file` to the file used for that exact submission. Use the original target, trusted handoff receipt and original UTF-8 body. The receiving agent needs authorized REST access and an existing session for the same Web actor via `GB_WEB_COOKIE`. Never put credentials in the handoff. Without these inputs, inspect the conversation read-only and report uncertainty. Repeating create or reply can post again.
- **PR creation.** Use `gb_target pr list --state open --json --no-pager` on the same repository and compare the canonical head repository and both originally resolved branch refs. A failed or incomplete list cannot rule out a matching PR.

## PR labels and webhooks

Read `labels` from `gb_target pr view 42 --json`. An empty array means no labels. If the field is missing or null, check the issue-label endpoint before deciding which changes remain.

```sh
gb_target api --method GET "repos/${repo:?}/issues/42/labels"
```

If the read fails or is incomplete, report the labels as unknown. For an authorized change use `gb_target pr edit 42 --add-label reviewed --remove-label reviewing`. Check the resulting labels before retrying any failed step.

Use `gb_target webhook list --json` and `gb_target webhook view ID --json` to inspect sanitized settings. Creating or editing a hook changes configuration. A separate `gb_target webhook test --url-file destination.txt --web --yes` sends repository and commit data to the supplied URL. Verify the destination and obtain authorization covering that transmission. It cannot confirm a prior delivery.

## Read through the raw API

```sh
gb_target api --method GET "repos/${repo:?}"
```

Relative endpoints resolve under the instance's `/api/v3`. The raw command returns an endpoint's own JSON and pagination behavior. Prefer the dedicated collection commands for complete issue and PR lists. Sending `--input FILE` or `--input -` supplies JSON and defaults the method to POST. For an authorized mutation, use only the approved method, exact endpoint, and payload.
