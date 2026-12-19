//! List assets functionality.
//!
//! This module provides functionality for listing assets in folders.

use crate::{
    commands::params::PARAMETER_FOLDER_PATH,
    configuration::Configuration,
    error::CliError,
    format::OutputFormatter,
    param_utils::{get_format_parameter_value, get_tenant},
    physna_v3::{PhysnaApiClient, TryDefault},
};
use clap::ArgMatches;
use tracing::trace;
use uuid::Uuid;

/// List assets in a folder or tenant.
///
/// This function handles the "asset list" command, retrieving assets
/// from the Physna API based on the provided parameters.
///
/// # Arguments
///
/// * `sub_matches` - The command-line argument matches containing the command parameters
///
/// # Returns
///
/// * `Ok(())` - If the assets were listed successfully
/// * `Err(CliError)` - If an error occurred during the listing
pub async fn list_assets(sub_matches: &ArgMatches) -> Result<(), CliError> {
    trace!("Listing assets...");

    let format = get_format_parameter_value(sub_matches).await;
    let configuration = Configuration::load_default()?;
    let mut api = PhysnaApiClient::try_default()?;
    let tenant = get_tenant(&mut api, sub_matches, &configuration).await?;
    let is_recursive = sub_matches.get_flag("recursive");

    // Check if reload flag is set to clear the cache
    let reload_cache = sub_matches.get_flag(crate::commands::params::PARAMETER_RELOAD);
    if reload_cache {
        trace!("Reload flag set, clearing folder cache before listing assets...");
        crate::folder_cache::FolderCache::invalidate(&tenant.uuid.to_string()).unwrap_or_else(
            |e| {
                tracing::debug!("Failed to invalidate folder cache: {}", e);
            },
        );
    }

    let folder = match (
        sub_matches.get_one::<Uuid>(crate::commands::params::PARAMETER_FOLDER_UUID),
        sub_matches.get_one::<String>(PARAMETER_FOLDER_PATH),
    ) {
        (None, None) if is_recursive => {
            return Err(CliError::MissingRequiredArgument(
                "Specify a folder path or UUID with --recursive".into(),
            ))
        }
        (None, None) => None,
        (uuid, path) => {
            crate::actions::folders::resolve_folder_target(&mut api, &tenant, uuid, path)
                .await?
                .uuid()
        }
    };
    let assets = if is_recursive {
        api.list_assets_in_subtree(&tenant.uuid, folder, |_, _, _| {})
            .await?
    } else {
        api.list_assets_by_parent_folder_uuid(&tenant.uuid, folder.as_ref())
            .await?
    };
    crate::format::print_output(&assets.format(format)?);
    Ok(())
}
