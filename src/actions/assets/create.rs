//! Create asset functionality.
//!
//! This module provides functionality for creating and uploading assets,
//! including batch operations and metadata management.

use crate::{
    actions::assets::metadata_batch_csv::{
        parse_batch_csv, BatchAssetRef, BatchCsvFormat, BatchEntry,
    },
    actions::CliActionError,
    commands::params::{
        PARAMETER_CONTINUE_ON_ERROR, PARAMETER_DELETE_IF_EMPTY, PARAMETER_FOLDER_PATH,
        PARAMETER_FOLDER_UUID, PARAMETER_INPUT, PARAMETER_OVERRIDE, PARAMETER_PATH,
        PARAMETER_RESTORE_METADATA, PARAMETER_UUID,
    },
    configuration::Configuration,
    error::CliError,
    error_utils,
    format::OutputFormatter,
    metadata::convert_single_metadata_to_json_value,
    model::{Asset, AssetList},
    param_utils::get_format_parameter_value,
    param_utils::get_tenant,
    physna_v3::{ApiError, PhysnaApiClient, TryDefault},
};
use clap::ArgMatches;
use indicatif::{ProgressBar, ProgressStyle};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use tracing::{debug, trace, warn};

/// Cache for asset metadata during batch processing to avoid repeated API calls
struct AssetMetadataCache {
    cache: HashMap<String, Asset>,
}

impl AssetMetadataCache {
    fn new() -> Self {
        Self {
            cache: HashMap::new(),
        }
    }

    fn get(&self, key: &str) -> Option<&Asset> {
        self.cache.get(key)
    }

    fn insert(&mut self, key: String, asset: Asset) {
        self.cache.insert(key, asset);
    }
}

/// Convert a string value to JSON type
/// For batch operations, we keep all values as strings to avoid type conflicts
/// The API will validate and return clear errors if there's a type mismatch
///
/// # Arguments
/// * `value` - The string value to convert
/// * `_existing_type` - Optional existing field type (currently ignored)
///
/// # Returns
/// JSON value (always String for safety)
fn convert_string_to_json_type(value: &str, _existing_type: Option<&str>) -> Value {
    // Handle empty string - represents "delete" operation
    if value.is_empty() {
        return Value::Null;
    }

    // Keep as string to avoid type conflicts
    // The API handles type validation and provides clear error messages
    Value::String(value.to_string())
}

/// Whether two file names share an extension, ignoring case. Two names without
/// an extension count as sharing one. The replace-in-place endpoint requires
/// the new file's extension to match the asset's path.
fn same_extension(existing_name: &str, new_name: &str) -> bool {
    let ext = |name: &str| {
        std::path::Path::new(name)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
    };
    ext(existing_name) == ext(new_name)
}

// Clap checks dependencies and conflicts before any network or filesystem work.
fn collection_fields(args: &ArgMatches) -> Vec<(&'static str, String)> {
    [
        ("collection-id", "collectionId"),
        ("collection-key", "collectionKey"),
        ("collection-name", "collectionName"),
        ("collection-tags", "collectionTags"),
    ]
    .into_iter()
    .filter_map(|(flag, field)| {
        args.get_one::<String>(flag)
            .map(|value| (field, value.clone()))
    })
    .collect()
}

/// Create a single asset by uploading a file.
///
/// This function handles the "asset create" command, uploading a file
/// to the Physna API and creating a new asset.
///
/// # Arguments
///
/// * `sub_matches` - The command-line argument matches containing the command parameters
///
/// # Returns
///
/// * `Ok(())` - If the asset was created successfully
/// * `Err(CliError)` - If an error occurred during the creation
pub async fn create_asset(sub_matches: &ArgMatches) -> Result<(), CliError> {
    trace!("Executing file upload...");

    let configuration = Configuration::load_or_create_default()?;
    let mut api = PhysnaApiClient::try_default()?;
    let tenant = get_tenant(&mut api, sub_matches, &configuration).await?;

    let format = get_format_parameter_value(sub_matches).await;
    let folder_uuid_param = sub_matches.get_one::<uuid::Uuid>(PARAMETER_FOLDER_UUID);
    let folder_path_param = sub_matches.get_one::<String>(PARAMETER_FOLDER_PATH);

    // The destination as the server knows it (see resolve_upload_destination).
    let (folder_uuid, folder_path) = crate::actions::utils::resolve_upload_destination(
        &mut api,
        &tenant,
        folder_uuid_param,
        folder_path_param,
    )
    .await?;

    let file_path = sub_matches
        .get_one::<PathBuf>(PARAMETER_INPUT)
        .ok_or(CliError::MissingRequiredArgument("file".to_string()))?;

    // Extract filename from path for use in asset path construction
    let file_name = file_path
        .file_name()
        .ok_or_else(|| CliError::MissingRequiredArgument("Invalid file path".to_string()))?
        .to_str()
        .ok_or_else(|| CliError::MissingRequiredArgument("Invalid file name".to_string()))?
        .to_string();

    let asset_path = crate::actions::utils::asset_path_for(&folder_path, &file_name);

    debug!("Creating asset with path: {}", asset_path);

    let override_flag = sub_matches.get_flag(PARAMETER_OVERRIDE);
    let restore_metadata = sub_matches.get_flag(PARAMETER_RESTORE_METADATA);
    let dry_run = sub_matches.get_flag(crate::commands::params::PARAMETER_DRY_RUN);

    // With --override, find the asset the file would replace. Only "absent" means
    // absent: a network or session failure used to be read as "does not exist",
    // after which the plain upload hit a 409. Read-only, so a dry run may do it.
    let existing = if override_flag {
        // Keep a UUID destination unambiguous even if two folders share a name.
        let parent = (!folder_uuid.is_nil()).then_some(&folder_uuid);
        api.list_assets_by_parent_folder_uuid(&tenant.uuid, parent)
            .await?
            .unique_asset(&file_name, &asset_path)?
            .cloned()
    } else {
        None
    };

    // Report and stop without uploading anything when --dry-run is given
    if dry_run {
        match &existing {
            Some(existing) if same_extension(&existing.name(), &file_name) => println!(
                "Dry run: would replace the file of existing asset '{}' (UUID {}) in place with '{}'",
                asset_path,
                existing.uuid(),
                file_path.display()
            ),
            Some(existing) => println!(
                "Dry run: would delete existing asset '{}' (UUID {}) and upload '{}'",
                asset_path,
                existing.uuid(),
                file_path.display()
            ),
            None => println!(
                "Dry run: would upload '{}' as asset '{}'",
                file_path.display(),
                asset_path
            ),
        }
        return Ok(());
    }

    // Check the local file before anything destructive happens. With --override the
    // existing asset may be deleted before the new one is uploaded, and the API layer
    // only validates the file at upload time - so a mistyped filename used to delete
    // the remote asset and then fail with "Path not found", with no way to get it back.
    if !file_path.is_file() {
        return Err(ApiError::PathNotFound(file_path.to_string_lossy().into_owned()).into());
    }

    // Uploads go through the upload variant of the client (same token and renewal
    // state; the upload timeout when one is configured). Lookups and the delete
    // below stay on `api`.
    let mut upload_api = api.for_upload_operations();

    let asset = match existing {
        // The asset exists and the new file has the same extension: replace the
        // file in place. The asset keeps its UUID, path and metadata and is
        // re-indexed. Nothing is deleted, so a failure here leaves the tenant as
        // it was. (The lookup is by the full path, so the extension always
        // matches in practice; the check guards the delete below all the same.)
        Some(existing) if same_extension(&existing.name(), &file_name) => {
            crate::format_utils::warn_if_given(
                sub_matches,
                PARAMETER_RESTORE_METADATA,
                "the server keeps the asset's metadata when its file is replaced in place",
            );
            debug!(
                "Asset already exists at path '{}', --override specified, replacing its file in place",
                asset_path
            );
            upload_api
                .replace_asset_file(&tenant.uuid, &existing.uuid(), file_path)
                .await?
        }
        // A different extension cannot be replaced in place: delete and upload,
        // as --override always did.
        Some(existing) => {
            debug!(
                "Asset already exists at path '{}', --override specified, deleting and re-uploading",
                asset_path
            );

            let saved_metadata = if restore_metadata {
                let metadata: HashMap<String, serde_json::Value> = existing
                    .metadata()
                    .map(|m| {
                        m.keys()
                            .filter_map(|k| {
                                m.get(k)
                                    .map(|v| (k.clone(), serde_json::Value::String(v.clone())))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if metadata.is_empty() {
                    debug!("No metadata found on existing asset to restore");
                    None
                } else {
                    debug!("Saved {} metadata fields for restoration", metadata.len());
                    Some(metadata)
                }
            } else {
                None
            };

            let deleted_uuid = existing.uuid().to_string();
            api.delete_asset(&tenant.uuid.to_string(), &deleted_uuid)
                .await?;

            // From here on a failure leaves the tenant without the asset. Say so
            // explicitly, and print the metadata that was captured for restoration so
            // it can be re-applied by hand.
            let report_loss = |error: &dyn std::fmt::Display| {
                eprintln!(
                    "The existing asset {} at '{}' was deleted for --override, but uploading '{}' failed: {}",
                    deleted_uuid,
                    asset_path,
                    file_path.display(),
                    error
                );
                if let Some(metadata) = saved_metadata.as_ref() {
                    match serde_json::to_string_pretty(metadata) {
                        Ok(json) => {
                            eprintln!("Metadata captured from the deleted asset:\n{}", json)
                        }
                        Err(_) => {
                            eprintln!("Metadata captured from the deleted asset: {:?}", metadata)
                        }
                    }
                }
            };

            const MAX_RETRIES: u32 = 5;
            const INITIAL_DELAY_MS: u64 = 500;

            let mut created_asset = None;
            for attempt in 0..=MAX_RETRIES {
                match upload_api
                    .create_asset_with_metadata(
                        &tenant.uuid,
                        file_path,
                        &asset_path,
                        &folder_uuid,
                        saved_metadata.as_ref(),
                    )
                    .await
                {
                    Ok(asset) => {
                        if attempt > 0 {
                            debug!("Asset creation succeeded on retry attempt {}", attempt);
                        }
                        created_asset = Some(asset);
                        break;
                    }
                    Err(ApiError::ConflictError(_)) if attempt < MAX_RETRIES => {
                        let delay = INITIAL_DELAY_MS * 2u64.pow(attempt);
                        warn!(
                            "Conflict on attempt {} of {} — the previous asset may still be deleting. Retrying in {}ms...",
                            attempt + 1,
                            MAX_RETRIES + 1,
                            delay
                        );
                        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                    }
                    Err(e) => {
                        report_loss(&e);
                        return Err(e.into());
                    }
                }
            }

            match created_asset {
                Some(asset) => asset,
                None => {
                    let error = ApiError::ConflictError(
                        "Asset conflict persisted after delete during --override. The server may still be processing the deletion.".to_string(),
                    );
                    report_loss(&error);
                    return Err(error.into());
                }
            }
        }
        None => {
            upload_api
                .upload_asset(
                    &tenant.uuid,
                    file_path,
                    &asset_path,
                    None,
                    &collection_fields(sub_matches),
                )
                .await?
        }
    };

    crate::format::print_output(&asset.format(format)?);

    Ok(())
}

/// Create multiple assets in batch from a glob pattern.
///
/// This function handles the "asset create-batch" command, uploading multiple files
/// matching a glob pattern to the Physna API.
///
/// # Arguments
///
/// * `sub_matches` - The command-line argument matches containing the command parameters
///
/// # Returns
///
/// * `Ok(())` - If the assets were created successfully
/// * `Err(CliError)` - If an error occurred during the creation
pub async fn create_asset_batch(sub_matches: &ArgMatches) -> Result<(), CliError> {
    trace!("Executing \"create asset batch\" command...");

    let glob_pattern = sub_matches
        .get_one::<String>(PARAMETER_INPUT)
        .ok_or(CliError::MissingRequiredArgument("--input".to_string()))?
        .clone();
    let concurrent_param = sub_matches.get_one::<usize>("concurrent").unwrap_or(&5);
    let concurrent = *concurrent_param;
    let show_progress = crate::terminal::show_progress(sub_matches);

    let configuration = Configuration::load_or_create_default()?;
    let mut api = PhysnaApiClient::try_default()?;
    let tenant = get_tenant(&mut api, sub_matches, &configuration).await?;

    let format = get_format_parameter_value(sub_matches).await;
    let folder_uuid_param = sub_matches.get_one::<uuid::Uuid>(PARAMETER_FOLDER_UUID);
    let folder_path_param = sub_matches.get_one::<String>(PARAMETER_FOLDER_PATH);

    let (folder_uuid, folder_path) = crate::actions::utils::resolve_upload_destination(
        &mut api,
        &tenant,
        folder_uuid_param,
        folder_path_param,
    )
    .await?;

    // Report and stop without uploading anything when --dry-run is given
    if sub_matches.get_flag(crate::commands::params::PARAMETER_DRY_RUN) {
        let mut paths = crate::physna_v3::expand_upload_paths(&glob_pattern)
            .map_err(CliError::PhysnaExtendedApiError)?;
        paths.sort();
        if paths.is_empty() {
            println!("Dry run: no files match '{}'", glob_pattern);
            return Ok(());
        }
        println!(
            "Dry run: would upload {} file(s) to folder '{}':",
            paths.len(),
            folder_path
        );
        for path in &paths {
            println!("  {}", path.display());
        }
        return Ok(());
    }

    let mut paths = crate::physna_v3::expand_upload_paths(&glob_pattern)
        .map_err(CliError::PhysnaExtendedApiError)?;
    let total_matched = paths.len();

    // --skip-existing is what makes an interrupted batch re-runnable: the server
    // is asked once which of the target paths already hold an asset, and every
    // such file is left out. (This used to list the whole folder; the check is
    // now one request per 1000 files and does not read the folder at all.)
    let skip_existing = sub_matches.get_flag(crate::commands::params::PARAMETER_SKIP_EXISTING);
    let mut skipped = 0usize;
    if skip_existing && !paths.is_empty() {
        let file_name_of = |path: &std::path::Path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let requested: Vec<String> = paths
            .iter()
            .map(|path| crate::actions::utils::asset_path_for(&folder_path, &file_name_of(path)))
            .collect();
        let existing = api
            .find_existing_asset_paths(&tenant.uuid, &requested)
            .await?;
        paths.retain(|path| {
            let name = file_name_of(path);
            let keep =
                !existing.contains(&crate::actions::utils::asset_path_for(&folder_path, &name));
            if !keep {
                skipped += 1;
                eprintln!("Skipping existing asset: {}", name);
            }
            keep
        });
    }

    crate::asset_limit::warn_before_upload(&mut api, &tenant.uuid, &tenant.name, paths.len()).await;

    let outcome = api
        .upload_batch(
            &tenant.uuid,
            paths,
            (Some(folder_path.as_str()), Some(&folder_uuid)),
            concurrent,
            show_progress,
            collection_fields(sub_matches),
        )
        .await?;

    let succeeded = outcome.assets.len();
    let failed = outcome.failures.len();
    if succeeded > 0 {
        crate::format::print_output(&AssetList::from(outcome.assets).format(format)?);
    }
    if skipped > 0 {
        eprintln!(
            "Skipped {} of {} file(s) that already exist in '{}'",
            skipped, total_matched, folder_path
        );
    }
    // Every failure is named. These used to go to the debug log only, so a run
    // that lost 40 of 500 files printed the 460 successes and exited 0.
    for (path, error) in &outcome.failures {
        eprintln!("❌ Failed to upload '{}': {}", path.display(), error);
    }
    if failed > 0 {
        eprintln!(
            "Batch upload finished: {} uploaded, {} failed",
            succeeded, failed
        );
        return Err(CliError::ActionError(CliActionError::PartialFailure {
            failed,
            total: succeeded + failed,
            what: "upload(s)".to_string(),
        }));
    }

    Ok(())
}

/// Run an API call again when it fails for authentication, up to the threshold the
/// folder match commands use.
///
/// The client renews the token on a 401 by itself; what reaches here is a failed
/// renewal, and `refresh_token` reports every cause of that - a 503 or a rate limit
/// at the token endpoint as much as a revoked credential - as the same error. One of
/// those used to stop a ten-thousand-row batch on the spot. The call is simply made
/// again (each attempt tries a fresh renewal); a credential that is really dead fails
/// every attempt and the caller stops the run as before.
macro_rules! retry_on_auth_failure {
    ($call:expr) => {{
        let mut attempt: usize = 1;
        loop {
            match $call {
                Err(e)
                    if e.is_credential_failure()
                        && attempt
                            < crate::actions::assets::match_ops::CONSECUTIVE_AUTH_FAILURES_BEFORE_STOP =>
                {
                    debug!(
                        "Authentication failed ({}); retrying (attempt {} of {})",
                        e,
                        attempt + 1,
                        crate::actions::assets::match_ops::CONSECUTIVE_AUTH_FAILURES_BEFORE_STOP
                    );
                    tokio::time::sleep(std::time::Duration::from_secs(attempt as u64)).await;
                    attempt += 1;
                }
                other => break other,
            }
        }
    }};
}

/// Which write of a batch row failed.
enum BatchWriteStage {
    Delete,
    Update,
}

/// A row's metadata split into the fields to delete (empty values, present only
/// with --delete-if-empty) and the fields to set. Values stay JSON strings; the
/// coercion to each field's registered type happens in the client.
fn split_batch_metadata(
    raw_metadata: &HashMap<String, String>,
) -> (Vec<String>, HashMap<String, serde_json::Value>) {
    let mut fields_to_delete: Vec<String> = Vec::new();
    let mut typed_metadata: HashMap<String, serde_json::Value> = HashMap::new();
    for (field_name, raw_value) in raw_metadata {
        let json_value = convert_string_to_json_type(raw_value, None);
        if json_value.is_null() {
            fields_to_delete.push(field_name.clone());
        } else {
            typed_metadata.insert(field_name.clone(), json_value);
        }
    }
    fields_to_delete.sort();
    (fields_to_delete, typed_metadata)
}

/// Write one batch row: delete its emptied fields, then set the others.
async fn write_batch_row(
    api: &mut PhysnaApiClient,
    tenant_uuid: &uuid::Uuid,
    entry: &BatchEntry,
    asset: &crate::model::Asset,
    field_registry: &mut HashMap<String, String>,
) -> Result<(), (BatchWriteStage, ApiError)> {
    let (fields_to_delete, typed_metadata) = split_batch_metadata(&entry.metadata);
    if !fields_to_delete.is_empty() {
        let keys: Vec<&str> = fields_to_delete.iter().map(|s| s.as_str()).collect();
        retry_on_auth_failure!(
            api.delete_asset_metadata(
                &tenant_uuid.to_string(),
                &asset.uuid().to_string(),
                keys.clone()
            )
            .await
        )
        .map_err(|e| (BatchWriteStage::Delete, e))?;
    }
    if !typed_metadata.is_empty() {
        retry_on_auth_failure!(
            api.update_asset_metadata_with_registry(
                tenant_uuid,
                &asset.uuid(),
                &typed_metadata,
                Some(&entry.types),
                field_registry,
            )
            .await
        )
        .map_err(|e| (BatchWriteStage::Update, e))?;
    }
    Ok(())
}

/// Create metadata for multiple assets from a CSV file.
///
/// This function handles the "asset metadata create-batch" command, which creates or updates
/// metadata for multiple assets from a CSV file.
///
/// # Arguments
///
/// * `sub_matches` - The command-line argument matches containing the command parameters
///
/// # Returns
///
/// * `Ok(())` - If the metadata was created successfully
/// * `Err(CliError)` - If an error occurred during the creation
pub async fn create_asset_metadata_batch(sub_matches: &ArgMatches) -> Result<(), CliError> {
    trace!("Executing \"create asset metadata batch\" command...");

    let csv_file_path = sub_matches
        .get_one::<std::path::PathBuf>(PARAMETER_INPUT)
        .ok_or(CliError::MissingRequiredArgument("--input".to_string()))?;

    let show_progress = crate::terminal::show_progress(sub_matches);
    let continue_on_error = sub_matches.get_flag(PARAMETER_CONTINUE_ON_ERROR);
    let delete_if_empty = sub_matches.get_flag(PARAMETER_DELETE_IF_EMPTY);
    let requested_format = sub_matches
        .get_one::<String>("csv-format")
        .map(|s| BatchCsvFormat::from_arg(s))
        .unwrap_or(BatchCsvFormat::Auto);

    // Parse and validate the whole CSV file (classic vertical or UI
    // horizontal layout) before authenticating or making any API calls, so a
    // malformed file fails fast instead of half-applying.
    let file = std::fs::File::open(csv_file_path)?;
    let parsed =
        parse_batch_csv(file, requested_format, delete_if_empty).map_err(CliError::ActionError)?;

    debug!("Parsed batch CSV as {:?} format", parsed.format);
    for warning in &parsed.warnings {
        error_utils::report_warning(warning);
    }
    let entries = parsed.entries;

    let configuration = Configuration::load_or_create_default()?;
    let mut api = PhysnaApiClient::try_default()?;
    let tenant = get_tenant(&mut api, sub_matches, &configuration).await?;

    // Pre-flight token expiration check
    const TIME_PER_ASSET_SECONDS: u64 = 5;
    const SAFETY_MARGIN_SECONDS: u64 = 300;

    let time_remaining = api.get_token_time_remaining().unwrap_or(0);
    let estimated_time_needed = (entries.len() as u64) * TIME_PER_ASSET_SECONDS;

    if time_remaining > 0 && (time_remaining as u64) < estimated_time_needed + SAFETY_MARGIN_SECONDS
    {
        let time_remaining_min = time_remaining / 60;
        error_utils::report_warning(&format!(
            "Token expires in approximately {} minutes, but batch operation may take {} minutes. Token will be refreshed automatically if needed during processing.",
            time_remaining_min,
            (estimated_time_needed / 60).max(1)
        ));
    }

    // Create in-memory cache for asset metadata to avoid repeated API calls
    let mut asset_cache = AssetMetadataCache::new();

    // Process each asset
    let total_assets = entries.len();
    let mut success_count = 0;
    let mut failure_count = 0;
    let mut skipped_missing = 0;
    // One listing per distinct parent folder, and one registry fetch, for the
    // whole run. Both used to happen once per row: a 5,000-row batch into a
    // 10,000-asset folder was a quarter of a million requests.
    let mut folder_listings: std::collections::HashMap<String, Option<crate::model::AssetList>> =
        std::collections::HashMap::new();
    let mut field_registry = api.fetch_metadata_field_types(&tenant.uuid).await?;
    let mut auth_failure_occurred = false;
    // Tracked separately from a credential failure: the run stops for both, but
    // "re-authenticate" is useless advice when the session is fine and the account
    // simply may not write.
    let mut authorization_failure_occurred = false;
    // Under --continue-on-error the account-level explanation is given once; the
    // per-asset lines after it stay terse.
    let mut authorization_notice_shown = false;

    // Progress bar drawn on stderr. Unlike a hand-rolled "\r"-prefixed line, it
    // redraws cleanly instead of leaving stale characters behind when the next
    // asset path is shorter than the previous one.
    let progress_bar = if show_progress {
        let pb = ProgressBar::new(total_assets as u64);
        pb.set_style(
            ProgressStyle::default_bar()
                .template(
                    "{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} ({eta}) - {per_sec} {wide_msg}",
                )
                .unwrap()
                .progress_chars("#>-"),
        );
        Some(pb)
    } else {
        None
    };

    // Emit a diagnostic without corrupting the progress bar: suspend() clears
    // the bar, runs the print, then redraws the bar on a fresh line.
    let report = |msg: String, steps: &[&str]| match progress_bar.as_ref() {
        Some(pb) => pb.suspend(|| error_utils::report_error_with_remediation(&msg, steps)),
        None => error_utils::report_error_with_remediation(&msg, steps),
    };

    // Concise single-line warning (used for skipped rows in --continue-on-error
    // mode, where repeating the full remediation block per asset is noise).
    let warn = |msg: String| match progress_bar.as_ref() {
        Some(pb) => pb.suspend(|| error_utils::report_warning(&msg)),
        None => error_utils::report_warning(&msg),
    };

    // UUID rows are looked up a thousand at a time before the rows are walked;
    // one request per row used to double the requests of a UUID-keyed batch. A
    // UUID the batch lookup does not return is looked up on its own below, which
    // reports it exactly as before.
    let batch_uuids: Vec<uuid::Uuid> = entries
        .iter()
        .filter_map(|entry| match &entry.asset {
            BatchAssetRef::Uuid(uuid) => Some(*uuid),
            BatchAssetRef::Path(_) => None,
        })
        .collect();
    if !batch_uuids.is_empty() {
        match api.get_assets_batch(&tenant.uuid, &batch_uuids).await {
            Ok(assets) => {
                for asset in assets {
                    asset_cache.insert(asset.uuid().to_string(), asset);
                }
            }
            Err(e) => debug!(
                "Batch asset lookup failed; looking assets up one by one: {}",
                e
            ),
        }
    }

    // Phase 1: resolve every row's asset. Nothing is written until the rows to
    // write are known, so a row that cannot be resolved (without
    // --continue-on-error) stops the batch before its first write instead of
    // halfway through it.
    let mut to_write: Vec<(&BatchEntry, crate::model::Asset)> = Vec::with_capacity(entries.len());
    for entry in &entries {
        let asset_display = entry.asset.display();

        // Proactively refresh token if expiring soon
        const TOKEN_REFRESH_THRESHOLD_SECONDS: u64 = 120;
        if let Err(e) = api
            .refresh_token_if_expiring_soon(TOKEN_REFRESH_THRESHOLD_SECONDS)
            .await
        {
            debug!("Proactive token refresh failed: {}", e);
        }

        // Get the asset to read existing metadata types (use cache if available)
        let asset = match asset_cache.get(&asset_display) {
            Some(cached) => cached.clone(),
            None => {
                let lookup_result = retry_on_auth_failure!(match &entry.asset {
                    BatchAssetRef::Uuid(uuid) => api.get_asset_by_uuid(&tenant.uuid, uuid).await,
                    BatchAssetRef::Path(path) => {
                        asset_by_path_cached(&mut api, &tenant.uuid, path, &mut folder_listings)
                            .await
                    }
                });
                match lookup_result {
                    Ok(asset) => {
                        // Cache the asset for potential reuse
                        asset_cache.insert(asset_display.clone(), asset.clone());
                        asset
                    }
                    Err(e) => {
                        if e.is_credential_failure() {
                            auth_failure_occurred = true;
                            report(
                                format!("Authentication failed while looking up asset '{}': {}", asset_display, e),
                                &[
                                    "Your access token may have expired",
                                    "Try running 'pcli2 auth expiration' to check token status",
                                    "Re-authenticate with 'pcli2 auth login' and retry the batch operation",
                                ],
                            );
                            failure_count += 1;
                            break;
                        }

                        failure_count += 1;

                        // A lookup can fail for reasons other than the asset being
                        // absent - most often a permission denial on an asset the
                        // caller can see listed but not read. Calling that "not found"
                        // sends the user hunting for a path problem that is not there.
                        let missing = matches!(
                            e,
                            ApiError::NotFoundError(_)
                                | ApiError::PathNotFound(_)
                                | ApiError::FolderNotFound(_)
                                | ApiError::InvalidAssetPath(_)
                        );

                        // In continue-on-error mode a missing asset is expected and
                        // common, so emit a single concise line here and defer the
                        // detailed guidance to one summary at the end of the run.
                        if continue_on_error {
                            if missing {
                                skipped_missing += 1;
                                warn(format!("Skipped '{}' — asset not found", asset_display));
                            } else {
                                warn(format!(
                                    "Skipped '{}' — lookup failed: {}",
                                    asset_display, e
                                ));
                            }
                            if let Some(pb) = progress_bar.as_ref() {
                                pb.inc(1);
                            }
                            continue;
                        }

                        let remediation_steps: &[&str] = match &entry.asset {
                            BatchAssetRef::Uuid(_) => &[
                                "Verify the UUID in the 'id' column matches an existing asset in Physna",
                                "Check that the asset hasn't been deleted or re-uploaded (re-uploading changes the UUID)",
                                "Verify you're using the correct tenant for this asset",
                                "Or re-run with --continue-on-error to skip unresolvable assets",
                            ],
                            BatchAssetRef::Path(_) => &[
                                "Verify the asset path in your CSV file matches the actual asset path in Physna",
                                "Check that the asset hasn't been deleted from the system",
                                "Verify you're using the correct tenant for this asset",
                                "Check for path format mismatches (e.g., leading slash differences)",
                                "Verify the asset exists using 'pcli2 asset list --folder-path /' or similar command",
                                "Or re-run with --continue-on-error to skip unresolved paths",
                            ],
                        };
                        if missing {
                            report(
                                format!("Asset not found: '{}'", asset_display),
                                remediation_steps,
                            );
                        } else {
                            report(
                                format!("Could not look up asset '{}': {}", asset_display, e),
                                &[
                                    "Check that you have permission to access this asset",
                                    "Verify you're using the correct tenant for this asset",
                                    "Or re-run with --continue-on-error to skip assets that cannot be read",
                                ],
                            );
                        }

                        if let Some(pb) = progress_bar.as_ref() {
                            pb.finish_and_clear();
                        }
                        eprintln!(
                            "Batch operation stopped: {} successful, {} failed (use --continue-on-error to skip unresolvable asset paths)",
                            success_count, failure_count
                        );
                        return Err(CliError::PhysnaExtendedApiError(e));
                    }
                }
            }
        };

        to_write.push((entry, asset));
    }

    // Phase 2: register the fields no asset has yet, once each and in row order,
    // as the first row using each field used to. The writes below run
    // concurrently and must not race to create the same field.
    if !auth_failure_occurred {
        for (entry, _) in &to_write {
            let (_, typed_metadata) = split_batch_metadata(&entry.metadata);
            if !typed_metadata.is_empty() {
                api.register_missing_metadata_fields(
                    &tenant.uuid,
                    &typed_metadata,
                    Some(&entry.types),
                    &mut field_registry,
                )
                .await;
            }
        }
    }

    // Phase 3: write, `--concurrent` rows at a time. Results are taken in row
    // order, so messages, skips and stops read as they always did; a stop
    // cancels the writes still in flight.
    let concurrency = sub_matches
        .get_one::<usize>(crate::commands::params::PARAMETER_CONCURRENT)
        .copied()
        .unwrap_or(1)
        .max(1);
    let tenant_uuid = tenant.uuid;
    let rows_to_write = if auth_failure_occurred {
        Vec::new()
    } else {
        std::mem::take(&mut to_write)
    };
    use futures::StreamExt;
    let mut writes = futures::stream::iter(rows_to_write.into_iter().map(|(entry, asset)| {
        let mut api = api.clone();
        let mut registry = field_registry.clone();
        async move {
            let result =
                write_batch_row(&mut api, &tenant_uuid, entry, &asset, &mut registry).await;
            (entry, result)
        }
    }))
    .buffered(concurrency);

    while let Some((entry, result)) = writes.next().await {
        let asset_display = entry.asset.display();
        if let Some(pb) = progress_bar.as_ref() {
            pb.set_message(asset_display.clone());
            pb.inc(1);
        }
        match result {
            Ok(()) => success_count += 1,
            Err((BatchWriteStage::Delete, e)) => {
                // Authenticated, but not permitted. Physna has no per-asset
                // permissions - an account may write every asset or none - so this
                // will fail identically for everything left in the batch. Stopping
                // beats reporting the same thing N times, and the useful advice is
                // about the account's role, not about logging in again.
                if e.is_authorization_failure() {
                    failure_count += 1;

                    // --continue-on-error means what it says, so it wins here too.
                    // Every remaining write will fail identically - there are no
                    // per-asset permissions - so explain that once and then keep the
                    // per-asset lines terse, the same shape as any other skip.
                    if continue_on_error {
                        if !authorization_notice_shown {
                            authorization_notice_shown = true;
                            warn(
                                "Not permitted to modify assets in this tenant — writing metadata requires the Author role. \
                                 Continuing as requested; every remaining write will fail the same way."
                                    .to_string(),
                            );
                        }
                        warn(format!("Skipped '{}' — not permitted", asset_display));
                        continue;
                    }

                    authorization_failure_occurred = true;
                    report(
                        format!(
                            "Not permitted to modify assets in this tenant (while deleting metadata for '{}'): {}",
                            asset_display, e
                        ),
                        &[
                            "Writing metadata requires the Author role; a Viewer account can only read",
                            "Ask a tenant administrator to grant your account the Author role",
                            "Or verify you are targeting the intended tenant with --tenant",
                            "Or re-run with --continue-on-error to attempt every asset anyway",
                        ],
                    );
                    break;
                }

                if e.is_credential_failure() {
                    auth_failure_occurred = true;
                    report(
                        format!(
                            "Authentication failed while deleting metadata for asset '{}': {}",
                            asset_display, e
                        ),
                        &[
                            "Your access token may have expired",
                            "Try running 'pcli2 auth expiration' to check token status",
                            "Re-authenticate with 'pcli2 auth login' and retry the batch operation",
                        ],
                    );
                    failure_count += 1;
                    break;
                }
                failure_count += 1;

                if continue_on_error {
                    warn(format!(
                        "Skipped '{}' — metadata delete failed: {}",
                        asset_display, e
                    ));
                    continue;
                }

                report(
                    format!(
                        "Failed to delete metadata fields for asset '{}': {}",
                        asset_display, e
                    ),
                    &[
                        "Verify the metadata field names exist on this asset",
                        "Check that you have sufficient permissions to modify this asset",
                        "Or re-run with --continue-on-error to skip failing assets",
                    ],
                );
                if let Some(pb) = progress_bar.as_ref() {
                    pb.finish_and_clear();
                }
                eprintln!(
                    "Batch operation stopped: {} successful, {} failed",
                    success_count, failure_count
                );
                return Err(CliError::PhysnaExtendedApiError(e));
            }
            Err((BatchWriteStage::Update, e)) => {
                // Authenticated, but not permitted. Physna has no per-asset
                // permissions - an account may write every asset or none - so this
                // will fail identically for everything left in the batch. Stopping
                // beats reporting the same thing N times, and the useful advice is
                // about the account's role, not about logging in again.
                if e.is_authorization_failure() {
                    failure_count += 1;

                    // --continue-on-error means what it says, so it wins here too.
                    // Every remaining write will fail identically - there are no
                    // per-asset permissions - so explain that once and then keep the
                    // per-asset lines terse, the same shape as any other skip.
                    if continue_on_error {
                        if !authorization_notice_shown {
                            authorization_notice_shown = true;
                            warn(
                                "Not permitted to modify assets in this tenant — writing metadata requires the Author role. \
                                 Continuing as requested; every remaining write will fail the same way."
                                    .to_string(),
                            );
                        }
                        warn(format!("Skipped '{}' — not permitted", asset_display));
                        continue;
                    }

                    authorization_failure_occurred = true;
                    report(
                        format!(
                            "Not permitted to modify assets in this tenant (while updating metadata for '{}'): {}",
                            asset_display, e
                        ),
                        &[
                            "Writing metadata requires the Author role; a Viewer account can only read",
                            "Ask a tenant administrator to grant your account the Author role",
                            "Or verify you are targeting the intended tenant with --tenant",
                            "Or re-run with --continue-on-error to attempt every asset anyway",
                        ],
                    );
                    break;
                }

                if e.is_credential_failure() {
                    auth_failure_occurred = true;
                    report(
                        format!(
                            "Authentication failed while updating metadata for asset '{}': {}",
                            asset_display, e
                        ),
                        &[
                            "Your access token may have expired",
                            "Try running 'pcli2 auth expiration' to check token status",
                            "Re-authenticate with 'pcli2 auth login' and retry the batch operation",
                        ],
                    );
                    failure_count += 1;
                    break;
                }

                failure_count += 1;

                // In continue-on-error mode a per-asset failure (most often a
                // metadata type conflict) skips just this asset and the run
                // proceeds, mirroring how unresolved assets are handled.
                if continue_on_error {
                    warn(format!(
                        "Skipped '{}' — metadata update failed: {}",
                        asset_display, e
                    ));
                    continue;
                }

                let error_str = format!("{}", e);
                if error_str.contains("must be a") || error_str.contains("Metadata type mismatch") {
                    report(
                        format!("Type conflict for asset '{}': {}", asset_display, e),
                        &[
                            "The metadata field already exists with a different type",
                            "Delete the existing field first if you need to change its type",
                            "Or provide a value that matches the existing field type",
                            "Or re-run with --continue-on-error to skip conflicting assets",
                        ],
                    );
                } else {
                    report(
                        format!(
                            "Failed to update metadata for asset '{}': {}",
                            asset_display, e
                        ),
                        &[
                            "Verify metadata field names and values are valid",
                            "Check that you have sufficient permissions to modify this asset",
                            "Verify your network connectivity",
                            "Confirm the asset hasn't been deleted or modified recently",
                            "Or re-run with --continue-on-error to skip failing assets",
                        ],
                    );
                }
                if let Some(pb) = progress_bar.as_ref() {
                    pb.finish_and_clear();
                }
                eprintln!(
                    "Batch operation stopped: {} successful, {} failed",
                    success_count, failure_count
                );
                return Err(CliError::PhysnaExtendedApiError(e));
            }
        }
    }

    if let Some(pb) = progress_bar.as_ref() {
        pb.finish_and_clear();
    }

    if show_progress || failure_count > 0 {
        eprintln!(
            "Batch operation completed: {} successful, {} failed",
            success_count, failure_count
        );
    }

    // Detailed guidance for skipped rows is shown once here, rather than after
    // every skipped asset, to keep the per-asset output concise.
    if skipped_missing > 0 {
        eprintln!(
            "\n⚠️  {} asset(s) were skipped because they could not be resolved in this tenant.",
            skipped_missing
        );
        eprintln!("🔧 To resolve, verify that:");
        eprintln!("  1. The asset paths (and UUIDs, if present) in your CSV match actual assets in Physna");
        eprintln!("  2. You are targeting the correct tenant");
        eprintln!("  3. The assets have not been deleted, and paths match (e.g., leading slash)");
        eprintln!("  List existing paths with 'pcli2 asset list --folder-path /' to compare.");
    }

    if authorization_failure_occurred {
        return Err(CliError::SecurityError(
            "Batch operation stopped: this account is not permitted to modify assets in this tenant. Writing metadata requires the Author role.".to_string(),
        ));
    }

    if auth_failure_occurred {
        return Err(CliError::SecurityError(
            "Batch operation stopped due to authentication failure. Please re-authenticate and retry.".to_string(),
        ));
    }

    // --continue-on-error decides whether the run keeps going, not whether the
    // exit code tells the truth: a batch with failures is still a failed batch.
    if failure_count > 0 {
        return Err(CliError::ActionError(CliActionError::PartialFailure {
            failed: failure_count,
            total: success_count + failure_count,
            what: "metadata update(s)".to_string(),
        }));
    }

    Ok(())
}

/// Update an asset's metadata with the specified key-value pair.
///
/// This function handles the "asset metadata create" command, which adds or updates
/// metadata for a specific asset identified by either its UUID or path.
///
/// # Arguments
///
/// * `sub_matches` - The command-line argument matches containing the command parameters
///
/// # Returns
///
/// * `Ok(())` - If the metadata was updated successfully
/// * `Err(CliError)` - If an error occurred during the update
pub async fn update_asset_metadata(sub_matches: &ArgMatches) -> Result<(), CliError> {
    trace!("Execute \"asset metadata create\" command...");

    let configuration = Configuration::load_or_create_default()?;
    let mut api = PhysnaApiClient::try_default()?;
    let tenant = get_tenant(&mut api, sub_matches, &configuration).await?;

    let asset_uuid_param = sub_matches.get_one::<uuid::Uuid>(PARAMETER_UUID);
    let asset_path_param = sub_matches.get_one::<String>(PARAMETER_PATH);

    // Get metadata parameters from command line
    let metadata_name = sub_matches
        .get_one::<String>("name")
        .ok_or(CliError::MissingRequiredArgument("name".to_string()))?;
    let metadata_value = sub_matches
        .get_one::<String>("value")
        .ok_or(CliError::MissingRequiredArgument("value".to_string()))?;
    let metadata_type = sub_matches
        .get_one::<String>("type")
        .map(|s| s.as_str())
        .unwrap_or("text");

    // Convert the single metadata entry to JSON value using shared function
    let json_value =
        convert_single_metadata_to_json_value(metadata_name, metadata_value, metadata_type);

    // Create a HashMap with the single metadata entry
    // This hashmap represents the desired metadata fields to update
    let mut metadata: std::collections::HashMap<String, serde_json::Value> =
        std::collections::HashMap::new();
    metadata.insert(metadata_name.clone(), json_value);

    // The --type flag declares how the field should be registered if it does
    // not yet exist. For an existing field the registered type wins.
    let mut declared_types: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();
    declared_types.insert(metadata_name.clone(), metadata_type.to_string());

    // Resolve asset ID from either UUID parameter or path
    let asset = if let Some(uuid) = asset_uuid_param {
        api.get_asset_by_uuid(&tenant.uuid, uuid).await?
    } else if let Some(asset_path) = asset_path_param {
        // Get asset by path
        api.get_asset_by_path(&tenant.uuid, asset_path).await?
    } else {
        // This shouldn't happen due to our earlier check, but just in case
        return Err(CliError::MissingRequiredArgument(
            "Either asset UUID or path must be provided".to_string(),
        ));
    };

    // Update the asset's metadata with automatic registration of new keys
    api.update_asset_metadata_with_registration(
        &tenant.uuid,
        &asset.uuid(),
        &metadata,
        Some(&declared_types),
    )
    .await?;

    // No output on success (per requirements)

    Ok(())
}

/// Resolve an asset by path, listing each parent folder at most once per run.
async fn asset_by_path_cached(
    api: &mut PhysnaApiClient,
    tenant_uuid: &uuid::Uuid,
    asset_path: &str,
    listings: &mut std::collections::HashMap<String, Option<crate::model::AssetList>>,
) -> Result<crate::model::Asset, ApiError> {
    let (parent, name) = crate::model::split_remote_path(asset_path)
        .ok_or_else(|| ApiError::InvalidAssetPath(asset_path.to_owned()))?;
    if !listings.contains_key(&parent) {
        // A folder that does not exist is remembered as such (`None`). Each lookup
        // under it used to re-download the tenant's whole folder tree, so five
        // hundred rows under a mistyped folder meant five hundred full refreshes.
        let listing = match api
            .list_assets_by_parent_folder_path(tenant_uuid, &parent)
            .await
        {
            Ok(listing) => Some(listing),
            Err(ApiError::FolderNotFound(_)) | Err(ApiError::PathNotFound(_)) => None,
            Err(e) => return Err(e),
        };
        listings.insert(parent.clone(), listing);
    }
    let listing = listings[&parent]
        .as_ref()
        .ok_or_else(|| ApiError::FolderNotFound(parent.clone()))?;
    listing
        .unique_asset(&name, asset_path)?
        .cloned()
        .ok_or_else(|| ApiError::PathNotFound(asset_path.to_string()))
}

#[cfg(test)]
mod override_tests {
    use super::same_extension;

    #[test]
    fn extensions_compare_case_insensitively() {
        assert!(same_extension("part.stl", "part.STL"));
        assert!(same_extension("Part.Step", "other.step"));
    }

    #[test]
    fn a_different_extension_is_not_replaceable_in_place() {
        assert!(!same_extension("part.stl", "part.step"));
        assert!(!same_extension("part.stl", "part"));
    }

    #[test]
    fn names_without_an_extension_match_each_other() {
        assert!(same_extension("README", "NOTES"));
        assert!(same_extension(".hidden", ".other"));
    }
}
