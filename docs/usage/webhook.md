# Repository webhooks

Use `-R OWNER/REPO` to select a repository. Listing and viewing require read access. Changing settings requires write access. Output includes the ID, destination host, event names and content type. The CLI omits the URL path, query, user credentials and signing secret from webhook results.

## Manage settings

```sh
gb webhook list --json
gb webhook view 12
gb webhook create --url-file destination.txt --event push,pull_request --secret-file signing-key.txt
gb webhook edit 12 --event issues,push --content-type form --secret-file signing-key.txt
gb webhook delete 12 --yes
```

Replace the example ID with one from the repository's list. Use a single line per input file. A final line ending is removed. Use `-` for stdin on one input only. Keep the files private. Creating a hook enables deliveries to that URL. The defaults are `push` and `json`.

Editing preserves the destination and any unspecified events and format. Specifying events replaces the entire event set. Supply the signing secret again with `--secret-file` or explicitly remove it with `--clear-secret` when changing settings. The CLI verifies visible settings after saving. Confirm signing at the receiver because a readback cannot verify the secret. If a write is unverified, inspect the current settings before retrying.

Deletion prompts for confirmation in a terminal. Use `--yes` only after verifying the selected repository and ID.

## Test delivery

```sh
gb webhook test --url-file destination.txt --secret-file signing-key.txt --web --yes --json
```

This owner-only Web operation sends a sample push containing repository and commit data to the supplied URL. Check the destination first. The test uses the supplied format and secret independently of any saved hook. It defaults to JSON and an empty secret. A successful response reports the destination host and HTTP status. A non-2xx receiver status fails the command. Check the receiving service's logs if delivery cannot be confirmed.

For an actual event, correlate its timestamp, repository and commit or issue with the receiver's logs. The verified GitBucket 4.44.0 routes do not expose historical delivery listing or replay.
