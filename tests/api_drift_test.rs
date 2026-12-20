//! Regression coverage for Physna revision 74b8c38.
mod common;
use common::{asset_json, MockCli, TENANT};
use mockito::Matcher;
use serde_json::{json, Value};
use uuid::Uuid;

fn run(cli: &MockCli, args: &[&str]) -> Vec<u8> {
    let out = cli.cmd().args(args).output().unwrap();
    assert!(out.status.success(), "{args:?} {out:?}");
    out.stdout
}

#[test]
fn details_resolve_an_exact_path_then_fetch_once_by_id_without_folder_paths() {
    let mut cli = MockCli::new();
    let (folder, id) = (Uuid::new_v4(), Uuid::new_v4());
    let _tree = cli.folders(&[(folder, "Puzzle", None)]);
    let mut asset = asset_json(id, "Puzzle/A.stl", "finished", false);
    let listing = cli.assets_in(Some(folder), &[asset.clone()]).expect(1);
    asset["partTwinJobId"] = json!("job-a");
    asset["details"] = json!({"fileName":"A.stl","fileSizeBytes":5000000000_u64,"partInstanceCount":4,"uniquePartCount":2,"geometry":{"solidVolumeMm3":12.5}});
    let get = cli
        .server
        .mock("GET", format!("/tenants/{TENANT}/assets/{id}").as_str())
        .match_query(Matcher::Exact("includeDetails=true".into()))
        .with_body(json!({"asset":asset}).to_string())
        .expect(3)
        .create();
    let data: Value = serde_json::from_slice(&run(
        &cli,
        &[
            "asset",
            "get",
            "--path",
            "/Puzzle/A.stl",
            "--details",
            "--format",
            "json",
        ],
    ))
    .unwrap();
    assert_eq!(data["partTwinJobId"], "job-a");
    assert_eq!(data["details"], asset["details"]);
    assert_eq!(data["file_size"], 5000000000_u64);
    let csv = run(
        &cli,
        &[
            "asset",
            "get",
            "--uuid",
            &id.to_string(),
            "--details",
            "--format",
            "csv",
            "--headers",
        ],
    );
    let mut records = csv::Reader::from_reader(csv.as_slice());
    let row = records
        .deserialize::<std::collections::HashMap<String, String>>()
        .next()
        .unwrap()
        .unwrap();
    assert_eq!(row["FILE_SIZE_BYTES"], "5000000000");
    assert_eq!(row["UNIQUE_PART_COUNT"], "2");
    assert_eq!(row["PART_TWIN_JOB_ID"], "job-a");
    let selected = run(
        &cli,
        &[
            "asset",
            "get",
            "--uuid",
            &id.to_string(),
            "--details",
            "--format",
            "csv",
            "--columns",
            "file_size_bytes",
        ],
    );
    assert_eq!(String::from_utf8(selected).unwrap().trim(), "5000000000");
    listing.assert();
    get.assert();
}

#[test]
fn plain_lookup_requests_no_details_and_batch_rejects_details() {
    let mut cli = MockCli::new();
    let id = Uuid::new_v4();
    let get = cli
        .server
        .mock("GET", format!("/tenants/{TENANT}/assets/{id}").as_str())
        .match_query(Matcher::Missing)
        .with_body(json!({"asset":asset_json(id,"A.stl","indexing",false)}).to_string())
        .expect(1)
        .create();
    let data: Value = serde_json::from_slice(&run(
        &cli,
        &[
            "asset",
            "get",
            "--uuid",
            &id.to_string(),
            "--format",
            "json",
        ],
    ))
    .unwrap();
    assert!(data.get("details").is_none());
    let out = cli
        .cmd()
        .args([
            "asset",
            "get",
            "--uuid",
            &id.to_string(),
            "--uuid",
            &Uuid::new_v4().to_string(),
            "--details",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("single asset"));
    get.assert();
}

#[test]
fn uploads_send_collection_fields_on_every_file() {
    for batch in [false, true] {
        let mut cli = MockCli::new();
        let path = cli.dir.path().join("a.stl");
        std::fs::write(&path, "test").unwrap();
        let fields = if batch {
            vec![
                ("collectionKey", "test-key"),
                ("collectionName", "Test run"),
                ("collectionTags", "a,b"),
            ]
        } else {
            vec![("collectionId", "existing")]
        };
        let post = cli
            .server
            .mock("POST", format!("/tenants/{TENANT}/assets").as_str())
            .match_body(Matcher::AllOf(
                fields
                    .into_iter()
                    .map(|(k, v)| Matcher::Regex(format!("name=\"{k}\"\r\n\r\n{v}\r\n")))
                    .collect(),
            ))
            .with_status(201)
            .with_body(asset_json(Uuid::new_v4(), "a.stl", "indexing", false).to_string())
            .expect(if batch { 2 } else { 1 })
            .create();
        if batch {
            std::fs::write(cli.dir.path().join("b.stl"), "test").unwrap();
            run(
                &cli,
                &[
                    "asset",
                    "create-batch",
                    "--input",
                    cli.dir.path().join("*.stl").to_str().unwrap(),
                    "--folder-path",
                    "/",
                    "--collection-key",
                    "test-key",
                    "--collection-name",
                    "Test run",
                    "--collection-tags",
                    "a,b",
                ],
            );
        } else {
            run(
                &cli,
                &[
                    "asset",
                    "create",
                    "--input",
                    path.to_str().unwrap(),
                    "--folder-path",
                    "/",
                    "--collection-id",
                    "existing",
                ],
            );
        }
        post.assert();
    }
}

#[test]
fn invalid_collection_options_fail_before_upload() {
    let mut cli = MockCli::new();
    let post = cli.server.mock("POST", Matcher::Any).expect(0).create();
    let long = "x".repeat(256);
    for flags in [
        vec!["--collection-tags", "test"],
        vec!["--collection-name", "test"],
        vec!["--collection-id", "a", "--collection-key", "b"],
        vec!["--collection-id", "a", "--override"],
        vec!["--collection-key", &long],
    ] {
        let out = cli
            .cmd()
            .args(["asset", "create", "--input", "a.stl", "--folder-path", "/"])
            .args(flags)
            .output()
            .unwrap();
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("--collection"),
            "{out:?}"
        );
    }
    post.assert();
}

#[test]
fn cross_folder_reports_count_distinct_ids_and_home_once() {
    let mut cli = MockCli::new();
    let id = Uuid::new_v4();
    let _tree = cli.folders(&[(id, "Parts", None)]);
    let report = json!({
        "id":Uuid::new_v4(), "tenantId":TENANT, "status":"PENDING",
        "reportType":"DUPLICATION", "progress":0,"minThreshold":80,"maxThreshold":100,
        "createdAt":"now","updatedAt":"now","groupCount":0,"crossFolderMatchesOnly":true
    });
    let post = cli
        .server
        .mock(
            "POST",
            format!("/tenants/{TENANT}/reports/duplication").as_str(),
        )
        .match_body(Matcher::PartialJson(json!({
            "crossFolderMatchesOnly":true,"includeHomeFolderAssets":true,"folderIds":[id]
        })))
        .with_status(201)
        .with_body(json!({"report":report}).to_string())
        .expect(1)
        .create();
    let args = [
        "report",
        "create",
        "--cross-folder-matches-only",
        "--folder-path",
        "/Parts",
        "--folder-path",
        "/Home/Parts",
    ];
    let out = cli.cmd().args(args).output().unwrap();
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("distinct folders"),
        "{out:?}"
    );
    let data: Value = serde_json::from_slice(&run(
        &cli,
        &[&args[..], &["--include-home", "--format", "json"]].concat(),
    ))
    .unwrap();
    assert_eq!(data["crossFolderMatchesOnly"], true);
    post.assert();
}

#[test]
fn invitation_fields_are_optional_and_survive_user_output() {
    let mut cli = MockCli::new();
    let mut user = json!({"id":"abc","email":"test@example.com","settings":{"tenantId":TENANT,"tenantRole":"member","userEnabled":true},"createdAt":"now","updatedAt":"now"});
    let plain = user.clone();
    user["signUpStatus"] = json!("invited");
    user["invitationBounced"] = json!(true);
    user["invitationResendableAt"] = json!("2027-01-01T00:00:00Z");
    let _get = cli
        .server
        .mock("GET", format!("/tenants/{TENANT}/users/abc").as_str())
        .with_body(json!({"user":user}).to_string())
        .create();
    let _list = cli
        .server
        .mock("GET", format!("/tenants/{TENANT}/users").as_str())
        .match_query(Matcher::Any)
        .with_body(json!({"users":[user,plain]}).to_string())
        .create();
    let data: Value =
        serde_json::from_slice(&run(&cli, &["user", "get", "abc", "--format", "json"])).unwrap();
    assert_eq!(data, user);
    let csv =
        String::from_utf8(run(&cli, &["user", "list", "--format", "csv", "--headers"])).unwrap();
    assert!(csv.contains("invited,true,2027-01-01T00:00:00Z"), "{csv}");
    assert!(csv.lines().last().unwrap().ends_with(",,,"));
    let table = String::from_utf8(run(&cli, &["user", "list", "--format", "table"])).unwrap();
    assert!(!table.contains("invited"));
    let selected = String::from_utf8(run(
        &cli,
        &[
            "user",
            "list",
            "--format",
            "table",
            "--columns",
            "email,sign_up_status",
        ],
    ))
    .unwrap();
    assert!(selected.contains("invited"));
}
