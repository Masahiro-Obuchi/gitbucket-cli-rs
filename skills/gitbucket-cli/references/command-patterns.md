# GitBucket command patterns

The examples use POSIX shell syntax. Substitute the confirmed instance URL, repository, and profile. Use `--profile` when the user selected a profile. For scripts, capture the exit status, stdout, and stderr separately.

## Verify the target

Check credential scope before the online probe. Use the same host, repository, profile, and credential environment for the operation and its readback.

```sh
host='https://bucket.example/gitbucket'
repo='alice/project'
profile='work'

gb -H "$host" --profile "$profile" --json-errors auth status --json
gb -H "$host" -R "$repo" --profile "$profile" --json-errors issue view 7 --json --no-pager
gb -H "$host" -R "$repo" --profile "$profile" --json-errors pr view 42 --json --no-pager
```

If the requested profile is unclear, `gb config list --json` can show saved defaults without printing credentials. It lists the full inventory. Report the entries relevant to the requested target.

For an issue change, read the issue and any referenced labels, assignees, or milestone first. A non-null `pull_request` field in the Issue API response identifies a PR. If the resource type is unclear, verify it before changing it. Once the requested effect is authorized, use the narrow operation. For example, `issue edit 7 --add-label triage` adds one existing label while leaving unrelated labels in place. The readback is `issue view 7 --json --no-pager` on the same target.

## Check a saved Web password

For a confirmed Web username and full instance URL, check the local store independently of the REST configuration.

```sh
web_user='alice'
gb -H "$host" --json-errors auth web-status --user "$web_user" --json
```

Read `instance`, `user`, and `saved` on success. A successful `saved: false` means the entry is absent. A `credential_store_error` leaves its presence unknown. The check reports local storage and ignores `GB_PASSWORD`.

To resolve the Web username through REST, use the same instance, profile, and credential environment as the online status check. Check the returned `user` against the intended Web account. Use `GB_WEB_USER` for a different Web account only when the user has authorized it.

```sh
gb -H "$host" --profile "$profile" --json-errors auth web-status --json
```

## Create a PR from a published branch

Verify the base repository and the published head selected by the user. An explicit `--head BRANCH` selects a published branch in the base repository. `--head OWNER:BRANCH` selects a published branch in the named owner's repository of the same name, which can be a fork. To use the current local branch, omit `--head` and let `gb` verify that the local commit matches the published ref. Omit `--base` to use the target repository's default branch. Keep any Git push within the authorized task.

Use `--detect-existing` if reusing an open PR with the same refs satisfies the request. After authorization, supply the actual title and Markdown body.

```sh
gb -H "$host" -R "$repo" --profile "$profile" --json-errors pr create \
  --head feature/report --title 'Add the report' \
  --body-file report.md --detect-existing --json
```

`--detect-existing` checks canonical head/base identity through complete pagination. It can return an existing PR with a different title or body, and the JSON object does not distinguish creation from reuse. Verify any requested fields and report the PR number and URL without assuming a new PR was created.

## Read a PR and its review conversation

```sh
gb -H "$host" -R "$repo" --profile "$profile" --json-errors pr comment list 42 \
  --kind all --json --no-pager
gb -H "$host" -R "$repo" --profile "$profile" --json-errors pr diff 42 --no-pager
```

| JSON source | `pr comment list` | `pr view --comments` | Successful coverage |
| --- | --- | --- | --- |
| Ordinary discussion | `comments` | `comment_details` | `discussion.status = complete` |
| Visible inline and whole-commit comments | `review_comments` | `review_comments` | `review.status = complete_for_scope` |

Use `gb pr comment list 42 --json-fields comment_coverage` for counts without bodies. Read `discussion.count` and `review.count` inside that object. For example, report “1 discussion comment and 5 visible reviews” even when both arrays contain ID 1. If discussion is empty and review is `unavailable`, report “0 discussion comments, reviews unknown” with the failure reason. For `not_requested`, say the source was skipped. On older versions count only successfully read arrays. Fetch full JSON if a needed array was omitted. The API field `comments` in PR view can contain a different number. Visible reviews can lack original Markdown, positions or historical records.

For a verified discussion target use `gb pr comment edit 42 --kind discussion --id 123 --body-file update.md --json` with the ordinary record's `id`. Check the PR, authenticated author and saved text. A review's `identity.id` belongs to a separate ID space.

Use `--json-fields` to select what the CLI prints. Nested paths keep their object structure, and missing fields are omitted. When selecting comment arrays, include `comment_coverage`. Use `--kind discussion` to fetch only discussion.

```sh
gb -H "$host" -R "$repo" --profile "$profile" --json-errors pr view 42 \
  --json-fields number,base.sha,head.sha --no-pager
gb -H "$host" -R "$repo" --profile "$profile" --json-errors pr comment list 42 \
  --kind discussion --json-fields comments,comment_coverage --no-pager
```

`pr diff` prints a raw patch against the saved base and head commits. It requires a local Git repository and may fetch and retain Git objects. A private HTTP(S) Git fetch with `GB_TOKEN` also needs the matching `GB_USER`. SSH uses the local Git credentials. Capture large patches directly to a file. `pr checkout` changes local workspace state and belongs to an authorized checkout task.

## Post an inline review comment

Use this only when the user wants an inline comment at an identifiable position. Use `gb pr fetch 42 --json` in the local clone to fetch history without checkout. Inspect the saved diff and select the path and old or new **file** line. Check the saved pair again before writing. If it changed, inspect the new comparison and confirm the intended position before submitting. For renames use the destination path. For deleted files use the original path and old side. If the saved comparison or position is unavailable, report that blocker.

Set `reviewed_base` and `reviewed_head` from `base_commit_id` and `head_commit_id` in that same fetch result and choose a distinct `request_id` for this submission. After authorization, use the verified Web credentials.

```sh
gb -H "$host" -R "$repo" --profile "$profile" --json-errors pr comment 42 \
  --file src/report.rs --line 18 --side new --base-commit "${reviewed_base:?}" --commit "${reviewed_head:?}" \
  --body-file review.md --request-id "$request_id" --receipt-out review-42.json --web --json
```

Choose a new private receipt filename before posting. Both saved commits are checked before submission. A GitBucket server without atomic change guards can still race with a push. The result includes the comment's qualified identity and verification status.

To edit or reply, use the ID from a current, visible inline record with `--kind inline`. An edit changes that record in every view where it appears. A reply adds a comment to the current position group without a stored parent ID. Ask before converting a requested inline comment into a general discussion comment.

## Reconcile an uncertain write

- **Issue or PR edit.** Read the same target again and compare the specific requested fields. For a partial result, identify each confirmed, failed, or unverified step before considering another mutation.
- **Ordinary comment.** Capture the existing comment IDs before posting when you need to reconcile an uncertain result. For readback, use `issue view NUMBER --comments --json --no-pager` (`comment_details`) or `pr comment list NUMBER --kind discussion --json --no-pager` (`comments`). Look for a new ID with the verified author and submitted body. An older match, ambiguous readback, or incomplete list leaves the outcome unresolved. Use `--edit-last` only when the intended target is the authenticated actor's latest ordinary comment.
- **Inline create or reply.** Use `gb pr comment reconcile 42 --receipt review-42.json --body-file review.md --json` for GET-only verification. Use the original target, trusted handoff receipt and original UTF-8 body. The receiving agent needs authorized REST access and an existing session for the same Web actor via `GB_WEB_COOKIE`. Never put credentials in the handoff. Without these inputs, inspect the conversation read-only and report uncertainty. Repeating create or reply can post again.
- **PR creation.** Use `pr list --state open --json --no-pager` on the same repository and compare the canonical head repository and both originally resolved branch refs. A failed or incomplete list cannot rule out a matching PR.

## PR labels and webhooks

Read current PR labels with `gb pr view 42 --json`. For an authorized change use `gb pr edit 42 --add-label reviewed --remove-label reviewing`. Check the resulting labels before retrying any failed step.

Use `gb webhook list --json` and `gb webhook view ID --json` to inspect sanitized settings. Creating or editing a hook changes configuration. A separate `gb webhook test --url-file destination.txt --web --yes` sends repository and commit data to the supplied URL. Verify the destination and obtain authorization covering that transmission. It cannot confirm a prior delivery.

## Read through the raw API

```sh
gb -H "$host" --profile "$profile" --json-errors api --method GET "repos/$repo"
```

Relative endpoints resolve under the instance's `/api/v3`. The raw command returns an endpoint's own JSON and pagination behavior. Prefer the dedicated collection commands for complete issue and PR lists. Sending `--input FILE` or `--input -` supplies JSON and defaults the method to POST. For an authorized mutation, use only the approved method, exact endpoint, and payload.
