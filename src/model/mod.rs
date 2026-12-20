//! Data models for the Physna CLI client.
//!
//! This module contains all the data structures used throughout the application,
//! including models for folders, assets, tenants, and API responses.
//!
//! The models follow a layered approach:
//! - API response models (e.g., AssetResponse, FolderResponse) - direct mapping from API JSON
//! - Internal models (e.g., Asset, Folder) - business logic models with additional functionality
//! - Collection models (e.g., AssetList, FolderList) - collections of individual models
//!
//! Formatting trait implementations (OutputFormatter, CsvRecordProducer, Formattable) are
//! located in the `crate::format::impls` module to separate formatting logic from data definitions.
//!
//! All models implement serialization/deserialization with serde and appropriate error handling.

use crate::format::{CsvRecordProducer, FormattingError, OutputFormat, OutputFormatter};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::HashMap;
use thiserror::Error;
use uuid::Uuid;

/// Error types that can occur when working with models
#[derive(Debug, Error)]
pub enum ModelError {
    /// Error when a required property value is missing
    #[error("missing property value {name:?}")]
    MissingPropertyValue { name: String },

    /// Error when serializing to JSON
    #[error("serialization error: {source}")]
    SerializationError {
        #[from]
        source: serde_json::Error,
    },

    /// Error when working with CSV
    #[error("CSV error: {msg}")]
    CsvError { msg: String },

    /// Error when working with IO
    #[error("IO error: {source}")]
    IoError {
        #[from]
        source: std::io::Error,
    },
}

/// Canonical spelling of a remote path. Only the exact UI root alias is special.
/// Local filesystem paths never go through this function.
pub fn normalize_path(path: impl AsRef<str>) -> String {
    let mut parts = path
        .as_ref()
        .trim()
        .split('/')
        .filter(|part| !part.is_empty())
        .peekable();
    if parts.peek() == Some(&"Home") {
        parts.next();
    }
    let mut normalized = String::new();
    for part in parts {
        normalized.push('/');
        normalized.push_str(part);
    }
    if normalized.is_empty() {
        normalized.push('/');
    }
    normalized
}

/// Remote paths have slash separators on all platforms. Never interpret dot
/// components, drive letters or backslashes as local navigation.
pub(crate) fn validate_remote_path(raw: &str) -> Result<(), String> {
    let mut parts = raw.trim().split('/').filter(|part| !part.is_empty());
    if parts.next() == Some("Home") && parts.next() == Some("Home") {
        return Err("Repeated /Home aliases are ambiguous. Use the UUID instead.".into());
    }
    if raw.trim().is_empty() || raw.trim().split('/').any(|part| matches!(part, "." | "..")) {
        return Err(
            "Provide a nonempty Physna path without . or .. components. Use / for root.".into(),
        );
    }
    Ok(())
}

pub(crate) fn split_remote_path(raw: &str) -> Option<(String, String)> {
    validate_remote_path(raw).ok()?;
    let path = normalize_path(raw);
    let (parent, name) = path.rsplit_once('/')?;
    if name.is_empty() {
        return None;
    }
    Some((
        if parent.is_empty() {
            "/".into()
        } else {
            parent.to_owned()
        },
        name.to_owned(),
    ))
}

/// True when `asset_path` refers to the folder itself or anything inside it.
///
/// Uses a path-component boundary rather than a bare string prefix:
/// `/proj-archive/part.stl` is NOT within `/proj`, even though the string
/// starts with it.
pub fn path_is_within_folder(asset_path: impl AsRef<str>, folder_path: impl AsRef<str>) -> bool {
    let folder = normalize_path(folder_path);
    let asset = normalize_path(asset_path);
    if folder == "/" {
        return true;
    }
    asset == folder
        || asset
            .strip_prefix(&folder)
            .is_some_and(|tail| tail.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_is_within_folder_respects_component_boundaries() {
        // Regression: `--exclusive` match filtering used a bare string prefix,
        // so a `/proj` filter leaked matches from sibling `/proj-archive`.
        assert!(path_is_within_folder("/proj/part.stl", "/proj"));
        assert!(!path_is_within_folder("/Proj/part.stl", "/proj"));
        assert!(path_is_within_folder("/proj/sub/part.stl", "/proj"));
        assert!(path_is_within_folder("/proj", "/proj"));
        assert!(!path_is_within_folder("/proj-archive/part.stl", "/proj"));
        assert!(!path_is_within_folder("/proj2/part.stl", "/proj"));
        // Root contains everything.
        assert!(path_is_within_folder("/anything/part.stl", "/"));
        // Paths without leading slashes normalize consistently.
        assert!(path_is_within_folder("proj/part.stl", "/proj/"));
    }

    #[test]
    fn remote_components_are_portable() {
        assert_eq!(
            split_remote_path("/Home//Pièces/試作.STL"),
            Some(("/Pièces".into(), "試作.STL".into()))
        );
        assert_eq!(
            split_remote_path("Part.stl"),
            Some(("/".into(), "Part.stl".into()))
        );
        assert_eq!(split_remote_path("/Home"), None);
        assert_eq!(split_remote_path("Home/Home/file.stl"), None);
        assert_eq!(split_remote_path("/A/../part.stl"), None);
    }

    #[test]
    fn test_normalize_path_basic_cases() {
        assert_eq!(normalize_path("/myroot/mysub/more/"), "/myroot/mysub/more");
        assert_eq!(normalize_path("myroot/mysub/more"), "/myroot/mysub/more");
        assert_eq!(
            normalize_path("/HOME/myroot/mysub/more/"),
            "/HOME/myroot/mysub/more"
        );
        assert_eq!(normalize_path("/HOME"), "/HOME");
        assert_eq!(normalize_path("////"), "/");
    }

    #[test]
    fn test_normalize_path_consecutive_slashes() {
        assert_eq!(
            normalize_path("/myroot//mysub///more/"),
            "/myroot/mysub/more"
        );
        assert_eq!(normalize_path("Root//Folder"), "/Root/Folder");
        assert_eq!(
            normalize_path("//double//slash//test"),
            "/double/slash/test"
        );
        assert_eq!(normalize_path("///"), "/");
        assert_eq!(normalize_path(""), "/");
    }

    #[test]
    fn test_normalize_path_home_handling() {
        assert_eq!(normalize_path("/HOME"), "/HOME");
        assert_eq!(normalize_path("/home"), "/home");
        assert_eq!(normalize_path("/HOME/"), "/HOME");
        assert_eq!(normalize_path("/home/"), "/home");
        assert_eq!(normalize_path("/HOME/test"), "/HOME/test");
        assert_eq!(normalize_path("/home/test"), "/home/test");
        assert_eq!(normalize_path("/HOME/test/"), "/HOME/test");
        assert_eq!(normalize_path("/home/test/"), "/home/test");

        // Case variants are ordinary names.
        assert_eq!(normalize_path("/HoMe"), "/HoMe");
        assert_eq!(normalize_path("/hOmE/test"), "/hOmE/test");
    }

    #[test]
    fn test_normalize_path_edge_cases() {
        assert_eq!(normalize_path("/"), "/");
        assert_eq!(normalize_path(""), "/");
        assert_eq!(normalize_path("   "), "/");
        assert_eq!(normalize_path("   /   "), "/");
        assert_eq!(normalize_path("   /test/   "), "/test");
        assert_eq!(normalize_path("test"), "/test");
        assert_eq!(normalize_path("test/"), "/test");
        assert_eq!(normalize_path("/test"), "/test");
        assert_eq!(normalize_path("/////test"), "/test");
        assert_eq!(normalize_path("test/////"), "/test");
    }

    #[test]
    fn test_normalize_path_trailing_slashes() {
        assert_eq!(normalize_path("/test/"), "/test");
        assert_eq!(normalize_path("/test//"), "/test");
        assert_eq!(normalize_path("/test///"), "/test");
        assert_eq!(normalize_path("test/"), "/test");
        assert_eq!(normalize_path("test//"), "/test");
        assert_eq!(normalize_path("test///"), "/test");
    }

    #[test]
    fn test_normalize_path_leading_slashes() {
        assert_eq!(normalize_path("//test"), "/test");
        assert_eq!(normalize_path("///test"), "/test");
        assert_eq!(normalize_path("////test"), "/test");
        assert_eq!(normalize_path("/////test"), "/test");
    }
}

mod assets;
mod catalog;
mod dependencies;
mod folders;
mod reports;
mod search;
mod text_search;
mod usage;

pub use assets::*;
pub use catalog::*;
pub use dependencies::*;
pub use folders::*;
pub use reports::*;
pub use search::*;
pub use text_search::*;
pub use usage::*;

#[cfg(test)]
mod unknown_enum_value_tests {
    use super::*;

    #[test]
    fn a_value_added_by_the_api_reads_as_unknown_instead_of_failing() {
        assert_eq!(
            serde_json::from_str::<JobStatus>(r#""QUEUED""#).unwrap(),
            JobStatus::Unknown
        );
        assert_eq!(
            serde_json::from_str::<ReportType>(r#""MOLD""#).unwrap(),
            ReportType::Unknown
        );
        assert_eq!(
            serde_json::from_str::<DependencyStatus>(r#""ignored""#).unwrap(),
            DependencyStatus::Unknown
        );
        assert_eq!(
            serde_json::from_str::<FailureSource>(r#""viewer""#).unwrap(),
            FailureSource::Unknown
        );
        assert_eq!(
            serde_json::from_str::<FailureKind>(r#""partner""#).unwrap(),
            FailureKind::Unknown
        );
        assert_eq!(
            serde_json::from_str::<FailureDiagnosticsStatus>(r#""pending""#).unwrap(),
            FailureDiagnosticsStatus::Unknown
        );
        // Known values are unaffected.
        assert_eq!(
            serde_json::from_str::<JobStatus>(r#""RUNNING""#).unwrap(),
            JobStatus::Running
        );
        assert!(
            !JobStatus::Unknown.is_terminal(),
            "keep polling an unknown status"
        );
    }
}

#[cfg(test)]
mod deterministic_output_tests {
    use super::*;

    #[test]
    fn metadata_is_written_in_key_order() {
        let meta: HashMap<String, serde_json::Value> =
            ["Weight", "Material", "b", "A", "Finish", "material"]
                .iter()
                .map(|k| (k.to_string(), serde_json::json!(k)))
                .collect();
        let asset = AssetResponse {
            uuid: Uuid::nil(),
            tenant_id: Uuid::nil(),
            path: "/a.stl".into(),
            folder_id: None,
            asset_type: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
            state: String::new(),
            is_assembly: false,
            metadata: meta,
            parent_folder_id: None,
            details: None,
            part_twin_job_id: None,
            owner_id: None,
        };
        let json = serde_json::to_string(&asset).unwrap();
        let keys: Vec<&str> = [
            "\"A\"",
            "\"Finish\"",
            "\"Material\"",
            "\"Weight\"",
            "\"b\"",
            "\"material\"",
        ]
        .into_iter()
        .collect();
        let positions: Vec<usize> = keys.iter().map(|k| json.find(k).unwrap()).collect();
        assert!(positions.windows(2).all(|w| w[0] < w[1]), "{json}");
    }
}
