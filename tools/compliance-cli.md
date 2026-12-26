# compliance-cli

`tools/compliance-cli` wraps the common `stellar contract invoke` operations for the
allowlist, denylist, jurisdiction, freeze, and pause admin flows.

Copy `tools/compliance-cli.env.example` to `compliance-cli.env` and fill in the
deployed contract IDs and local Stellar identity:

```env
ALLOWLIST_CONTRACT_ID=C...
DENYLIST_CONTRACT_ID=C...
JURISDICTION_CONTRACT_ID=C...
CIRCUIT_BREAKER_CONTRACT_ID=C...
STELLAR_NETWORK=testnet
STELLAR_SOURCE=my-testnet-key
STELLAR_ADMIN=G...
```

Examples:

```sh
node tools/compliance-cli allowlist add GUSER
node tools/compliance-cli allowlist remove GUSER
node tools/compliance-cli denylist add GUSER
node tools/compliance-cli jurisdiction set GUSER US
node tools/compliance-cli jurisdiction remove GUSER US
node tools/compliance-cli freeze freeze GUSER --contract allowlist
node tools/compliance-cli freeze unfreeze GUSER --contract allowlist
node tools/compliance-cli pause pause --contract denylist
node tools/compliance-cli pause unpause --contract jurisdiction
node tools/compliance-cli check-address GUSER
```

## Options

| Flag | Description |
| --- | --- |
| `--config <file>` | Select another environment or JSON config file. |
| `--dry-run` | Print the exact Stellar CLI command without submitting it. |
| `--json` | Emit machine-readable JSON instead of human-readable text. Supported on all read commands (`allowlist list`, `allowlist is-allowed`, `denylist list`, `denylist is-denied`, `jurisdiction list`, `jurisdiction get`, `freeze status`, `pause status`). |

## JSON output

When `--json` is passed, the CLI writes a single JSON object to stdout and nothing
else, so the output can be piped directly into tools such as `jq`. Diagnostics and
progress messages are written to stderr.

### Success

```json
{
  "ok": true,
  "command": "allowlist list",
  "network": "testnet",
  "contract": "C...",
  "data": ["GUSER1", "GUSER2"]
}
```

| Field | Type | Description |
| --- | --- | --- |
| `ok` | boolean | Always `true` for a successful invocation. |
| `command` | string | The subcommand that was executed, e.g. `allowlist list`. |
| `network` | string | Value of `STELLAR_NETWORK` used for the call. |
| `contract` | string | Contract ID the call targeted. |
| `data` | any | Command-specific result: an array for list commands, a boolean for `is-allowed`/`is-denied`, a string or object for `get`/`status`. |

### Dry run

With `--dry-run --json`, no transaction is submitted and the object describes the
command that would have run:

```json
{
  "ok": true,
  "dryRun": true,
  "command": "allowlist add",
  "network": "testnet",
  "contract": "C...",
  "args": ["GUSER"],
  "stellarCommand": "stellar contract invoke --id C... --network testnet --source my-testnet-key -- add --account GUSER"
}
```

| Field | Type | Description |
| --- | --- | --- |
| `ok` | boolean | `true` when the command was assembled successfully. |
| `dryRun` | boolean | Always `true` when `--dry-run` is set. |
| `command` | string | The subcommand that would have been executed. |
| `network` | string | Value of `STELLAR_NETWORK`. |
| `contract` | string | Contract ID the call would target. |
| `args` | array | Positional arguments passed to the subcommand. |
| `stellarCommand` | string | The exact `stellar contract invoke` command line. |

### Error

On failure the CLI exits with a non-zero status and still writes a single JSON
object to stdout:

```json
{
  "ok": false,
  "command": "allowlist add",
  "error": {
    "code": "MISSING_CONFIG",
    "message": "ALLOWLIST_CONTRACT_ID is not set"
  }
}
```

| Field | Type | Description |
| --- | --- | --- |
| `ok` | boolean | Always `false` on error. |
| `command` | string | The subcommand that failed. |
| `error.code` | string | Stable machine-readable error code, e.g. `MISSING_CONFIG`, `INVALID_ARGUMENT`, `STELLAR_CLI_FAILED`. |
| `error.message` | string | Human-readable description of the failure. |

## Scripting with `jq`

```sh
# List allowlisted accounts, one per line
node tools/compliance-cli allowlist list --json | jq -r '.data[]'

# Check whether an account is allowed and branch on the result
if node tools/compliance-cli allowlist is-allowed GUSER --json | jq -e '.data == true' > /dev/null; then
  echo "allowed"
else
  echo "not allowed"
fi

# Inspect the command that a dry run would submit
node tools/compliance-cli freeze freeze GUSER --contract allowlist --dry-run --json \
  | jq -r '.stellarCommand'

# Surface errors from a script
node tools/compliance-cli denylist list --json \
  | jq -e 'if .ok then .data else error(.error.message) end'
