# PCLI2 · Physna CLI

Search 3D models by shape, compare parts across folders, and export matches to Excel.
PCLI2 connects to the Physna public API from your terminal, so you can run the same
search interactively or automate it with JSON and CSV.

[Download](https://github.com/jchultarsky101/pcli2/releases/latest) ·
[User guide](https://jchultarsky101.github.io/pcli2/book/) ·
[Command reference](https://jchultarsky101.github.io/pcli2/book/commands.html) ·
[Changelog](https://github.com/jchultarsky101/pcli2/blob/main/CHANGELOG.md)

## New in 3.1.0

- Inspect a model’s file size, part counts and geometry with `pcli2 asset get --path "/Parts/bracket.stl" --details`.
- Assign new uploads to a collection with `--collection-id` or `--collection-key` on `asset create` and `asset create-batch`.
- Compare two or more folders with [cross-folder duplication reports](https://jchultarsky101.github.io/pcli2/book/reports.html#creating-a-duplication-report).
- Check invitation status with `pcli2 user list --columns email,sign_up_status,invitation_bounced`.

## Install

Choose an installer for **macOS, Linux, or Windows** from the
[latest release](https://github.com/jchultarsky101/pcli2/releases/latest),
or run the command for your platform.

**macOS and Linux**

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/jchultarsky101/pcli2/releases/latest/download/pcli2-installer.sh | sh
```

**Windows PowerShell**

```powershell
irm https://github.com/jchultarsky101/pcli2/releases/latest/download/pcli2-installer.ps1 | iex
```

Open a new terminal and run `pcli2 --version` to verify the installation.
The [installation guide](https://jchultarsky101.github.io/pcli2/book/installation.html)
also covers Homebrew, Docker, building from source, and upgrades.

## Connect to Physna

**Choose the environment before signing in.** For the default Physna service, skip this step.
If your organization uses a [named environment](https://jchultarsky101.github.io/pcli2/book/quickstart.html#multi-environment-configuration),
run `pcli2 env use --name staging` with its configured name. Adding an environment
does not activate it, even if it is the only one.

You need a Physna service account with access to a tenant. Have your
[client ID and secret](https://jchultarsky101.github.io/pcli2/book/quickstart.html#getting-api-credentials)
ready. Enter them at the prompts, then list the tenants you can access.

```sh
pcli2 auth login
pcli2 tenant list
```

**One enabled tenant?** PCLI2 selects it automatically. Skip to the folder list.

**Multiple tenants?** Save a default using a short name from the list, or pass
`--tenant` to a single command.

```sh
pcli2 tenant use --name demo
```

Check which tenant PCLI2 will use and explore its folders.

```sh
pcli2 tenant get
pcli2 folder list --format tree
```

> **Credential storage**
>
> Default builds store the client secret and access token in plain text in
> `dev_credentials.json`. Run `pcli2 config get path` to locate the configuration.
> `pcli2 auth logout` removes only the token. See the
> [security guide](https://jchultarsky101.github.io/pcli2/book/security.html)
> before using a shared machine.

## Find similar parts

Physna folder and asset names are **case-sensitive** on every platform.
Choose a folder from the tree and replace `/Parts` below with its path.
List the assets, then use the path of an existing model as your reference.

```sh
pcli2 asset list --folder-path "/Parts"
pcli2 asset geometric-match --path "/Parts/bracket.stl" --threshold 95
```

To review matches for the whole folder, save the results to an Excel workbook.

```sh
pcli2 folder geometric-match --folder-path "/Parts" --threshold 95 --format xlsx --output matches.xlsx
```

Open `matches.xlsx` in the current directory. The highest scores appear first.
The **Summary** sheet shows the number of pairs in each similarity range.
These commands leave your Physna assets unchanged.

## Choose a workflow

| Task | Guide |
| --- | --- |
| Find duplicate parts or compare models with a supplier catalog | [Geometric matching](https://jchultarsky101.github.io/pcli2/book/geometric-matching.html) · [Catalog search](https://jchultarsky101.github.io/pcli2/book/catalog-search.html) |
| Edit properties or infer values from similar parts | [Metadata operations](https://jchultarsky101.github.io/pcli2/book/metadata-operations.html) · [Inference](https://jchultarsky101.github.io/pcli2/book/metadata-inference.html) |
| Upload a folder or resume an interrupted download | [Bulk transfers](https://jchultarsky101.github.io/pcli2/book/bulk-operations.html) |
| Start and download server-side reports | [Reports](https://jchultarsky101.github.io/pcli2/book/reports.html) |
| Use JSON, CSV, exit codes, or API requests in CI | [Scripting and automation](https://jchultarsky101.github.io/pcli2/book/scripting.html) |

## Get help

Run `pcli2 doctor` to check your setup. Append `--help` to any command, such as
`pcli2 folder geometric-match --help`, for options and examples.

If the [troubleshooting guide](https://jchultarsky101.github.io/pcli2/book/troubleshooting.html)
doesn't resolve the issue, [report it on GitHub](https://github.com/jchultarsky101/pcli2/issues).
Include your operating system, PCLI2 version, command, and error message.
Remove credentials and sensitive tenant data before posting.

[Contributing](https://github.com/jchultarsky101/pcli2/blob/main/CONTRIBUTING.md) ·
[Apache 2.0 license](https://github.com/jchultarsky101/pcli2/blob/main/LICENSE)
