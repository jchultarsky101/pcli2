//! CLI command execution logic.
//!
//! This module contains the core logic for executing CLI commands parsed by the
//! command definition module. It handles the execution of all supported commands
//! including tenant, folder, asset, authentication, context, and configuration operations.

use chrono::{DateTime, Local, Utc};
use clap::ArgMatches;
use pcli2::auth::AuthClient;
use pcli2::commands::params::COMMAND_EXPIRATION;
use pcli2::configuration::Configuration;
use pcli2::error::CliError;
use pcli2::error_utils;
use pcli2::exit_codes::PcliExitCode;
use pcli2::keyring::Keyring;
use pcli2::{
    actions::{
        assets::{
            asset_similarity, compare_asset_dependencies, count_assets, create_asset,
            create_asset_batch, create_asset_metadata_batch, delete_asset, delete_asset_metadata,
            diagnose_asset, download_asset, download_asset_thumbnail, geometric_match_asset,
            geometric_match_folder, inventory, list_assets, metadata_inference, move_asset,
            part_match_asset, part_match_folder, print_asset, print_asset_dependencies,
            print_asset_metadata, print_folder_dependencies, reprocess_asset,
            resolve_asset_dependency, text_match, update_asset_metadata, visual_match_asset,
            visual_match_folder,
        },
        cache::clear_cache,
        folders::{
            create_folder, delete_folder, download_folder, download_folder_thumbnails,
            list_folders, move_folder, print_folder_details, rename_folder, resolve_folder,
            upload_folder,
        },
        tenants::{
            clear_active_tenant, list_all_tenants, list_recent_failures,
            print_active_tenant_name_with_format, set_active_tenant,
        },
    },
    commands::params::{
        COMMAND_ASSET, COMMAND_AUTH, COMMAND_CLEAR, COMMAND_CLEAR_TOKEN, COMMAND_CONFIG,
        COMMAND_COUNTS, COMMAND_CREATE, COMMAND_CREATE_BATCH, COMMAND_CURRENT, COMMAND_DELETE,
        COMMAND_DEPENDENCIES, COMMAND_DEPENDENCY_DIFF, COMMAND_DIAGNOSE, COMMAND_DOWNLOAD,
        COMMAND_EXPORT, COMMAND_FAILURES, COMMAND_FOLDER, COMMAND_FULL_INVENTORY, COMMAND_GET,
        COMMAND_IMPORT, COMMAND_INFERENCE, COMMAND_LIST, COMMAND_LOGIN, COMMAND_LOGOUT,
        COMMAND_MATCH, COMMAND_METADATA, COMMAND_MOVE, COMMAND_PART_MATCH, COMMAND_REPROCESS,
        COMMAND_RESOLVE_DEPENDENCY, COMMAND_SIMILARITY, COMMAND_STATE, COMMAND_TENANT,
        COMMAND_TEXT_MATCH, COMMAND_THUMBNAIL, COMMAND_UPLOAD, COMMAND_USE, COMMAND_VISUAL_MATCH,
        PARAMETER_CLIENT_ID, PARAMETER_CLIENT_SECRET, PARAMETER_FORMAT, PARAMETER_HEADERS,
        PARAMETER_INPUT, PARAMETER_OUTPUT, PARAMETER_PRETTY,
    },
    format::{Formattable, FormattingError, OutputFormat, OutputFormatOptions},
    physna_v3::TryDefault,
};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::{debug, trace};

#[derive(Debug)]
struct TokenExpirationInfo {
    expiration_datetime: String,
    time_remaining_formatted: String,
}

fn decode_jwt_expiration(token: &str) -> Result<TokenExpirationInfo, Box<dyn std::error::Error>> {
    // The client already decodes the `exp` claim for its own renewal decisions.
    let exp = pcli2::physna_v3::PhysnaApiClient::decode_token_expiration(token)?;

    // Calculate time remaining
    let current_time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() as i64;

    let time_remaining = exp - current_time;

    // Format the expiration time as a readable datetime in local timezone
    let expiration_datetime = DateTime::<Utc>::from_timestamp(exp, 0)
        .map(|utc_dt| {
            let local_dt = utc_dt.with_timezone(&Local);
            local_dt.format("%Y-%m-%d %H:%M:%S %Z").to_string()
        })
        .unwrap_or_else(|| "Invalid timestamp".to_string());

    // Format the time remaining in a human-readable format
    let time_remaining_formatted = if time_remaining > 0 {
        let days = time_remaining / (24 * 3600);
        let hours = (time_remaining % (24 * 3600)) / 3600;
        let minutes = (time_remaining % 3600) / 60;
        let seconds = time_remaining % 60;

        if days > 0 {
            format!("{}d {}h {}m {}s", days, hours, minutes, seconds)
        } else if hours > 0 {
            format!("{}h {}m {}s", hours, minutes, seconds)
        } else if minutes > 0 {
            format!("{}m {}s", minutes, seconds)
        } else {
            format!("{}s", seconds)
        }
    } else {
        "Expired".to_string()
    };

    Ok(TokenExpirationInfo {
        expiration_datetime,
        time_remaining_formatted,
    })
}

fn extract_subcommand_name(sub_matches: &ArgMatches) -> String {
    let message = match sub_matches.subcommand() {
        Some(m) => m.0,
        None => "unknown",
    };

    message.to_string()
}

/// Interactively prompt for a missing credential when running in a terminal.
///
/// Returns `None` when stdin/stderr are not attached to a terminal (e.g. in
/// scripts or CI), so callers can fall back to a missing-argument error.
/// Secrets are prompted with masked input so they never appear on screen or
/// in shell history.
fn prompt_for_credential(label: &str, secret: bool) -> Option<String> {
    if !pcli2::terminal::prompts_allowed() {
        return None;
    }

    let prompt_label = format!("{}:", label);
    let result = if secret {
        inquire::Password::new(&prompt_label)
            .without_confirmation()
            .with_display_mode(inquire::PasswordDisplayMode::Masked)
            .prompt()
    } else {
        inquire::Text::new(&prompt_label).prompt()
    };

    result.ok().filter(|value| !value.trim().is_empty())
}

pub async fn execute_command(commands: clap::ArgMatches) -> Result<(), CliError> {
    let mut leaf = &commands;
    let mut verb = "";
    while let Some((name, args)) = leaf.subcommand() {
        verb = name;
        leaf = args;
    }
    if matches!(
        verb,
        COMMAND_CREATE
            | COMMAND_CREATE_BATCH
            | COMMAND_DELETE
            | COMMAND_UPLOAD
            | COMMAND_MOVE
            | COMMAND_REPROCESS
            | COMMAND_RESOLVE_DEPENDENCY
            | COMMAND_INFERENCE
            | "rename"
            | "set"
            | "clear"
            | "update"
            | "replace"
    ) {
        return pcli2::folder_cache::FolderCache::with_fresh_tree(dispatch(commands)).await;
    }
    dispatch(commands).await
}

async fn dispatch(commands: clap::ArgMatches) -> Result<(), CliError> {
    trace!("Executing CLI command");

    match commands.subcommand() {
        // Tenant resource commands
        Some((COMMAND_TENANT, sub_matches)) => {
            trace!("Command: {}", COMMAND_TENANT);

            match sub_matches.subcommand() {
                Some((COMMAND_LIST, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_TENANT, COMMAND_LIST);

                    list_all_tenants(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_GET, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_TENANT, COMMAND_GET);

                    print_active_tenant_name_with_format(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_USE, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_TENANT, COMMAND_USE);

                    set_active_tenant(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_CURRENT, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_TENANT, COMMAND_CURRENT);

                    print_active_tenant_name_with_format(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_CLEAR, _sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_TENANT, COMMAND_CLEAR);

                    clear_active_tenant().await?;
                    Ok(())
                }
                Some((COMMAND_STATE, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_TENANT, COMMAND_STATE);

                    pcli2::actions::tenants::get_tenant_state_counts(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_FAILURES, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_TENANT, COMMAND_FAILURES);

                    list_recent_failures(sub_matches).await?;
                    Ok(())
                }
                Some(("usage", sub_matches)) => {
                    trace!("Command: {} usage", COMMAND_TENANT);

                    pcli2::actions::tenants::tenant_usage(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_METADATA, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_TENANT, COMMAND_METADATA);

                    match sub_matches.subcommand() {
                        Some((COMMAND_LIST, sub_matches)) => {
                            trace!(
                                "Command: {} {} {}",
                                COMMAND_TENANT,
                                COMMAND_METADATA,
                                COMMAND_LIST
                            );

                            pcli2::actions::tenants::list_tenant_metadata_fields(sub_matches)
                                .await?;
                            Ok(())
                        }
                        Some(("rename", sub_matches)) => {
                            trace!("Command: {} {} rename", COMMAND_TENANT, COMMAND_METADATA);
                            pcli2::actions::tenants::rename_tenant_metadata_field(sub_matches)
                                .await?;
                            Ok(())
                        }
                        Some((COMMAND_DELETE, sub_matches)) => {
                            trace!(
                                "Command: {} {} {}",
                                COMMAND_TENANT,
                                COMMAND_METADATA,
                                COMMAND_DELETE
                            );
                            pcli2::actions::tenants::delete_tenant_metadata_field(sub_matches)
                                .await?;
                            Ok(())
                        }
                        Some(("assets", sub_matches)) => {
                            trace!("Command: {} {} assets", COMMAND_TENANT, COMMAND_METADATA);
                            pcli2::actions::tenants::list_assets_using_tenant_metadata_field(
                                sub_matches,
                            )
                            .await?;
                            Ok(())
                        }
                        Some(("coverage", sub_matches)) => {
                            trace!("Command: {} {} coverage", COMMAND_TENANT, COMMAND_METADATA);
                            pcli2::actions::tenants::tenant_metadata_coverage(sub_matches).await?;
                            Ok(())
                        }
                        Some(("missing", sub_matches)) => {
                            trace!("Command: {} {} missing", COMMAND_TENANT, COMMAND_METADATA);
                            pcli2::actions::tenants::list_assets_without_metadata(sub_matches)
                                .await?;
                            Ok(())
                        }
                        _ => Err(CliError::UnsupportedSubcommand(extract_subcommand_name(
                            sub_matches,
                        ))),
                    }
                }
                _ => Err(CliError::UnsupportedSubcommand(extract_subcommand_name(
                    sub_matches,
                ))),
            }
        }
        // Folder resource commands
        Some((COMMAND_FOLDER, sub_matches)) => {
            trace!("Command: {}", COMMAND_FOLDER);

            match sub_matches.subcommand() {
                Some((COMMAND_LIST, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_FOLDER, COMMAND_LIST);

                    list_folders(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_GET, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_FOLDER, COMMAND_GET);

                    print_folder_details(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_CREATE, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_FOLDER, COMMAND_CREATE);

                    create_folder(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_DELETE, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_FOLDER, COMMAND_DELETE);

                    delete_folder(sub_matches).await?;
                    Ok(())
                }
                Some(("rename", sub_matches)) => {
                    trace!("Command: {} rename", COMMAND_FOLDER);

                    rename_folder(sub_matches).await?;
                    Ok(())
                }
                Some(("description", sub_matches)) => match sub_matches.subcommand() {
                    Some((COMMAND_GET, sub_matches)) => {
                        pcli2::actions::folders::get_folder_description(sub_matches).await
                    }
                    Some(("set", sub_matches)) => {
                        pcli2::actions::folders::set_folder_description(sub_matches).await
                    }
                    Some(("clear", sub_matches)) => {
                        pcli2::actions::folders::clear_folder_description(sub_matches).await
                    }
                    _ => Err(CliError::UnsupportedSubcommand(extract_subcommand_name(
                        sub_matches,
                    ))),
                },
                Some(("move", sub_matches)) => {
                    trace!("Command: {} move", COMMAND_FOLDER);

                    move_folder(sub_matches).await?;
                    Ok(())
                }
                Some(("resolve", sub_matches)) => {
                    trace!("Command: {} resolve", COMMAND_FOLDER);

                    resolve_folder(sub_matches).await?;
                    Ok(())
                }
                Some(("download", sub_matches)) => {
                    trace!("Command: {} download", COMMAND_FOLDER);

                    download_folder(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_MATCH, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_FOLDER, COMMAND_MATCH);
                    geometric_match_folder(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_PART_MATCH, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_FOLDER, COMMAND_PART_MATCH);
                    part_match_folder(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_VISUAL_MATCH, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_FOLDER, COMMAND_VISUAL_MATCH);
                    visual_match_folder(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_DEPENDENCIES, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_FOLDER, COMMAND_DEPENDENCIES);
                    print_folder_dependencies(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_UPLOAD, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_FOLDER, COMMAND_UPLOAD);
                    upload_folder(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_THUMBNAIL, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_FOLDER, COMMAND_THUMBNAIL);
                    download_folder_thumbnails(sub_matches).await?;
                    Ok(())
                }
                _ => Err(CliError::UnsupportedSubcommand(extract_subcommand_name(
                    sub_matches,
                ))),
            }
        }
        // Asset commands
        Some((COMMAND_ASSET, sub_matches)) => {
            trace!("Command: {}", COMMAND_ASSET);

            match sub_matches.subcommand() {
                Some((COMMAND_GET, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_GET);
                    print_asset(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_DEPENDENCIES, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_DEPENDENCIES);

                    print_asset_dependencies(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_DEPENDENCY_DIFF, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_DEPENDENCY_DIFF);

                    compare_asset_dependencies(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_CREATE, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_CREATE);
                    create_asset(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_LIST, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_LIST);
                    list_assets(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_COUNTS, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_COUNTS);
                    count_assets(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_FULL_INVENTORY, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_FULL_INVENTORY);
                    inventory(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_CREATE_BATCH, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_CREATE_BATCH);
                    create_asset_batch(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_DOWNLOAD, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_DOWNLOAD);
                    download_asset(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_DELETE, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_DELETE);
                    delete_asset(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_MATCH, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_MATCH);
                    geometric_match_asset(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_PART_MATCH, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_PART_MATCH);
                    part_match_asset(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_VISUAL_MATCH, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_VISUAL_MATCH);
                    visual_match_asset(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_TEXT_MATCH, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_TEXT_MATCH);
                    text_match(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_SIMILARITY, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_SIMILARITY);
                    asset_similarity(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_METADATA, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_METADATA);

                    match sub_matches.subcommand() {
                        Some((COMMAND_CREATE, sub_matches)) => {
                            trace!(
                                "Command: {} {} {}",
                                COMMAND_ASSET,
                                COMMAND_METADATA,
                                COMMAND_CREATE
                            );
                            update_asset_metadata(sub_matches).await?;
                            Ok(())
                        }
                        Some((COMMAND_GET, sub_matches)) => {
                            trace!(
                                "Command: {} {} {}",
                                COMMAND_ASSET,
                                COMMAND_METADATA,
                                COMMAND_GET
                            );
                            print_asset_metadata(sub_matches).await?;
                            Ok(())
                        }
                        Some((COMMAND_DELETE, sub_matches)) => {
                            trace!(
                                "Command: {} {} {}",
                                COMMAND_ASSET,
                                COMMAND_METADATA,
                                COMMAND_DELETE
                            );
                            delete_asset_metadata(sub_matches).await?;
                            Ok(())
                        }
                        Some((COMMAND_INFERENCE, sub_matches)) => {
                            trace!(
                                "Command: {} {} {}",
                                COMMAND_ASSET,
                                COMMAND_METADATA,
                                COMMAND_INFERENCE
                            );
                            metadata_inference(sub_matches).await?;
                            Ok(())
                        }
                        Some(("create-batch", sub_matches)) => {
                            trace!(
                                "Command: {} {} create-batch",
                                COMMAND_ASSET,
                                COMMAND_METADATA
                            );
                            create_asset_metadata_batch(sub_matches).await?;
                            Ok(())
                        }
                        _ => Err(CliError::UnsupportedSubcommand(extract_subcommand_name(
                            sub_matches,
                        ))),
                    }
                }
                Some((COMMAND_THUMBNAIL, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_THUMBNAIL);
                    download_asset_thumbnail(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_REPROCESS, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_REPROCESS);
                    reprocess_asset(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_DIAGNOSE, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_DIAGNOSE);
                    diagnose_asset(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_MOVE, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_MOVE);
                    move_asset(sub_matches).await?;
                    Ok(())
                }
                Some((COMMAND_RESOLVE_DEPENDENCY, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_ASSET, COMMAND_RESOLVE_DEPENDENCY);
                    resolve_asset_dependency(sub_matches).await?;
                    Ok(())
                }
                _ => Err(CliError::UnsupportedSubcommand(extract_subcommand_name(
                    sub_matches,
                ))),
            }
        }
        // Authentication commands
        Some((COMMAND_AUTH, sub_matches)) => {
            match sub_matches.subcommand() {
                Some((COMMAND_LOGIN, sub_matches)) => {
                    trace!("Command: {} {}", COMMAND_AUTH, COMMAND_LOGIN);

                    let configuration = Configuration::load_or_create_default()?;

                    // Use the active environment name for keyring storage, fallback to "default" if no environment is set
                    let environment_name = configuration
                        .get_active_environment()
                        .unwrap_or_else(|| "default".to_string());

                    // Try to get client credentials from command line or stored values
                    #[allow(unused_mut)]
                    let mut keyring = Keyring::default();
                    // Resolve each credential from the command line, then the
                    // keyring, then an interactive prompt (terminal sessions
                    // only). Prompting keeps secrets out of shell history.
                    let client_id = match sub_matches.get_one::<String>(PARAMETER_CLIENT_ID) {
                        Some(id) => id.clone(),
                        None => {
                            // Try to get stored client ID. A stored *empty* value is
                            // treated as absent: it cannot authenticate, and passing it
                            // through produces an opaque `invalid_client` from the auth
                            // server that points the user at their credentials when the
                            // real problem is local state. Falling through to the prompt
                            // lets them fix it in place.
                            match keyring.get(&environment_name, "client-id".to_string()) {
                                Ok(Some(stored_id)) if !stored_id.trim().is_empty() => stored_id,
                                _ => match prompt_for_credential("Client ID", false) {
                                    Some(id) => id,
                                    None => {
                                        return Err(CliError::MissingRequiredArgument(
                                            PARAMETER_CLIENT_ID.to_string(),
                                        ));
                                    }
                                },
                            }
                        }
                    };

                    let client_secret = match sub_matches.get_one::<String>(PARAMETER_CLIENT_SECRET)
                    {
                        Some(secret) => secret.clone(),
                        None => {
                            // Try to get stored client secret. Empty means absent, for
                            // the same reason as the client ID above.
                            match keyring.get(&environment_name, "client-secret".to_string()) {
                                Ok(Some(stored_secret)) if !stored_secret.trim().is_empty() => {
                                    stored_secret
                                }
                                _ => match prompt_for_credential("Client secret", true) {
                                    Some(secret) => secret,
                                    None => {
                                        return Err(CliError::MissingRequiredArgument(
                                            PARAMETER_CLIENT_SECRET.to_string(),
                                        ));
                                    }
                                },
                            }
                        }
                    };

                    let auth_client = AuthClient::new_with_configuration(
                        client_id.clone(),
                        client_secret.clone(),
                        &configuration,
                    );

                    // The credentials are only stored once the auth server has accepted
                    // them. They used to be written first, so a mistyped secret replaced a
                    // working one even though the login then failed.
                    match auth_client.get_access_token().await {
                        Ok(token) => {
                            // Store the client credentials so they're available for token refresh
                            let client_id_result = keyring.put(
                                &environment_name,
                                "client-id".to_string(),
                                client_id.clone(),
                            );
                            let client_secret_result = keyring.put(
                                &environment_name,
                                "client-secret".to_string(),
                                client_secret.clone(),
                            );

                            if client_id_result.is_err() || client_secret_result.is_err() {
                                error_utils::report_error_with_remediation(
                                    &CliError::SecurityError(String::from(
                                        "Failed to store client credentials",
                                    )),
                                    &[
                                        "Check that your system's keyring service is running",
                                        "Try logging in again with 'pcli2 auth login'",
                                    ],
                                );
                                return Err(CliError::AlreadyReported(PcliExitCode::AuthError));
                            }

                            // Store the access token
                            let token_result =
                                keyring.put(&environment_name, "access-token".to_string(), token);

                            if token_result.is_ok() {
                                Ok(())
                            } else {
                                error_utils::report_error_with_remediation(
                                    &CliError::SecurityError(String::from(
                                        "Failed to store access token",
                                    )),
                                    &[
                                        "Check that your system's keyring service is running",
                                        "Try logging in again with 'pcli2 auth login'",
                                    ],
                                );
                                Err(CliError::AlreadyReported(PcliExitCode::AuthError))
                            }
                        }
                        Err(e) => {
                            error_utils::report_error_with_remediation(
                                &format!("Login failed: {}", e),
                                &[
                                    "Verify your client ID and client secret are correct",
                                    "Check your internet connection",
                                    "Ensure your credentials have not expired",
                                ],
                            );
                            Err(CliError::AlreadyReported(PcliExitCode::AuthError))
                        }
                    }
                }
                Some((COMMAND_LOGOUT, _)) => {
                    trace!("Executing logout command");

                    let configuration = Configuration::load_or_create_default()?;
                    // Use the active environment name for keyring storage, fallback to "default" if no environment is set
                    let environment_name = configuration
                        .get_active_environment()
                        .unwrap_or_else(|| "default".to_string());

                    #[allow(unused_mut)]
                    let mut keyring = Keyring::default();
                    match keyring.delete(&environment_name, "access-token".to_string()) {
                        Ok(()) => Ok(()),
                        Err(e) => {
                            error_utils::report_error_with_remediation(
                                &format!("Error deleting access token: {}", e),
                                &[
                                    "Check that your system's keyring service is running",
                                    "Try logging in again with 'pcli2 auth login'",
                                ],
                            );
                            Err(CliError::AlreadyReported(PcliExitCode::AuthError))
                        }
                    }
                }
                Some((COMMAND_GET, sub_matches)) => {
                    trace!("Executing auth token get command");

                    // Get format parameters directly from sub_matches since auth commands don't have metadata flag
                    let format_str_owned =
                        if let Some(format_val) = sub_matches.get_one::<String>(PARAMETER_FORMAT) {
                            format_val.clone()
                        } else {
                            "json".to_string()
                        };
                    let format_str = &format_str_owned;

                    let with_headers = sub_matches.get_flag(PARAMETER_HEADERS);
                    let pretty = sub_matches.get_flag(PARAMETER_PRETTY);
                    pcli2::format_utils::warn_about_noop_format_flags(sub_matches, format_str);
                    // Note: auth commands don't have metadata flag

                    let format_options = OutputFormatOptions {
                        with_metadata: false, // No metadata for auth
                        with_headers,
                        pretty,
                    };

                    let format = OutputFormat::from_string_with_options(format_str, format_options)
                        .map_err(CliError::FormattingError)?;

                    let configuration = Configuration::load_or_create_default()?;
                    // Use the active environment name for keyring storage, fallback to "default" if no environment is set
                    let environment_name = configuration
                        .get_active_environment()
                        .unwrap_or_else(|| "default".to_string());

                    // Try to get access token from keyring
                    #[allow(unused_mut)]
                    let mut keyring = Keyring::default();
                    match keyring.get(&environment_name, "access-token".to_string()) {
                        Ok(Some(token)) => {
                            // Create a simple struct to hold the token for formatting
                            #[derive(serde::Serialize)]
                            struct TokenResponse {
                                access_token: String,
                            }

                            let token_response = TokenResponse {
                                access_token: token,
                            };

                            // Format the response based on the requested format
                            match format {
                                OutputFormat::Json(options) => {
                                    let json_output = if options.pretty {
                                        serde_json::to_string_pretty(&token_response)
                                    } else {
                                        serde_json::to_string(&token_response)
                                    };
                                    match json_output {
                                        Ok(json) => pcli2::format::print_output(&json),
                                        Err(e) => {
                                            return Err(CliError::FormattingError(
                                                FormattingError::JsonSerializationError(e),
                                            ))
                                        }
                                    }
                                }
                                OutputFormat::Csv(options) => {
                                    let mut wtr = csv::Writer::from_writer(vec![]);

                                    if options.with_headers {
                                        if let Err(e) = wtr.serialize(("ACCESS_TOKEN",)) {
                                            return Err(CliError::FormattingError(
                                                FormattingError::CsvError(e),
                                            ));
                                        }
                                    }

                                    if let Err(e) = wtr.serialize((&token_response.access_token,)) {
                                        return Err(CliError::FormattingError(
                                            FormattingError::CsvError(e),
                                        ));
                                    }

                                    let data = match wtr.into_inner() {
                                        Ok(data) => data,
                                        Err(e) => {
                                            return Err(CliError::FormattingError(
                                                FormattingError::CsvIntoInnerError(Box::new(e)),
                                            ))
                                        }
                                    };
                                    let csv_output = match pcli2::format::csv_text(data) {
                                        Ok(csv_str) => csv_str,
                                        Err(e) => {
                                            return Err(CliError::FormattingError(
                                                FormattingError::Utf8Error(e),
                                            ))
                                        }
                                    };
                                    pcli2::format::print_output(&csv_output);
                                }
                                OutputFormat::Tree(_) => {
                                    // For tree format, just print the token
                                    println!("{}", token_response.access_token);
                                }
                            }
                            Ok(())
                        }
                        Ok(None) => {
                            error_utils::report_error_with_remediation(
                                &"No access token found. Please login first.",
                                &[
                                    "Log in with 'pcli2 auth login'",
                                    "Verify your credentials are correct",
                                ],
                            );
                            Err(CliError::AlreadyReported(PcliExitCode::AuthError))
                        }
                        Err(e) => Err(CliError::SecurityError(format!(
                            "Error retrieving access token: {}",
                            e
                        ))),
                    }
                }
                Some((COMMAND_CLEAR_TOKEN, _)) => {
                    trace!("Executing auth clear-token command");

                    let configuration = Configuration::load_or_create_default()?;
                    // Use the active environment name for keyring storage, fallback to "default" if no environment is set
                    let environment_name = configuration
                        .get_active_environment()
                        .unwrap_or_else(|| "default".to_string());

                    #[allow(unused_mut)]
                    let mut keyring = Keyring::default();

                    // Try to get the current token to see if one exists
                    match keyring.get(&environment_name, "access-token".to_string()) {
                        Ok(Some(_token)) => {
                            // Token exists, try to delete it
                            match keyring.delete(&environment_name, "access-token".to_string()) {
                                Ok(()) => {
                                    println!("Access token cleared successfully");
                                    Ok(())
                                }
                                Err(e) => {
                                    error_utils::report_error_with_remediation(
                                        &format!("Error deleting access token: {}", e),
                                        &[
                                            "Check that your system's keyring service is running",
                                            "Try logging in again with 'pcli2 auth login'",
                                        ],
                                    );
                                    Err(CliError::AlreadyReported(PcliExitCode::AuthError))
                                }
                            }
                        }
                        Ok(None) => {
                            // No token exists, which is fine
                            println!("No access token found to clear");
                            Ok(())
                        }
                        Err(e) => {
                            error_utils::report_error_with_remediation(
                                &format!("Error checking for access token: {}", e),
                                &[
                                    "Check that your system's keyring service is running",
                                    "Try logging in again with 'pcli2 auth login'",
                                ],
                            );
                            Err(CliError::AlreadyReported(PcliExitCode::AuthError))
                        }
                    }
                }
                Some((command_name, _sub_matches)) if command_name == COMMAND_EXPIRATION => {
                    trace!("Executing auth expiration command");

                    let configuration = Configuration::load_or_create_default()?;
                    // Use the active environment name for keyring storage, fallback to "default" if no environment is set
                    let environment_name = configuration
                        .get_active_environment()
                        .unwrap_or_else(|| "default".to_string());

                    // Try to get access token from keyring
                    #[allow(unused_mut)]
                    let mut keyring = Keyring::default();
                    match keyring.get(&environment_name, "access-token".to_string()) {
                        Ok(Some(token)) => {
                            // Decode the JWT token to get expiration information
                            match decode_jwt_expiration(&token) {
                                Ok(expiration_info) => {
                                    // Print plain text output
                                    println!(
                                        "Expiration Time: {}",
                                        expiration_info.expiration_datetime
                                    );
                                    println!(
                                        "Time Remaining: {}",
                                        expiration_info.time_remaining_formatted
                                    );
                                    Ok(())
                                }
                                Err(e) => {
                                    error_utils::report_error_with_remediation(
                                        &format!("Error decoding token expiration: {}", e),
                                        &[
                                            "The token might not be a valid JWT",
                                            "Check that your token is properly formatted",
                                            "Try logging in again with 'pcli2 auth login'",
                                        ],
                                    );
                                    Err(CliError::AlreadyReported(PcliExitCode::AuthError))
                                }
                            }
                        }
                        Ok(None) => {
                            error_utils::report_error_with_remediation(
                                &"No access token found. Please login first.",
                                &[
                                    "Log in with 'pcli2 auth login'",
                                    "Verify your credentials are correct",
                                ],
                            );
                            Err(CliError::AlreadyReported(PcliExitCode::AuthError))
                        }
                        Err(e) => Err(CliError::SecurityError(format!(
                            "Error retrieving access token: {}",
                            e
                        ))),
                    }
                }
                _ => Err(CliError::UnsupportedSubcommand(extract_subcommand_name(
                    sub_matches,
                ))),
            }
        }
        // Configuration commands
        Some((COMMAND_CONFIG, sub_matches)) => {
            trace!("Executing config command");
            match sub_matches.subcommand() {
                Some((COMMAND_GET, sub_matches)) => {
                    trace!("Executing config get command");
                    match sub_matches.subcommand() {
                        Some(("path", _)) => {
                            let path = Configuration::get_default_configuration_file_path()?;
                            let path = path.into_os_string().into_string()
                                .map_err(|_| CliError::ConfigurationError(
                                    pcli2::configuration::ConfigurationError::FailedToFindConfigurationDirectory))?;
                            println!("{}", path);
                            Ok(())
                        }
                        _ => {
                            // Get format parameters with precedence: 1) explicit --format, 2) PCLI2_FORMAT env var, 3) default "json"
                            let format_str_owned = if let Some(format_val) =
                                sub_matches.get_one::<String>(PARAMETER_FORMAT).filter(|_| {
                                    // A default value also answers get_one; only a value the user
                                    // typed should beat PCLI2_FORMAT.
                                    sub_matches.value_source(PARAMETER_FORMAT)
                                        == Some(clap::parser::ValueSource::CommandLine)
                                }) {
                                format_val.clone()
                            } else {
                                // Format was not explicitly provided by user, check environment variable first
                                if let Ok(env_format) = std::env::var("PCLI2_FORMAT") {
                                    env_format
                                } else {
                                    // Use default value
                                    "json".to_string()
                                }
                            };
                            let format_str = &format_str_owned;

                            let with_headers = sub_matches.get_flag(PARAMETER_HEADERS);
                            let pretty = sub_matches.get_flag(PARAMETER_PRETTY);
                            pcli2::format_utils::warn_about_noop_format_flags(
                                sub_matches,
                                format_str,
                            );
                            // Note: config commands don't have metadata flag

                            let format_options = OutputFormatOptions {
                                with_metadata: false, // No metadata for config
                                with_headers,
                                pretty,
                            };

                            let format =
                                OutputFormat::from_string_with_options(format_str, format_options)
                                    .map_err(CliError::FormattingError)?;

                            let configuration = Configuration::load_or_create_default()?;
                            match configuration.format(&format) {
                                Ok(output) => {
                                    pcli2::format::print_output(&output);
                                    Ok(())
                                }
                                Err(e) => Err(CliError::FormattingError(e)),
                            }
                        }
                    }
                }
                Some((COMMAND_EXPORT, sub_matches)) => {
                    trace!("Executing config export command");
                    let path = sub_matches.get_one::<PathBuf>(PARAMETER_OUTPUT).ok_or(
                        CliError::MissingRequiredArgument(PARAMETER_OUTPUT.to_string()),
                    )?;
                    let configuration = Configuration::load_or_create_default()?;
                    configuration.save(path)?;
                    Ok(())
                }
                Some((COMMAND_IMPORT, sub_matches)) => {
                    trace!("Executing config import command");
                    let path = sub_matches.get_one::<PathBuf>(PARAMETER_INPUT).ok_or(
                        CliError::MissingRequiredArgument(PARAMETER_INPUT.to_string()),
                    )?;
                    // Never implemented: say so instead of exiting 0 having done nothing.
                    debug!("config import requested for: {:?}", path);
                    Err(CliError::ActionError(
                        pcli2::actions::CliActionError::BusinessLogicError(
                            "'config import' is not implemented. Add environments with 'pcli2 env add', or copy the file over the path shown by 'pcli2 config get path'."
                                .to_string(),
                        ),
                    ))
                }
                Some(("validate", sub_matches)) => {
                    trace!("Executing config validate command");

                    let test_api = sub_matches.get_flag("api");
                    let verbose = sub_matches.get_flag("verbose");

                    let mut validation_passed = true;
                    let mut messages: Vec<(String, bool)> = Vec::new(); // (message, passed)

                    // Check 1: Configuration file exists and is valid
                    match Configuration::load_or_create_default() {
                        Ok(config) => {
                            messages.push(("Configuration file is valid".to_string(), true));

                            // Check 2: Environments configured
                            let envs = config.list_environments();
                            if envs.is_empty() {
                                messages.push(("No environments configured".to_string(), false));
                                validation_passed = false;
                            } else {
                                messages.push((
                                    format!("{} environment(s) configured", envs.len()),
                                    true,
                                ));

                                if verbose {
                                    for env in &envs {
                                        messages.push((format!("  - {}", env), true));
                                    }
                                }
                            }

                            // Check 3: Active environment set
                            let active_env = config.get_active_environment();
                            if let Some(ref active_env_name) = active_env {
                                messages.push((
                                    format!("Active environment: {}", active_env_name),
                                    true,
                                ));
                            } else {
                                messages.push((
                                    "No active environment set (using defaults)".to_string(),
                                    true,
                                ));
                            }

                            // Check 4: Active tenant set
                            if let Some(_active_tenant) = config.get_active_tenant_uuid() {
                                messages.push(("Active tenant: configured".to_string(), true));
                            } else {
                                messages.push(("No saved tenant. A sole enabled tenant is selected automatically.".to_string(), true));
                            }

                            // Check 5: API connectivity (optional)
                            if test_api {
                                if verbose {
                                    println!("Testing API connectivity...");
                                }

                                let env_name = active_env.unwrap_or_else(|| "default".to_string());
                                match pcli2::keyring::Keyring::default()
                                    .get(&env_name, "access-token".to_string())
                                {
                                    Ok(Some(_token)) => {
                                        // Try to make a simple API call
                                        match pcli2::physna_v3::PhysnaApiClient::try_default() {
                                            Ok(mut api) => {
                                                // Try to list tenants as a connectivity test
                                                let progress = pcli2::terminal::spinner(
                                                    "Testing API connectivity...",
                                                );
                                                let tenants_result = api.list_tenants().await;
                                                progress.finish_and_clear();
                                                if let Ok(tenants) = tenants_result {
                                                    if config.get_active_tenant_uuid().is_none() {
                                                        let count = tenants
                                                            .iter()
                                                            .filter(|t| t.user_enabled)
                                                            .count();
                                                        if count != 1 {
                                                            let hint = if count == 0 {
                                                                "No enabled tenants. Check account access."
                                                            } else {
                                                                "Multiple enabled tenants. Run 'pcli2 tenant use'."
                                                            };
                                                            messages
                                                                .push((hint.to_string(), false));
                                                            validation_passed = false;
                                                        }
                                                    }
                                                    if tenants.is_empty() {
                                                        messages.push((
                                                            "API connectivity: OK (no tenants)"
                                                                .to_string(),
                                                            true,
                                                        ));
                                                    } else {
                                                        messages.push((format!("API connectivity: OK ({} tenant(s) accessible)", tenants.len()), true));
                                                    }
                                                } else {
                                                    messages.push(("API connectivity: Failed (cannot access tenants)".to_string(), false));
                                                    validation_passed = false;
                                                }
                                            }
                                            Err(e) => {
                                                messages.push((
                                                    format!("API connectivity: Failed ({})", e),
                                                    false,
                                                ));
                                                validation_passed = false;
                                            }
                                        }
                                    }
                                    Ok(None) => {
                                        messages.push((
                                            "API connectivity: Skipped (no access token)"
                                                .to_string(),
                                            false,
                                        ));
                                        validation_passed = false;
                                    }
                                    Err(e) => {
                                        messages.push((
                                            format!(
                                                "API connectivity: Skipped (keyring error: {})",
                                                e
                                            ),
                                            false,
                                        ));
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            messages.push((format!("Configuration file error: {}", e), false));
                            validation_passed = false;
                        }
                    }

                    // Print results
                    if verbose {
                        println!("Configuration Validation Results:");
                        println!("================================");
                        for (message, passed) in &messages {
                            let status = if *passed { "✓" } else { "✗" };
                            println!("{} {}", status, message);
                        }
                        println!();
                    }

                    if validation_passed {
                        println!("✓ Configuration validation passed");
                        Ok(())
                    } else {
                        println!("✗ Configuration validation failed");
                        // The exit code *is* the result of this command.
                        Err(CliError::AlreadyReported(PcliExitCode::ConfigError))
                    }
                }
                _ => Err(CliError::UnsupportedSubcommand(extract_subcommand_name(
                    sub_matches,
                ))),
            }
        }
        Some(("api", sub_matches)) => {
            trace!("Command: api");
            pcli2::actions::api::run(sub_matches).await
        }
        Some(("doctor", sub_matches)) => {
            trace!("Command: doctor");
            pcli2::actions::doctor::run(sub_matches).await
        }
        Some(("completions", sub_matches)) => {
            trace!("Command: completions");

            let shell =
                sub_matches
                    .get_one::<String>("shell")
                    .ok_or(CliError::MissingRequiredArgument(
                        "shell is required".to_string(),
                    ))?;

            // Generate completions for the specified shell
            pcli2::actions::completions::generate_completions(shell)?;
            Ok(())
        }
        Some(("man", sub_matches)) => {
            trace!("Command: man");

            let output_dir = sub_matches
                .get_one::<std::path::PathBuf>("output-dir")
                .cloned()
                .unwrap_or_else(|| std::path::PathBuf::from("."));

            let count = pcli2::actions::man::generate_man_pages(&output_dir)?;
            println!("Wrote {} man page(s) to '{}'", count, output_dir.display());
            Ok(())
        }
        Some(("catalog", sub_matches)) => {
            trace!("Command: catalog");

            pcli2::commands::catalog::execute_catalog_command(sub_matches).await?;
            Ok(())
        }
        Some(("report", sub_matches)) => {
            trace!("Command: report");

            pcli2::commands::report::execute_report_command(sub_matches).await?;
            Ok(())
        }
        Some(("user", sub_matches)) => {
            trace!("Command: user");

            pcli2::commands::user::execute_user_command(sub_matches).await?;
            Ok(())
        }
        Some(("environment", sub_matches)) => {
            trace!("Command: environment");

            pcli2::commands::environment::execute_environment_command(sub_matches).await?;
            Ok(())
        }
        Some(("cache", sub_matches)) => {
            trace!("Command: cache");

            match sub_matches.subcommand() {
                Some(("clear", clear_sub_matches)) => {
                    trace!("Command: cache clear");
                    clear_cache(clear_sub_matches).await?;
                    Ok(())
                }
                _ => Err(CliError::UnsupportedSubcommand(extract_subcommand_name(
                    sub_matches,
                ))),
            }
        }
        _ => Err(CliError::UnsupportedSubcommand(String::from("unknown"))),
    }
}
