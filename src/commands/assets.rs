//! Asset command definitions.
//!
//! This module defines CLI commands related to asset management, including
//! upload, download, geometric matching, and metadata operations.

use crate::commands::metadata::metadata_command;
use crate::commands::params::{
    asset_identifier_group, asset_identifier_multiple_group, candidate_identifier_group,
    candidate_path_parameter, candidate_uuid_parameter, dependency_parameter, dry_run_parameter,
    folder_identifier_group, folder_path_parameter, folder_uuid_parameter, format_parameter,
    format_pretty_parameter, format_with_headers_parameter, format_with_metadata_parameter,
    input_parameter, limit_parameter, output_file_parameter, override_parameter, path_parameter,
    reference_identifier_group, reference_path_parameter, reference_uuid_parameter,
    restore_metadata_parameter, target_identifier_group, target_path_parameter,
    target_uuid_parameter, tenant_parameter, uuid_parameter, COMMAND_ASSET, COMMAND_COUNTS,
    COMMAND_CREATE, COMMAND_CREATE_BATCH, COMMAND_DELETE, COMMAND_DEPENDENCIES,
    COMMAND_DEPENDENCY_DIFF, COMMAND_DIAGNOSE, COMMAND_DOWNLOAD, COMMAND_FULL_INVENTORY,
    COMMAND_GET, COMMAND_LIST, COMMAND_MATCH, COMMAND_MOVE, COMMAND_PART_MATCH, COMMAND_REPROCESS,
    COMMAND_RESOLVE_DEPENDENCY, COMMAND_SIMILARITY, COMMAND_TEXT_MATCH, COMMAND_THUMBNAIL,
    COMMAND_VISUAL_MATCH, FORMAT_CSV, FORMAT_JSON, FORMAT_TREE, PARAMETER_FUZZY,
    PARAMETER_PROGRESS,
};
use clap::{Arg, ArgAction, Command};

fn collection_args() -> [Arg; 4] {
    let value = |id: &'static str| {
        Arg::new(id).long(id).value_parser(|s: &str| {
            if s.trim().is_empty() {
                Err("expected a nonempty value")
            } else {
                Ok(s.to_owned())
            }
        })
    };
    [
        value("collection-id")
            .conflicts_with_all(["collection-key", "collection-name", "collection-tags"])
            .help("Add uploads to an existing collection by ID"),
        value("collection-key")
            .value_parser(|s: &str| {
                if s.trim().is_empty() || s.chars().count() > 255 {
                    Err("expected a nonblank key of at most 255 characters")
                } else {
                    Ok(s.to_owned())
                }
            })
            .help("Create or reuse a collection by tenant-specific key"),
        value("collection-name")
            .requires("collection-key")
            .help("Name for a newly created collection"),
        value("collection-tags")
            .requires("collection-key")
            .help("Comma-separated tags for a newly created collection"),
    ]
}

/// Create the asset command with all its subcommands.
pub fn asset_command() -> Command {
    Command::new(COMMAND_ASSET)
        .about("Manage assets")
        .subcommand_required(true)
        .subcommand(
            Command::new(COMMAND_GET)
                .about("Get asset details")
                .arg(Arg::new("details").long("details").action(ArgAction::SetTrue).help("Fetch file size, part counts and indexed geometry for a single asset"))
                .after_help(crate::commands::examples(&[
                    ("One asset by its path", "pcli2 asset get --path /Home/Parts/bracket.stl"),
                    ("Several assets by UUID, as CSV with headers", "pcli2 asset get --uuid 11111111-1111-1111-1111-111111111111 --uuid 22222222-2222-2222-2222-222222222222 --format csv --headers"),
                ]))
                .visible_alias("cat")
                .arg(tenant_parameter())
                .arg(
                    uuid_parameter()
                        .action(ArgAction::Append)
                        .help("Asset UUID; repeat it to fetch several assets in one request"),
                )
                .arg(path_parameter())
                .arg(format_with_headers_parameter())
                .arg(format_with_metadata_parameter())
                .arg(format_pretty_parameter())
                .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, "table"]))
                .group(asset_identifier_multiple_group()),
        )
        .subcommand(
            Command::new(COMMAND_CREATE)
                .visible_alias("upload").args(collection_args())
                .about("Create a new asset by uploading a file")
                .after_help(crate::commands::examples(&[
                    ("Upload a file into a folder", "pcli2 asset create --input bracket.stl --folder-path /Home/Parts"),
                    ("Replace an existing asset's file", "pcli2 asset create --input bracket.stl --folder-path /Home/Parts --override"),
                ]))
                .arg(tenant_parameter())
                .arg(input_parameter("File to upload"))
                .arg(crate::commands::params::removed_parameter("file", "--input"))
                .arg(folder_uuid_parameter())
                .arg(folder_path_parameter())
                .group(folder_identifier_group())
                .arg(format_with_metadata_parameter())
                .arg(format_with_headers_parameter())
                .arg(format_pretty_parameter())
                .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, "table"]))
                .arg(override_parameter().conflicts_with_all(["collection-id","collection-key"]))
                .arg(restore_metadata_parameter())
                .arg(dry_run_parameter()),
        )
        .subcommand(
            Command::new(COMMAND_CREATE_BATCH)
                .about("Create multiple assets by uploading files matching a glob pattern")
                .visible_alias("upload-batch").args(collection_args())
                .arg(tenant_parameter())
                .arg(
                    input_parameter("Glob pattern or comma-separated list of files to upload (e.g. \"data/*.stl\" or \"a.stl,b.stl\")")
                        .required(true)
                        .value_parser(clap::value_parser!(String)),
                )
                .arg(crate::commands::params::removed_parameter("files", "--input"))
                .arg(folder_uuid_parameter())
                .arg(folder_path_parameter())
                .group(folder_identifier_group())
                .arg(format_with_metadata_parameter())
                .arg(format_with_headers_parameter())
                .arg(format_pretty_parameter())
                .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, "table"]))
                .arg(
                    crate::commands::params::concurrent_parameter("5", "Maximum number of concurrent uploads"),
                )
                .arg(
                    Arg::new(PARAMETER_PROGRESS)
                        .long(PARAMETER_PROGRESS)
                        .action(ArgAction::SetTrue)
                        .required(false)
                        .help("Display progress bar during upload"),
                )
                .arg(
                    Arg::new(crate::commands::params::PARAMETER_SKIP_EXISTING)
                        .long(crate::commands::params::PARAMETER_SKIP_EXISTING)
                        .action(ArgAction::SetTrue)
                        .required(false)
                        .help("Skip files whose name already exists in the target folder, so an interrupted batch can be re-run without uploading duplicates"),
                )
                .arg(dry_run_parameter()),
        )
        .subcommand(
            Command::new(COMMAND_DELETE)
                .about("Delete an asset")
                .visible_alias("rm")
                .arg(tenant_parameter())
                .arg(uuid_parameter())
                .arg(path_parameter())
                .group(asset_identifier_group())
                .arg(dry_run_parameter()),
        )
        .subcommand(
            Command::new(COMMAND_LIST)
                .about("List all assets in a folder")
                .after_help(crate::commands::examples(&[
                    ("A folder's assets as CSV", "pcli2 asset list --folder-path /Home/Parts --format csv --headers"),
                    ("Include every subfolder", "pcli2 asset list --folder-path /Home/Parts --recursive"),
                ]))
                .visible_alias("ls")
                .arg(tenant_parameter())
                .arg(folder_path_parameter())
                .arg(
                    Arg::new(crate::commands::params::PARAMETER_FOLDER_UUID)
                        .long(crate::commands::params::PARAMETER_FOLDER_UUID)
                        .num_args(1)
                        .required(false)
                        .conflicts_with(crate::commands::params::PARAMETER_FOLDER_PATH)
                        .value_parser(clap::value_parser!(uuid::Uuid))
                        .help("Folder UUID (alternative to --folder-path)"),
                )
                .arg(
                    Arg::new("recursive")
                        .long("recursive")
                        .action(ArgAction::SetTrue)
                        .required(false)
                        .help("Recursively list assets in subfolders"),
                )
                .arg(
                    clap::Arg::new(crate::commands::params::PARAMETER_RELOAD)
                        .long(crate::commands::params::PARAMETER_RELOAD)
                        .action(ArgAction::SetTrue)
                        .required(false)
                        .help("Force refresh the folder cache from the API before listing assets"),
                )
                .arg(format_with_metadata_parameter())
                .arg(format_with_headers_parameter())
                .arg(format_pretty_parameter())
                .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, "table"])),
        )
        .subcommand(metadata_command()) // Add the metadata subcommands
        .subcommand(
            Command::new(COMMAND_DEPENDENCIES)
                .about("Get dependencies for an asset")
                .after_help(crate::commands::examples(&[
                    ("An assembly's parts as a tree", "pcli2 asset dependencies --path /Home/Assemblies/pump.asm --format tree"),
                ]))
                .visible_alias("deps")
                .arg(tenant_parameter())
                .arg(uuid_parameter())
                .arg(path_parameter())
                .arg(format_with_metadata_parameter())
                .arg(format_with_headers_parameter())
                .arg(format_pretty_parameter())
                .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, FORMAT_TREE, "table"]))
                .group(asset_identifier_group()),
        )
        .subcommand(
            Command::new(COMMAND_DEPENDENCY_DIFF)
                .about("Diff the dependency trees of two assets")
                .visible_alias("deps-diff")
                .arg(tenant_parameter())
                .arg(reference_uuid_parameter())
                .arg(reference_path_parameter())
                .arg(candidate_uuid_parameter())
                .arg(candidate_path_parameter())
                .arg(format_with_metadata_parameter())
                .arg(format_with_headers_parameter())
                .arg(format_pretty_parameter())
                .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, FORMAT_TREE, "table"]))
                .group(reference_identifier_group())
                .group(candidate_identifier_group()),
        )
        .subcommand(
            Command::new(COMMAND_DOWNLOAD)
                .about("Download asset file")
                .after_help(crate::commands::examples(&[
                    ("Download next to you, under the asset's name", "pcli2 asset download --path /Home/Parts/bracket.stl"),
                    ("Choose where it goes", "pcli2 asset download --uuid 11111111-1111-1111-1111-111111111111 -o ./downloads/bracket.stl"),
                ]))
                .visible_alias("dl")
                .arg(tenant_parameter())
                .arg(uuid_parameter())
                .arg(path_parameter())
                .arg(
                    output_file_parameter()
                        .help("Output file path (default: asset filename in current directory)"),
                )
                // The output used to be a bare positional argument.
                .arg(crate::commands::params::removed_positional(
                    "a positional output path",
                    "-o/--output",
                ))
                .group(asset_identifier_group()),
        )
    .subcommand(
        Command::new(COMMAND_MATCH)
            .visible_aliases(["geometric-search", "gm"])
            .about("Find geometrically similar assets")
            .after_help(crate::commands::examples(&[
                ("Matches of 90% or better", "pcli2 asset geometric-match --path /Home/Parts/bracket.stl --threshold 90"),
                ("As CSV with the metadata of both sides", "pcli2 asset geometric-match --path /Home/Parts/bracket.stl --format csv --headers --metadata"),
            ]))
            .arg(tenant_parameter())
            .arg(uuid_parameter())
            .arg(path_parameter())
            .arg(
                crate::commands::params::threshold_parameter("Similarity threshold (0.00 to 100.00)"),
            )
            .arg(format_with_headers_parameter())
            .arg(format_with_metadata_parameter())
            .arg(format_pretty_parameter())
            .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, "table"]))
            .group(asset_identifier_group()),
    )
    .subcommand(
        Command::new(COMMAND_PART_MATCH)
            .visible_aliases(["part-search", "pm"])
            .about("Find geometrically similar assets using part search algorithm")
            .arg(tenant_parameter())
            .arg(uuid_parameter())
            .arg(path_parameter())
            .arg(
                crate::commands::params::threshold_parameter("Similarity threshold (0.00 to 100.00)"),
            )
            .arg(format_with_headers_parameter())
            .arg(format_with_metadata_parameter())
            .arg(format_pretty_parameter())
            .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, "table"]))
            .group(asset_identifier_group()),
    )
    .subcommand(
        Command::new(COMMAND_VISUAL_MATCH)
            .visible_aliases(["visual-search", "vm"])
            .about("Find visually similar assets for a specific reference asset")
            .arg(tenant_parameter())
            .arg(uuid_parameter())
            .arg(path_parameter())
            .arg(limit_parameter())
            .arg(
                crate::commands::params::threshold_parameter("Size threshold (0.00 to 100.00): filters matches by geometric size relative to the reference asset; higher is stricter, 0 disables size filtering"),
            )
            .arg(format_with_headers_parameter())
            .arg(format_with_metadata_parameter())
            .arg(format_pretty_parameter())
            .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, "table"]))
            .group(asset_identifier_group())
    )
    .subcommand(
        Command::new(COMMAND_TEXT_MATCH)
            .visible_aliases(["text-search", "tm"])
            .about("Find assets using text search")
            .after_help(crate::commands::examples(&[
                ("Search names and metadata", "pcli2 asset text-match --text bracket"),
                ("The first 20 hits as CSV", "pcli2 asset text-match --text \"mounting bracket\" --limit 20 --format csv --headers"),
            ]))
            .arg(tenant_parameter())
            .arg(
                Arg::new("text")
                    .long("text")
                    .num_args(1)
                    .required(true)
                    .help("Text query to search for in assets")
                    .value_parser(clap::value_parser!(String)),
            )
            .arg(
                Arg::new(PARAMETER_FUZZY)
                    .long(PARAMETER_FUZZY)
                    .action(clap::ArgAction::SetTrue)
                    .help("Perform fuzzy search instead of exact search (default: false, which means exact search with quoted text)"),
            )
            // Text search ranks name matches above metadata-only matches, so a
            // small limit silently drops the latter; default high and warn on
            // truncation instead (see text_match in actions/assets/match_ops.rs).
            .arg(limit_parameter().default_value("1000"))
            .arg(format_with_headers_parameter())
            .arg(format_with_metadata_parameter())  // Add metadata flag to be consistent with other match commands
            .arg(format_pretty_parameter())
            .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, "table"])) // Only support JSON and CSV as requested
    )
    .subcommand(
        Command::new(COMMAND_SIMILARITY)
            .visible_alias("match-scores") // Add alias matching the API operation name
            .about("Get pairwise match scores between two specific assets")
            .arg(tenant_parameter())
            .arg(reference_uuid_parameter())
            .arg(reference_path_parameter())
            .arg(candidate_uuid_parameter())
            .arg(candidate_path_parameter())
            .arg(format_with_headers_parameter())
            .arg(
                // Still accepted so existing scripts keep working; it never
                // changed this output, so it is not advertised.
                format_with_metadata_parameter().hide(true),
            )
            .arg(format_pretty_parameter())
            .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, "table"]))
            .group(reference_identifier_group())
            .group(candidate_identifier_group()),
    )
    .subcommand(
        Command::new(COMMAND_REPROCESS)
            .about("Reprocess an asset to refresh its analysis (see 'asset diagnose' for why it failed)")
            .arg(tenant_parameter())
            .arg(uuid_parameter())
            .arg(path_parameter())
            .group(asset_identifier_group()), // Use the standard asset identifier group to ensure either UUID or path is provided, but not both
    )
    .subcommand(
        Command::new(COMMAND_RESOLVE_DEPENDENCY)
            .visible_alias("resolve-dep")
            .about("Link a missing dependency of an assembly to an existing asset")
            .long_about(
                "Link a missing dependency of an assembly to an existing asset.\n\n\
                 An assembly whose referenced part was not found stays in the \
                 `missing-dependencies` state. Pick the missing path from 'asset dependencies' \
                 and name the asset that should stand in for it; the server re-indexes the \
                 assembly with that part. The dependency must be one of the assembly's missing \
                 ones, or the command stops and lists them.",
            )
            .arg(tenant_parameter())
            .arg(uuid_parameter().help("UUID of the assembly"))
            .arg(path_parameter().help("Path of the assembly (e.g., /Home/Child/top.asm)"))
            .group(asset_identifier_group())
            .arg(dependency_parameter())
            .arg(target_uuid_parameter())
            .arg(target_path_parameter())
            .group(target_identifier_group())
            .arg(dry_run_parameter()),
    )
    .subcommand(
        Command::new(COMMAND_MOVE)
            .visible_alias("mv")
            .about("Move an asset to another folder (or to the root with --folder-path /)")
            .arg(tenant_parameter())
            .arg(uuid_parameter())
            .arg(path_parameter())
            .group(asset_identifier_group())
            .arg(folder_uuid_parameter())
            // `-p` belongs to --path here; the destination has no short form.
            .arg(
                folder_path_parameter()
                    .short(None)
                    .help("Destination folder path; '/' or '/Home' is the root"),
            )
            .group(folder_identifier_group())
            .arg(dry_run_parameter()),
    )
    .subcommand(
        Command::new(COMMAND_DIAGNOSE)
            .visible_alias("failure")
            .visible_alias("why")
            .about("Explain why an asset failed to process, from the server's failure diagnostics")
            .long_about(
                "Explain why an asset failed to process, from the server's failure diagnostics.\n\n\
                 The server searches its ingestion logs on demand, so the answer is only as durable \
                 as log retention. The STATUS is `found` when the failure was located, `not-found` \
                 when the asset is not failed or the log entry has aged out (exit 0 either way), and \
                 the command exits 68 when this deployment has no failure log search. A `user` KIND \
                 carries a summary you can act on; an `internal` KIND carries a trace ID to quote to \
                 support.",
            )
            .arg(tenant_parameter())
            .arg(uuid_parameter())
            .arg(path_parameter())
            .group(asset_identifier_group())
            .arg(format_with_headers_parameter())
            .arg(
                // Still accepted so existing scripts keep working; it never
                // changed this output, so it is not advertised.
                format_with_metadata_parameter().hide(true),
            )
            .arg(format_pretty_parameter())
            .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, "table"])),
    )
    .subcommand(
        Command::new(COMMAND_COUNTS)
            .about("Show asset health report with counts by state, type, and structure")
            .arg(tenant_parameter())
            .arg(format_with_metadata_parameter())
            .arg(format_with_headers_parameter())
            .arg(format_pretty_parameter())
            .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, "table"]))
    )
    .subcommand(
        Command::new(COMMAND_FULL_INVENTORY)
            .about("List complete inventory of all assets in the tenant")
            .arg(tenant_parameter())
            .arg(format_with_metadata_parameter())
            .arg(format_with_headers_parameter())
            .arg(format_pretty_parameter())
            .arg(format_parameter().value_parser([FORMAT_JSON, FORMAT_CSV, "table"]))
    )
    .subcommand(
        Command::new(COMMAND_THUMBNAIL)
            .about("Download asset thumbnail")
            .visible_alias("thumb")
            .arg(tenant_parameter())
            .arg(uuid_parameter())
            .arg(path_parameter())
            .arg(
                output_file_parameter()
                    .help("Output file path (default: asset name with .png extension in current directory)"),
            )
            .arg(crate::commands::params::removed_parameter("file", "--output"))
            .group(asset_identifier_group()),
    )
}
