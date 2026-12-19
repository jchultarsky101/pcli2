//! Metadata operations functionality.
//!
//! This module provides functionality for metadata inference operations.

use crate::{
    actions::CliActionError,
    configuration::Configuration,
    error::CliError,
    param_utils::get_tenant,
    physna_v3::{PhysnaApiClient, TryDefault},
};
use clap::ArgMatches;
use tracing::trace;

/// Apply metadata inference from a reference asset to geometrically similar assets
///
/// This function finds geometrically similar assets to a reference asset and copies specified metadata fields
/// from the reference to the similar assets.
///
/// # Arguments
///
/// * `sub_matches` - The command line arguments
///
/// # Returns
///
/// * `Ok(())` - If the operation completed successfully
/// * `Err(CliError)` - If an error occurred during the operation
pub async fn metadata_inference(sub_matches: &ArgMatches) -> Result<(), CliError> {
    trace!("Executing metadata inference command...");

    let configuration = Configuration::load_or_create_default()?;
    let mut api = PhysnaApiClient::try_default()?;
    let tenant = get_tenant(&mut api, sub_matches, &configuration).await?;

    // Get the metadata field names to copy
    let metadata_names: Vec<String> = crate::actions::utils::split_list_values(
        sub_matches
            .get_many::<String>("inference_name")
            .ok_or_else(|| CliError::MissingRequiredArgument("name".to_string()))?
            .map(|s| s.to_string())
            .collect::<Vec<String>>(),
    );

    // Get threshold parameter
    let threshold = crate::actions::utils::threshold_from_args(sub_matches);

    // Get exclusive flag
    let exclusive = sub_matches.get_flag("exclusive");

    // --format, then PCLI2_FORMAT, then json. The inference result carries no
    // per-asset metadata columns, so that option is always off here.
    let format_params = crate::format_utils::FormatParams::from_args(sub_matches);
    let format_options = crate::format::OutputFormatOptions {
        with_metadata: false,
        ..format_params.format_options
    };
    let format = crate::format::OutputFormat::from_string_with_options_safe(
        &format_params.format_str,
        format_options.clone(),
    )
    .unwrap_or_else(|_| crate::format::OutputFormat::Json(format_options.clone()));

    let (reference_asset, siblings) = if let Some(id) = sub_matches.get_one::<uuid::Uuid>("uuid") {
        let source = api.asset_response_by_uuid(&tenant.uuid, id).await?;
        let siblings = if exclusive {
            let parent = source.folder_id.or(source.parent_folder_id);
            let listing = api
                .list_assets_by_parent_folder_uuid(&tenant.uuid, parent.as_ref())
                .await?;
            if listing.get(id).is_none() {
                return Err(CliError::InvalidArgument(
                    "Cannot verify the reference asset's parent folder. No metadata was changed."
                        .into(),
                ));
            }
            Some(listing)
        } else {
            None
        };
        (source.into(), siblings)
    } else {
        let path = sub_matches
            .get_one::<String>("path")
            .ok_or_else(|| CliError::MissingRequiredArgument("path or uuid".into()))?;
        let (asset, listing) = api.asset_with_listing(&tenant.uuid, path).await?;
        (asset, exclusive.then_some(listing))
    };
    let asset_path = reference_asset.path();

    // Check if the reference asset has any of the requested metadata fields BEFORE performing expensive geometric search
    let reference_metadata = reference_asset.metadata();
    let mut metadata = std::collections::HashMap::new();
    let mut available_fields = Vec::new();
    if let Some(asset_metadata) = reference_metadata {
        for field_name in &metadata_names {
            if let Some(value) = asset_metadata.get(field_name) {
                metadata.insert(field_name.clone(), serde_json::Value::String(value.clone()));
                available_fields.push(field_name.clone());
            }
        }
    }

    // Fail fast if no requested fields exist in the reference asset
    if available_fields.is_empty() {
        return Err(CliError::from(CliActionError::MissingRequiredArgument(
            format!(
                "Reference asset '{}' has no metadata fields matching: {:?}",
                asset_path, metadata_names
            ),
        )));
    }

    // Only perform expensive geometric search if we know we have fields to copy
    let search_results = api
        .geometric_search(&tenant.uuid, &reference_asset.uuid(), threshold, &[])
        .await?;

    let dry_run = sub_matches.get_flag(crate::commands::params::PARAMETER_DRY_RUN);
    let mut targets = Vec::new();

    for match_result in search_results.matches {
        // The reference asset matches itself at 100%; copying its own
        // metadata onto itself is a no-op that inflates the updated count.
        if match_result.asset.uuid == reference_asset.uuid() {
            continue;
        }

        // Search paths are display data. Only a UUID in the source folder
        // listing may receive metadata in exclusive mode.
        if siblings
            .as_ref()
            .is_some_and(|list| list.get(&match_result.asset.uuid).is_none())
        {
            continue;
        }

        targets.push(match_result.asset);
    }

    if !dry_run {
        for target in &targets {
            api.update_asset_metadata_with_registration(
                &tenant.uuid,
                &target.uuid,
                &metadata,
                None,
            )
            .await?;
        }
    }

    // Create a response structure to output the results. `fields_copied`
    // reports the fields that were actually copied (present on the reference
    // asset), not everything that was requested.
    let response = if dry_run {
        serde_json::json!({
            "dry_run": true,
            "reference_asset_path": asset_path,
            "reference_asset_uuid": reference_asset.uuid(),
            "threshold": threshold,
            "fields_requested": metadata_names,
            "fields_to_copy": available_fields,
            "assets_updated": 0,
            "planned_assets": targets.iter().map(|asset| serde_json::json!({
                "uuid": asset.uuid, "path": asset.path
            })).collect::<Vec<_>>()
        })
    } else {
        serde_json::json!({
            "reference_asset_path": asset_path,
            "reference_asset_uuid": reference_asset.uuid(),
            "threshold": threshold,
            "fields_requested": metadata_names,
            "fields_copied": available_fields,
            "assets_updated": targets.len(),
            "updated_assets": targets.iter().map(|asset| (&asset.path, &metadata)).collect::<Vec<_>>()
        })
    };

    match format {
        crate::format::OutputFormat::Json(options) => {
            if options.pretty {
                println!("{}", serde_json::to_string_pretty(&response)?);
            } else {
                println!("{}", serde_json::to_string(&response)?);
            }
        }
        crate::format::OutputFormat::Csv(options) => {
            // For CSV output, create a simple table
            let mut wtr = csv::Writer::from_writer(vec![]);

            if options.with_headers {
                if let Err(e) = wtr.serialize([
                    "REFERENCE_ASSET_PATH",
                    "CANDIDATE_ASSET_PATH",
                    "FIELD_NAME",
                    "FIELD_VALUE",
                    "THRESHOLD",
                ]) {
                    return Err(CliError::from(CliActionError::FormattingError(
                        crate::format::FormattingError::CsvError(e),
                    )));
                }
            }

            for target in &targets {
                for (field_name, field_value) in &metadata {
                    if let Err(e) = wtr.serialize([
                        &asset_path, // REFERENCE_ASSET_PATH - the reference asset path
                        &target.path,
                        field_name,                         // FIELD_NAME
                        field_value.as_str().unwrap_or(""), // FIELD_VALUE
                        &threshold.to_string(),             // THRESHOLD
                    ]) {
                        return Err(CliError::from(CliActionError::FormattingError(
                            crate::format::FormattingError::CsvError(e),
                        )));
                    }
                }
            }

            let data = match wtr.into_inner() {
                Ok(data) => data,
                Err(e) => {
                    return Err(CliError::from(CliActionError::FormattingError(
                        crate::format::FormattingError::CsvIntoInnerError(Box::new(e)),
                    )));
                }
            };
            let csv_string = match crate::format::csv_text(data) {
                Ok(s) => s,
                Err(e) => {
                    return Err(CliError::from(CliActionError::FormattingError(
                        crate::format::FormattingError::Utf8Error(e),
                    )));
                }
            };
            crate::format::print_output(&csv_string);
        }
        _ => {
            // Default to JSON
            if format_options.pretty {
                println!("{}", serde_json::to_string_pretty(&response)?);
            } else {
                println!("{}", serde_json::to_string(&response)?);
            }
        }
    }

    Ok(())
}
