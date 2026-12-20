# Quick Start Guide

After [installing PCLI2](installation.md), sign in, select a tenant and list its folders. The remaining sections are independent examples. Replace sample paths with paths from your tenant.

## Table of Contents
- [Authentication](#authentication)
- [Choosing a Tenant](#choosing-a-tenant)
- [Basic Navigation](#basic-navigation)
- [Working with Assets](#working-with-assets)
- [Geometric Matching](#geometric-matching)
- [Metadata Operations](#metadata-operations)
- [Configuration](#configuration)
- [Multi-Environment Configuration](#multi-environment-configuration)
- [Next Steps](#next-steps)
- [Getting Help](#getting-help)

## Authentication

For the default Physna service, go straight to the credentials below. If your
organization uses a [named environment](#multi-environment-configuration),
select it with `pcli2 env use --name staging` before login, replacing `staging`
with the configured name.

Before using most PCLI2 commands, you need to authenticate with your Physna tenant. First, you'll need to obtain your API credentials.

### Getting API Credentials

There are two methods to obtain your API credentials:

#### Method 1: Using the Physna Web Interface (Recommended)

This is the newer, more user-friendly approach available to administrators:

1. Log in to your Physna instance
2. (Optional) Select a tenant from the tenant selector
3. Click on **Settings** (the gear icon in the top-right corner)
4. Navigate to the **Users** tab
5. Create a new service account
6. Record the **Client ID** and **Client Secret** for use with PCLI2

#### Method 2: Using the API Documentation Page (Legacy)

This is the original approach using the API documentation interface:

1. Navigate to the [Physna OpenAPI Documentation page](https://app-api.physna.com/v3/docs/)
2. Log in with your Physna credentials
3. Locate and execute the `POST /users/me/service-accounts` endpoint
4. Record the **Client ID** and **Client Secret** from the response

### Logging In

Run the following commands and enter your client ID and secret at the prompts.
PCLI2 masks the secret as you type.

```bash
pcli2 auth login
pcli2 auth get
```

In CI, supply `PCLI2_CLIENT_ID` and `PCLI2_CLIENT_SECRET` through your secret
manager and run `pcli2 auth login --no-input`. See [credential storage](security.md)
before using a shared machine.

## Choosing a Tenant

If your account has **one enabled tenant**, run `pcli2 tenant get` to see it
and continue to [Basic Navigation](#basic-navigation). PCLI2 checks current
access when it needs to choose a tenant. Automatic selection leaves your
configuration unchanged.

If you have **multiple enabled tenants**, run `pcli2 tenant list` and replace
`demo` below with a short name or UUID. You can also run `pcli2 tenant use`
without a name to choose from a menu. With one enabled tenant, that command
saves it without prompting.

```bash
pcli2 tenant use --name demo
pcli2 tenant get
```

For tenant-scoped commands, `--tenant` or `PCLI2_TENANT` takes precedence over
a saved selection. PCLI2 only selects automatically when neither is set.
If an old selection is no longer valid, run `pcli2 tenant clear` to remove it.
If no tenants are enabled, check your account access with your administrator.

## Basic Navigation

Copy folder and asset names exactly, including capitalization. To use an ID
in a script, run `pcli2 folder resolve --folder-path /Home/MyFolder` and pass
its output to `pcli2 asset list --folder-uuid <UUID>`. Root is a special case.
Use `--folder-path /` for root.

Learn to navigate your Physna tenant using PCLI2:

```bash
# List folders in the root directory (shows only direct children, not entire subtree)
pcli2 folder list

# List folders in tree format to see the complete hierarchy
pcli2 folder list --format tree

# List assets in a specific folder
pcli2 asset list --folder-path /Home/MyFolder/
```

## Working with Assets

Asset management is a core function of PCLI2. These commands allow you to upload, retrieve, organize, and maintain your 3D models and other assets in Physna.

### Uploading Assets

The `asset create` command uploads individual files to your Physna tenant, placing them in the specified folder path. This is useful for adding single assets to your collection:

```bash
# Upload a single asset
pcli2 asset create --input path/to/my/model.stl --folder-path /Home/MyFolder/

# Replace an existing asset's file in place (same UUID, path and metadata; re-indexed)
pcli2 asset create --input path/to/my/model.stl --folder-path /Home/MyFolder/ --override

# A file with a different extension is deleted and uploaded again instead;
# --restore-metadata re-applies the old asset's metadata in that case
pcli2 asset create --input path/to/my/model.step --folder-path /Home/MyFolder/ --override --restore-metadata
```

For bulk operations, `asset create-batch` allows you to upload multiple files at once using glob patterns:

```bash
# Upload multiple assets
pcli2 asset create-batch --input "models/*.stl" --folder-path /Home/BatchUpload/
```

To group the new models in a collection, add a tenant-specific key to the
upload command. The first upload creates the collection if needed. Later
uploads with the same key join it.

```bash
pcli2 asset create-batch --input "models/*.stl" --folder-path /Home/BatchUpload/ \
  --collection-key design-review --collection-name "Design review"
```

Use this command **instead of** the previous batch example. Uploading with
`--skip-existing` leaves existing files out of the new collection.
See [collection options](commands.md#upload-assets-to-a-collection) for IDs and tags.

### Viewing and Managing Assets

Use these commands to inspect and manage your assets:

```bash
# Look up an asset
pcli2 asset get --path /Home/MyFolder/model.stl

# Request file size, part counts and geometry once indexing finishes
pcli2 asset get --path /Home/MyFolder/model.stl --details --pretty

# Delete an asset
pcli2 asset delete --path /Home/MyFolder/model.stl

# Move an asset to another folder (it keeps its UUID and metadata)
pcli2 asset move --path /Home/MyFolder/model.stl --folder-path /Home/Archive

# See what failed to process lately, then ask the server why
pcli2 tenant failures --kind asset --format csv --headers
pcli2 asset diagnose --path /Home/MyFolder/model.stl
```

## Geometric Matching

Geometric matching is a powerful feature that allows you to find assets with similar 3D geometry in your Physna tenant. This is particularly useful for identifying duplicate parts, finding design variations, or discovering similar components across different projects.

```bash
# Find matches for a single asset
pcli2 asset geometric-match --path /Home/Folder/ReferenceModel.stl --threshold 85.0

# Find matches for all assets in a folder (parallel processing)
pcli2 folder geometric-match --folder-path /Home/SearchFolder/ --threshold 90.0 --format csv --progress

# Save the same search as an Excel workbook
pcli2 folder geometric-match --folder-path /Home/SearchFolder/ --threshold 90 --format xlsx --output matches.xlsx
```

The threshold parameter controls the similarity requirement, where higher values (closer to 100) require closer matches. The progress flag provides visual feedback during long-running operations.

## Metadata Operations

Metadata is essential for organizing and searching your assets effectively. PCLI2 supports comprehensive metadata operations including creating, retrieving, updating, and deleting asset metadata. Metadata helps you categorize, filter, and find assets based on custom properties like material, supplier, weight, or any other characteristic relevant to your workflow.

### Creating and Updating Metadata

The `metadata create` command adds or updates a single metadata field on an asset. This is useful for setting specific properties on individual assets:

```bash
# Add or update a single metadata field on an asset
pcli2 asset metadata create --path "/Home/Folder/Model.stl" --name "Material" --value "Steel" --type "text"

# A number field (run once per field)
pcli2 asset metadata create --path "/Home/Folder/Model.stl" --name "Weight" --value "15.5" --type "number"
```

### Retrieving Metadata

Use the `metadata get` command to view all metadata associated with an asset:

```bash
# Get all metadata for an asset
pcli2 asset metadata get --path "/Home/Folder/Model.stl"
```

### Deleting Metadata

The `metadata delete` command removes specific metadata fields from an asset without affecting other metadata on the same asset:

```bash
# Delete specific metadata fields from an asset
pcli2 asset metadata delete --path "/Home/Folder/Model.stl" --name "Material" --name "Weight"

# Delete metadata fields using comma-separated list
pcli2 asset metadata delete --path "/Home/Folder/Model.stl" --name "Material,Weight,Description"
```

### Metadata Inference

Preview which similar assets would receive the reference model’s fields.
Check `planned_assets` and `fields_to_copy` before running the second command,
which writes immediately. See [Metadata Inference](metadata-inference.md) for folder filtering and CSV output.

```bash
# Preview Material and Cost without writing
pcli2 asset metadata inference --path /Home/Folder/ReferenceModel.stl --name "Material,Cost" --threshold 85.0 --dry-run --format json

# Apply after reviewing the preview
pcli2 asset metadata inference --path /Home/Folder/ReferenceModel.stl --name "Material,Cost" --threshold 85.0

# Preview several fields with a looser threshold
pcli2 asset metadata inference --path /Home/Folder/ReferenceModel.stl --name "Material" --name "Finish" --name "Supplier" --threshold 80.0 --dry-run
```

The metadata operations help you efficiently manage your asset metadata, whether you need to add, update, retrieve, or delete specific metadata fields, or propagate metadata across geometrically similar assets.

## Configuration

Manage your PCLI2 configuration:

```bash
# Where the configuration file is
pcli2 config get path

# Export configuration for backup
pcli2 config export --output my-config.yaml

```

## Multi-Environment Configuration

An environment sets the API, web and authentication URLs. A tenant determines
which assets and folders you work with. If no named environment is active,
PCLI2 uses the configured top-level URLs or the built-in defaults.

Adding a profile does not activate it, even if it is the only one. Use the URLs
provided by your administrator in place of the example URLs below.

```bash
pcli2 env add --name staging --api-url https://api.example.com/v3 --ui-url https://app.example.com --auth-url https://auth.example.com/oauth2/token
```

For an existing profile, skip `env add` and replace `staging` with a name from the list.

```bash
pcli2 env list
pcli2 env use --name staging
pcli2 env get
pcli2 tenant get
```

Switching with `env use` restores the tenant last selected in that environment.
If it has none, PCLI2 uses the only enabled tenant or asks you to [choose a tenant](#choosing-a-tenant) when several are available.
For a single command, pass both `--env` and `--tenant` to specify the target
without changing either saved selection.

```bash
pcli2 folder list --env staging --tenant demo
```

## Next Steps

- [Geometric Matching](geometric-matching.md) for folder-wide match reports
- [Metadata Operations](metadata-operations.md) for bulk metadata loading from CSV
- [Scripting and Automation](scripting.md) for exit codes, JSON output and CI use
- [Cross-Platform Configuration](cross_platform.md) for environment variables

## Getting Help

For help with any command, use the built-in help system:

```bash
# Install man pages for offline reference (man pcli2, man pcli2-asset-create, ...)
mkdir -p ~/.local/share/man/man1 && pcli2 man --output-dir ~/.local/share/man/man1

# General help
pcli2 --help

# Help for a specific command group
pcli2 asset --help

# Help for a specific command
pcli2 asset create --help
```

You can also use the `-h` or `--help` flag with any command to get detailed usage information.