//! `asset visual-match` and `asset text-match` say so when `--limit` cut the
//! results short, in the format `--error-format` asks for.

mod common;

use common::{asset_json, MockCli};
use std::process::Output;
use uuid::Uuid;

fn id(n: u8) -> Uuid {
    Uuid::from_bytes([n; 16])
}

/// Runs an asset match whose search serves `served` matches on the first of
/// `pages` pages.
fn run(command: &str, served: u8, pages: usize, extra: &[&str]) -> Output {
    let mut cli = MockCli::new();
    let reference = id(100);
    let _asset = cli
        .server
        .mock(
            "GET",
            format!("/tenants/{}/assets/{}", cli.tenant, reference).as_str(),
        )
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            serde_json::json!({
                "asset": asset_json(reference, "/Parts/ref.stl", "finished", false)
            })
            .to_string(),
        )
        .create();
    let matches: Vec<_> = (1..=served)
        .map(|n| {
            let asset = asset_json(id(n), &format!("/Parts/p{n}.stl"), "finished", false);
            serde_json::json!({ "asset": asset })
        })
        .collect();
    let (search, target) = match command {
        "visual-match" => (
            "/tenants/assets/visual-search".to_string(),
            ["--uuid".to_string(), reference.to_string()],
        ),
        _ => (
            format!("/tenants/{}/assets/text-search", cli.tenant),
            ["--text".to_string(), "part".to_string()],
        ),
    };
    let _search = cli
        .server
        .mock("POST", search.as_str())
        .with_status(200)
        .with_header("content-type", "application/json")
        .with_body(
            serde_json::json!({
                "matches": matches,
                "pageData": {"total": usize::from(served) * pages, "perPage": served,
                    "currentPage": 1, "lastPage": pages, "startIndex": 0, "endIndex": served}
            })
            .to_string(),
        )
        .create();
    let output = cli
        .cmd()
        .args(["asset", command])
        .args(target)
        .args(["--limit", "2"])
        .args(extra)
        .output()
        .unwrap();
    assert!(output.status.success(), "{command}: {}", stderr(&output));
    let rows: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let rows = rows.get("matches").unwrap_or(&rows);
    assert_eq!(rows.as_array().unwrap().len(), usize::from(served));
    output
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const COMMANDS: [(&str, &str); 2] = [
    ("visual-match", "returned the --limit of 2 matches"),
    ("text-match", "Result limit reached: showing the first 2"),
];

#[test]
fn a_reached_limit_is_a_json_warning_with_json_errors() {
    for (command, expected) in COMMANDS {
        let output = run(command, 2, 3, &["--error-format", "json"]);
        let err = stderr(&output);
        let warnings: Vec<serde_json::Value> = err
            .lines()
            .map(|line| serde_json::from_str(line).unwrap_or_else(|_| panic!("{command}: {err}")))
            .collect();
        assert_eq!(warnings.len(), 1, "{command}: {err}");
        assert_eq!(warnings[0]["level"], "WARN", "{command}");
        let message = warnings[0]["message"].as_str().unwrap();
        assert!(message.contains(expected), "{command}: {message}");
    }
}

#[test]
fn a_reached_limit_is_a_text_warning_by_default() {
    for (command, expected) in COMMANDS {
        let err = stderr(&run(command, 2, 3, &[]));
        assert!(err.contains(expected), "{command}: {err}");
    }
}

#[test]
fn a_complete_result_does_not_warn() {
    for (command, _) in COMMANDS {
        let err = stderr(&run(command, 1, 1, &[]));
        assert!(err.is_empty(), "{command}: {err}");
    }
}
