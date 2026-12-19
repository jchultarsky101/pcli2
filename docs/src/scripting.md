# Scripting and Automation

PCLI2 is designed to work well in shell scripts, cron jobs, and CI/CD
pipelines. This page collects the features that matter when no human is
watching the terminal.

## Table of Contents

- [Machine-Friendly Output](#machine-friendly-output)
- [Skipping Prompts](#skipping-prompts)
- [Dry Run Mode](#dry-run-mode)
- [Exit Codes](#exit-codes)
- [Verbosity Control](#verbosity-control)
- [Automatic Retries](#automatic-retries)
- [Update Notifications](#update-notifications)
- [CI/CD Example](#cicd-example)

## Machine-Friendly Output

Colors, spinners, and progress bars are shown only when the output is a
terminal. When you pipe or redirect output, you get clean text
automatically:

```bash
# Clean JSON, no ANSI escape codes
pcli2 asset list --folder-path "/Home/Models/" --format json | jq '.[].name'

# CSV with headers for spreadsheets
pcli2 asset list --folder-path "/Home/Models/" --format csv --headers > assets.csv
```

To disable colors explicitly, use the `--no-color` flag or set the
`NO_COLOR` (or `PCLI2_NO_COLOR`) environment variable.

The same rules apply to diagnostics on stderr: warnings and `--verbose`
logs captured with `2> warnings.log` are plain text with no ANSI escape
codes, so they can be grepped and parsed directly.

### Tables and Columns

In a terminal, a command that can print CSV shows a table when you do not ask
for a format; the moment its output goes to a pipe or a file it is JSON, exactly
as before. Ask for either explicitly with `--format table` or `--format json`.

`--columns` keeps only the named CSV or table columns, in the order given
(matched by header name, in any letter case). An unknown name is an error
(exit 64) that lists the available columns:

```bash
pcli2 asset list --folder-path /Home/Parts --format csv --columns path,uuid
pcli2 asset list --folder-path /Home/Parts --format table --columns name,state
```

### Pipelines: grep, jq and NuShell

Chain commands with other tools. In JSON output, metadata values are strings
(`"Weight": "12.5"`); convert them before comparing numbers.

```bash
# Filter assets with grep
pcli2 asset list --folder-path "/Home/Models/" --format csv | grep "bearing"

# Process with jq: paths of files over 10 kB
pcli2 asset list --folder-path "/Home/Models/" --format json | jq -r '.[] | select((.file_size // 0) > 10000) | .path'

# jq on metadata: assets weighing 5 or more
pcli2 asset list --folder-path "/Home/Models/" --metadata --format json | jq -r '.[] | select((.metadata.Weight // "0" | tonumber) >= 5) | .path'

# Count results
pcli2 asset list --folder-path "/Home/Models/" --format csv | wc -l

# NuShell: assets weighing between 5 and 50
pcli2 asset list --folder-path "/Home/MyFolder" --metadata --format json | nu --stdin -c 'from json | where {|a| ($a.metadata.Weight? | default "0" | into float) >= 5.0 and ($a.metadata.Weight? | default "0" | into float) <= 50.0 } | select name path'

# NuShell: count and average weight per material
pcli2 asset list --folder-path "/Home/Inventory" --metadata --format json | nu --stdin -c 'from json | where {|a| $a.metadata.Material? != null } | insert material {|a| $a.metadata.Material } | insert weight {|a| $a.metadata.Weight? | default "0" | into float } | group-by material --to-table | each {|g| {material: $g.material, count: ($g.items | length), avg_weight: ($g.items.weight | math avg)} }'
```

### Safe CSV for Spreadsheets

A CSV cell that starts with `=`, `+`, `-` or `@` is evaluated as a formula by
Excel, LibreOffice and Google Sheets when the file is opened, and asset names
and metadata values come from whoever uploaded them. With `--safe-csv` (or
`PCLI2_SAFE_CSV=1`) such cells are written with a leading single quote, which
spreadsheets show as plain text. Values that are numbers, such as `-5`, are
left alone. The default is off because the quote is visible to every other
consumer of the file.

```bash
pcli2 asset list --folder-path "/Home/Parts" --format csv --headers --safe-csv > parts.csv
```

Excel workbooks written with `--format xls` are not affected: their cells are
stored as strings and are never evaluated.

### Machine-Readable Errors

With `--error-format json` (or `PCLI2_ERROR_FORMAT=json`) everything pcli2
writes to stderr is one JSON object per line: errors, their hints, warnings,
`--verbose` log lines and the `--stats` summary. The last object of a failed
run carries the exit code and its class:

```bash
$ pcli2 --error-format json asset delete --path /Home/Parts/nope.stl
{"level":"ERROR","code":67,"kind":"not_found","message":"API error: Path not found: /Home/Parts/nope.stl"}
$ echo $?
67
```

| Field | Meaning |
|-------|---------|
| `level` | `ERROR`, `WARN`, `INFO` or `DEBUG`, matching the log lines |
| `code` | The process exit code, on the final error object |
| `kind` | The failure class: `usage`, `data`, `no_input`, `not_found`, `unavailable`, `temp_fail`, `software`, `os`, `config`, `auth`, `network`, `api` |
| `message` | The same text the human-readable error would show |
| `hint` | What to do about it, when pcli2 knows |
| `http_status` | The HTTP status behind an API error, when there is one |
| `steps` | Remediation steps, on errors that list them |

Progress bars and the upload/download statistics reports are not JSON; leave
`--progress` off in scripts that parse stderr.

```bash
# Read the exit code and message of a failed run
if ! out=$(pcli2 --error-format json asset list --folder-path "/Nope" 2>&1 >/dev/null); then
  echo "$out" | tail -n 1 | jq -r '"\(.kind): \(.message)"'
fi
```

## Skipping Prompts

Destructive commands ask for confirmation when run interactively. In
scripts, pass `--yes`:

```bash
pcli2 folder delete --folder-path "/Home/Scratch/" --force --yes
pcli2 cache clear --yes
```

A prompt that cannot be shown is refused rather than answered for you: when
stdin is not a terminal, or `--no-input` (or `PCLI2_NO_INPUT=1`) is set, a
command that would have to ask exits 64 and says which flag to pass instead.
Without `--name`, `env use` requires a prompt even for one environment.
`tenant use` saves a sole enabled tenant without prompting. With multiple
tenants, pass `--name` in scripts. Set `PCLI2_NO_INPUT=1` in CI so a forgotten
`--yes` fails fast rather than hanging on a prompt.

For a non-interactive login, put the credentials in `PCLI2_CLIENT_ID` and
`PCLI2_CLIENT_SECRET` (your CI system's secret store is the right source).
`--client-id` and `--client-secret` work too, but a secret on the command line
ends up in shell history and in process listings:

```bash
export PCLI2_CLIENT_ID="$PHYSNA_CLIENT_ID"
export PCLI2_CLIENT_SECRET="$PHYSNA_CLIENT_SECRET"
pcli2 auth login
```

## Choosing the Tenant and Environment per Command

`--tenant` (or `PCLI2_TENANT`) and `--env` (or `PCLI2_ENV`) apply to one
command and change nothing on disk, unlike `pcli2 tenant use` and
`pcli2 env use`. Scripts that run side by side against different tenants or
environments should use them instead of switching the saved defaults:

```bash
PCLI2_ENV=staging pcli2 asset list --folder-path /Home/Parts --format csv
pcli2 --env production asset list --folder-path /Home/Parts --tenant acme --format csv
```

## Calling Any API Endpoint

`pcli2 api` sends a request to any endpoint of the Physna API, including the
ones no pcli2 command covers yet, with pcli2's login, token renewal, retries and
tenant. `{tenantId}` in the path is replaced with the active tenant (or the one
named with `--tenant`):

```bash
# The first page of the active tenant's folders
pcli2 api /tenants/{tenantId}/folders

# Every page, merged into one list
pcli2 api /tenants/{tenantId}/folders --paginate

# A POST: -F adds a JSON field (read as JSON when it parses), -f a string field
pcli2 api /tenants/{tenantId}/assets/existing-paths -F paths='["/Home/a.stl"]'

# A body from a file (or - for standard input), with an explicit method
pcli2 api /tenants/{tenantId}/reports/duplication -X POST --input request.json
```

The response body is printed as it came (pretty-printed in a terminal). A
non-2xx answer is an error with the server's message and the usual exit code.

## Dry Run Mode

Preview destructive or bulk operations without changing anything on the
server. Supported by `asset delete`, `folder delete`, `report delete`,
`tenant metadata delete`, `tenant metadata rename`, `asset create`,
`asset create-batch`, `folder upload`, `asset metadata inference`, `asset move` and
`asset resolve-dependency`:

```bash
# Save proposed metadata writes without registering fields or updating assets
pcli2 --no-input asset metadata inference --path /Home/Parts/Reference.stl \
  --name Material,Cost --threshold 90 --exclusive --dry-run --format json > preview.json

# List exactly which files a batch upload would send, and where
pcli2 asset create-batch --input "build/*.stl" --folder-path "/Home/CI Builds/" --dry-run

# Confirm what a forced folder delete would remove
pcli2 folder delete --folder-path "/Home/Old Projects/" --force --dry-run
```

## Exit Codes

PCLI2 uses distinct exit codes (the 64-78 range is modelled on BSD
`sysexits.h`) so scripts can react to specific failure classes:

| Code | Meaning |
|------|---------|
| 0 | Success |
| 64 | Command line usage error |
| 65 | Data format error |
| 66 | Cannot open input file |
| 67 | Resource not found |
| 68 | Service unavailable |
| 69 | Temporary failure |
| 70 | Internal software error |
| 71 | Operating system error |
| 78 | Configuration error |
| 100 | Authentication error |
| 101 | Network communication error |
| 102 | Remote API error |

A usage error rejected by the argument parser also exits 64. Batch commands that
finished with some items failed, and folder matches whose report would be
incomplete, exit 69, as does a request the server kept rejecting with 429 (rate
limited) or a 5xx after every retry: try again later. A closed output pipe
(`pcli2 ... | head`) is not an error and exits 0. `asset diagnose` exits 68 on a deployment without failure
log search (`pcli2 doctor` shows that up front on its `diagnostics` line); a
`not-found` answer is printed and exits 0, since it is an answer.

```bash
pcli2 asset get --path "/Home/Models/part.stl" --format json
case $? in
  0)   echo "found" ;;
  100) pcli2 auth login ;;
  101) echo "network problem, try again later" ;;
  *)   echo "failed" ;;
esac
```

## Verbosity Control

The global `--quiet` flag limits diagnostics to errors; `--verbose` (`-v`)
enables debug-level logging. Both work on every command and take
precedence over the `PCLI2_LOG_LEVEL` and `RUST_LOG` environment
variables:

```bash
pcli2 --quiet asset create-batch --input "build/*.stl" --folder-path "/Home/CI Builds/"
PCLI2_LOG_LEVEL=trace pcli2 folder list
```

## Automatic Retries

Transient failures (network timeouts, connection errors, and HTTP
408/429/502/503/504 responses) are retried automatically with exponential
backoff, honoring the server's `Retry-After` header. The default is 2
retries; tune it with `PCLI2_MAX_RETRIES` (0 disables retries):

```bash
PCLI2_MAX_RETRIES=5 pcli2 folder download --folder-path "/Home/Models/" --output ./downloads
```

The request timeout defaults to 30 minutes (large model files take that
long to transfer). Lower it with `PCLI2_TIMEOUT` (seconds) if you prefer
fast failures over patience:

```bash
PCLI2_TIMEOUT=120 pcli2 asset list --folder-path "/Home/Models/"
```

Note that timeouts abort-and-retry only read requests (GETs); a timed-out
write is never retried automatically because the server may have already
processed it.

## Resuming Interrupted Runs

Long runs in a script should be written so that a retry does not redo finished
work:

```bash
# Downloads skip files already on disk
pcli2 folder download --folder-path "/Home/Parts" --output ./parts --resume

# Uploads skip files whose name is already in the folder
pcli2 asset create-batch --input "parts/*.stl" --folder-path "/Home/Parts" --skip-existing

# Folder matches record each completed search; the same command continues the run
pcli2 folder geometric-match --folder-path "/Home/Parts" --recursive \
  --checkpoint parts.jsonl --format csv --headers > parts.csv
```

The checkpoint file is removed when the report is written, so a loop that
retries until the command exits 0 needs no cleanup of its own.

## Request Statistics

Add `--stats` to any command to get one line on stderr at exit with the number
of API requests made, how many were retried, how many token renewals happened,
and the elapsed time. It is the quickest way to see whether a batch is doing
more work than it should:

```bash
pcli2 --stats asset metadata create-batch --input metadata.csv
# 📊 5,102 API request(s), 2 retried, 1 token renewal(s) in 3m41s
```

## Checking the Setup

`pcli2 doctor` prints the local state in one screen (binary and PATH,
configuration, environment, credentials, token expiry, tenant, caches, API and
auth-server reachability, whether failure diagnostics are available for
`asset diagnose`, update state) and exits non-zero when something is
wrong: 78 for a local problem, 68 when a server cannot be reached.
`--format json` makes it machine-readable.

## Update Notifications

In interactive terminal sessions, PCLI2 prints a one-line hint on stderr
when a newer release is available (checked at most once per day). The
check never runs in CI (detected via the `CI` environment variable) or
when output is redirected. To opt out entirely:

```bash
export PCLI2_NO_UPDATE_CHECK=1
```

## CI/CD Example

A GitHub Actions job that uploads build artifacts to Physna:

```yaml
jobs:
  upload-models:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Install pcli2
        run: curl --proto '=https' --tlsv1.2 -LsSf https://github.com/jchultarsky101/pcli2/releases/latest/download/pcli2-installer.sh | sh
      - name: Authenticate
        run: pcli2 auth login
        env:
          PCLI2_CLIENT_ID: ${{ secrets.PHYSNA_CLIENT_ID }}
          PCLI2_CLIENT_SECRET: ${{ secrets.PHYSNA_CLIENT_SECRET }}
      - name: Upload models
        run: |
          pcli2 tenant use --name my-tenant
          pcli2 asset create-batch --input "build/*.stl" \
            --folder-path "/Home/CI Builds/" --quiet --format json
```
