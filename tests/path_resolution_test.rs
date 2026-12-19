//! Remote names are case-sensitive even on case-insensitive local filesystems.
mod common;
use common::{asset_json, MockCli};
use uuid::Uuid;

#[test]
fn wrong_case_and_ambiguous_folders_never_delete() {
    for names in [vec!["Parts"], vec!["parts", "parts"]] {
        let mut cli = MockCli::new();
        let folders: Vec<_> = names
            .into_iter()
            .map(|name| (Uuid::new_v4(), name, None))
            .collect();
        let _tree = cli.folders(&folders);
        let deletes = cli
            .server
            .mock("DELETE", mockito::Matcher::Any)
            .expect(0)
            .create();
        let out = cli
            .cmd()
            .args(["folder", "delete", "--folder-path", "/parts", "--yes"])
            .output()
            .unwrap();
        deletes.assert();
        assert!(!out.status.success(), "{out:?}");
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            error.contains(if folders.len() == 1 {
                "Parts"
            } else {
                "ambiguous"
            }),
            "{error}"
        );
    }
}

#[test]
fn distinct_siblings_resolve_by_exact_name_in_either_order() {
    for reverse in [false, true] {
        let mut cli = MockCli::new();
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let mut folders = [(a, "Parts", None), (b, "parts", None)];
        if reverse {
            folders.reverse();
        }
        let _tree = cli.folders(&folders);
        let upper = cli.assets_in(
            Some(a),
            &[asset_json(Uuid::new_v4(), "Parts/A.stl", "finished", false)],
        );
        let lower = cli.assets_in(
            Some(b),
            &[asset_json(Uuid::new_v4(), "parts/B.stl", "finished", false)],
        );
        for (path, file) in [("/Home//Parts/", "A.stl"), ("parts", "B.stl")] {
            let out = cli
                .cmd()
                .args(["asset", "list", "--folder-path", path])
                .output()
                .unwrap();
            assert!(
                out.status.success() && String::from_utf8_lossy(&out.stdout).contains(file),
                "{out:?}"
            );
        }
        upper.assert();
        lower.assert();
    }
}

#[test]
fn ambiguous_and_wrong_case_assets_never_delete() {
    for names in [vec!["Part.STL"], vec!["part.stl", "part.stl"]] {
        let mut cli = MockCli::new();
        let id = Uuid::new_v4();
        let _tree = cli.folders(&[(id, "Parts", None)]);
        let items: Vec<_> = names
            .iter()
            .map(|name| asset_json(Uuid::new_v4(), &format!("Parts/{name}"), "finished", false))
            .collect();
        let assets = cli.assets_in(Some(id), &items);
        let deletes = cli
            .server
            .mock("DELETE", mockito::Matcher::Any)
            .expect(0)
            .create();
        let out = cli
            .cmd()
            .args(["asset", "delete", "--path", "/Home/Parts/part.stl", "--yes"])
            .output()
            .unwrap();
        assets.assert();
        deletes.assert();
        assert_eq!(out.status.code(), Some(67), "{out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(if names.len() == 1 {
                "not found"
            } else {
                "ambiguous"
            }),
            "{out:?}"
        );
    }
}

#[test]
fn a_cached_folder_cannot_authorize_a_delete_after_a_case_only_rename() {
    let mut cli = MockCli::new();
    let id = Uuid::new_v4();
    let tree = cli.folders(&[(id, "Parts", None)]);
    let list = cli.cmd().args(["folder", "list"]).output().unwrap();
    assert!(list.status.success(), "{list:?}");
    tree.remove();
    let current = cli.folders(&[(id, "parts", None)]);
    let deletes = cli
        .server
        .mock("DELETE", mockito::Matcher::Any)
        .expect(0)
        .create();
    let out = cli
        .cmd()
        .args(["folder", "delete", "--folder-path", "/Parts", "--yes"])
        .output()
        .unwrap();
    current.assert();
    deletes.assert();
    assert_eq!(out.status.code(), Some(67), "{out:?}");
}

#[test]
fn cached_miss_refreshes_and_uuid_bypasses_duplicate_names() {
    let mut cli = MockCli::new();
    let (a, b, c) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let tree = cli.folders(&[(a, "Parts", None)]);
    assert!(cli
        .cmd()
        .args(["folder", "list"])
        .output()
        .unwrap()
        .status
        .success());
    tree.remove();
    let current = cli.folders(&[(a, "Parts", None), (b, "Parts", None), (c, "New", None)]);
    let out = cli
        .cmd()
        .args(["folder", "list", "--folder-path", "/New"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    current.assert();
    let assets = cli.assets_in(Some(b), &[]);
    for command in ["asset", "folder"] {
        let out = cli
            .cmd()
            .args([command, "list", "--folder-uuid", &b.to_string()])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    assets.assert();
}

#[test]
fn invalid_remote_paths_cannot_select_root() {
    let cli = MockCli::new();
    for path in ["", "  ", "/../Parts", "/Parts/./A", "/Home/Home/Secrets"] {
        let out = cli
            .cmd()
            .args(["asset", "list", "--folder-path", path])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(64), "{out:?}");
        let diagnostic = String::from_utf8_lossy(&out.stderr);
        assert!(
            diagnostic.contains(if path.starts_with("/Home/Home") {
                "ambiguous"
            } else {
                "Physna path"
            }),
            "{out:?}"
        );
    }
}

#[test]
fn uuid_scans_bypass_the_folder_listing() {
    let mut cli = MockCli::new();
    let folder = Uuid::new_v4();
    let listing = cli.folders(&[]).expect(0);
    let assets = cli
        .assets_in(
            Some(folder),
            &[asset_json(Uuid::new_v4(), "A/part.stl", "finished", false)],
        )
        .expect(2);
    for command in ["asset", "folder"] {
        let verb = if command == "asset" {
            "list"
        } else {
            "dependencies"
        };
        let out = cli
            .cmd()
            .args([command, verb, "--folder-uuid", &folder.to_string()])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    assets.assert();
    listing.assert();
}

#[test]
fn metadata_filter_uses_stored_path_for_a_uuid_or_path() {
    let mut cli = MockCli::new();
    let a = Uuid::new_v4();
    let b = Uuid::new_v4();
    let _tree = cli.folders(&[(a, "Main", None), (b, "Pièces", Some(a))]);
    let listing=cli.server.mock("GET",format!("/tenants/{}/assets/without-metadata",cli.tenant).as_str())
        .match_query(mockito::Matcher::UrlEncoded("folders".into(),"Main/Pièces".into()))
        .with_status(200).with_header("content-type","application/json")
        .with_body(r#"{"assets":[],"pageData":{"total":0,"perPage":100,"currentPage":1,"lastPage":1,"startIndex":0,"endIndex":0}}"#)
        .expect(2).create();
    for (flag, value) in [
        ("--folder-path", "/Home/Main//Pièces/".to_string()),
        ("--folder-uuid", b.to_string()),
    ] {
        let out = cli
            .cmd()
            .args(["tenant", "metadata", "missing", flag, &value])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    listing.assert();
}

#[test]
fn ambiguous_upload_destination_stops_before_post_even_with_uuid() {
    let mut cli = MockCli::new();
    let a = Uuid::new_v4();
    let _tree = cli.folders(&[(a, "Parts", None), (Uuid::new_v4(), "Parts", None)]);
    let posts = cli
        .server
        .mock("POST", mockito::Matcher::Any)
        .expect(0)
        .create();
    std::fs::write(cli.dir.path().join("test.stl"), "solid test").unwrap();
    let out = cli
        .cmd()
        .args([
            "asset",
            "create",
            "--folder-uuid",
            &a.to_string(),
            "--input",
            "test.stl",
        ])
        .output()
        .unwrap();
    posts.assert();
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("no unique path"),
        "{out:?}"
    );
}

#[test]
fn report_uuid_filters_go_directly_to_the_report_endpoint() {
    let mut cli = MockCli::new();
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let listing = cli.folders(&[]).expect(0);
    let report=cli.server.mock("POST",format!("/tenants/{}/reports/duplication",cli.tenant).as_str())
        .match_body(mockito::Matcher::PartialJson(serde_json::json!({"folderIds":[a],"excludedFolderIds":[b]})))
        .with_status(201).with_header("content-type","application/json")
        .with_body(serde_json::json!({"report":{"id":Uuid::new_v4(),"tenantId":cli.tenant,"status":"PENDING","progress":0,"reportType":"DUPLICATION","name":"test","minThreshold":80,"maxThreshold":100,"includeHomeFolderAssets":false,"creator":{"id":Uuid::new_v4(),"email":"test@example.com"},"excludeAssemblies":false,"excludeExactDuplicates":false,"createdAt":"2026-09-21T18:33:10.382Z","updatedAt":"2026-09-21T18:33:11.254Z","groupCount":0}}).to_string()).create();
    let out = cli
        .cmd()
        .args([
            "report",
            "create",
            "--folder-uuid",
            &a.to_string(),
            "--exclude-folder-uuid",
            &b.to_string(),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    report.assert();
    listing.assert();
}

#[test]
fn folder_upload_does_not_create_a_case_variant_implicitly() {
    let mut cli = MockCli::new();
    let _tree = cli.folders(&[(Uuid::new_v4(), "Parts", None)]);
    let posts = cli
        .server
        .mock("POST", mockito::Matcher::Any)
        .expect(0)
        .create();
    let dir = cli.dir.path().join("input");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("test.stl"), "solid test").unwrap();
    let out = cli
        .cmd()
        .args(["folder", "upload", "--folder-path", "/parts", "--input"])
        .arg(dir)
        .output()
        .unwrap();
    posts.assert();
    assert_eq!(out.status.code(), Some(67), "{out:?}");
}
