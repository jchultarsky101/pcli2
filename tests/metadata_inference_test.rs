mod common;

use assert_cmd::assert::OutputAssertExt;
use common::{asset_json, MockCli};
use serde_json::json;
use uuid::Uuid;

#[test]
fn dry_run_filters_targets_without_registering_or_writing() {
    let mut cli = MockCli::new();
    let folder = Uuid::new_v4();
    let source = Uuid::new_v4();
    let target = Uuid::new_v4();
    let path = "/Parts/a.stl";
    let mut reference = asset_json(source, path, "finished", false);
    reference["metadata"] = json!({"Material":"Steel"});
    let _folders = cli.folders(&[(folder, "Parts", None)]);
    reference["folderId"] = json!(folder);
    let _details = cli
        .server
        .mock(
            "GET",
            format!("/tenants/{}/assets/{source}", cli.tenant).as_str(),
        )
        .with_body(json!({"asset":reference}).to_string())
        .create();
    let _assets = cli.assets_in(
        Some(folder),
        &[
            reference,
            asset_json(target, "Parts/b.stl", "finished", false),
        ],
    );
    let matches = [
        (source, path),
        (target, "/Parts/b.stl"),
        // Looks like a sibling by path, but its UUID is outside the folder.
        (Uuid::new_v4(), "/Parts/c.stl"),
    ]
    .map(|(id, path)| json!({"asset":asset_json(id,path,"finished",false),"matchPercentage":99.0}));
    let route = format!("/tenants/{}/assets/{source}/geometric-search", cli.tenant);
    let body = json!({
        "matches": matches,
        "pageData": {
            "total": 3, "perPage": 500, "currentPage": 1,
            "lastPage": 1, "startIndex": 0, "endIndex": 3
        }
    });
    // The search is the only permitted POST.
    let search = cli
        .server
        .mock("POST", route.as_str())
        .with_body(body.to_string())
        .expect(2)
        .create();
    let mutations: Vec<_> = ["PUT", "PATCH", "DELETE", "POST"]
        .iter()
        .map(|method| {
            cli.server
                .mock(method, mockito::Matcher::Any)
                .expect(0)
                .create()
        })
        .collect();
    let source_id = source.to_string();
    for (flag, identifier) in [("--path", path), ("--uuid", source_id.as_str())] {
        let output = cli
            .cmd()
            .args([
                "--yes",
                "--no-input",
                "asset",
                "metadata",
                "inference",
                flag,
                identifier,
                "--name",
                "Material,Missing",
                "--exclusive",
                "--dry-run",
                "--format",
                "json",
            ])
            .assert()
            .success();
        let plan: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
        assert_eq!(plan["dry_run"], true);
        assert_eq!(plan["assets_updated"], 0);
        assert_eq!(plan["fields_to_copy"], json!(["Material"]));
        assert_eq!(
            plan["planned_assets"],
            json!([{"uuid":target,"path":"/Parts/b.stl"}])
        );
    }
    search.assert();
    for mutation in mutations {
        mutation.assert();
    }
}
