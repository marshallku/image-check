//! End-to-end test: run the real binary against the bundled fixture manifests,
//! hitting live registries. Gated with `#[ignore]` so the default `cargo test`
//! stays hermetic/offline; run explicitly with `cargo test -- --ignored`.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

#[test]
#[ignore = "hits live registries; run with --ignored"]
fn checks_fixtures_against_live_registries() {
    let bin = env!("CARGO_BIN_EXE_image-check");

    let out = Command::new(bin)
        .arg(fixtures())
        .arg("--json")
        .output()
        .expect("run image-check");

    let code = out.status.code().unwrap_or(-1);
    assert!(
        matches!(code, 0 | 10 | 20),
        "unexpected exit code {code}; stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let json: Value = serde_json::from_slice(&out.stdout).expect("stdout is JSON");
    let arr = json.as_array().expect("top-level array");

    // 5 checkable third-party images in the fixtures (argocd, postgres, redis,
    // influxdb, mongo). The ghcr.io/marshallku first-party image is filtered.
    assert_eq!(arr.len(), 5, "got {} entries: {arr:?}", arr.len());
    assert!(
        !arr.iter().any(|e| e["image"]
            .as_str()
            .is_some_and(|s| s.contains("marshallku/blog-backend"))),
        "first-party image should have been filtered out"
    );

    for e in arr {
        assert!(
            !e["current"].as_str().unwrap_or("").is_empty(),
            "empty current in {e}"
        );
        assert!(
            !e["endpoint"].as_str().unwrap_or("").is_empty(),
            "empty endpoint in {e}"
        );
    }

    let errors = arr.iter().filter(|e| !e["error"].is_null()).count();
    assert!(
        errors <= 1,
        "too many registry errors ({errors}/5); checker likely broken"
    );

    let argocd = arr
        .iter()
        .find(|e| e["repository"].as_str() == Some("argoproj/argocd"))
        .expect("argocd should be among the checked images");
    assert!(
        !argocd["latest"].as_str().unwrap_or("").is_empty(),
        "argocd should resolve a latest tag: {argocd}"
    );

    let outdated = arr
        .iter()
        .filter(|e| e["outdated"] == Value::Bool(true))
        .count();
    assert!(
        outdated >= 1,
        "expected at least one outdated image among the fixtures"
    );
}

#[test]
#[ignore = "hits live registries; run with --ignored"]
fn writes_json_and_markdown_artifacts() {
    let bin = env!("CARGO_BIN_EXE_image-check");
    let dir = std::env::temp_dir().join("image-check-e2e");
    std::fs::create_dir_all(&dir).unwrap();
    let json_path = dir.join("report.json");
    let md_path = dir.join("report.md");

    let status = Command::new(bin)
        .arg(fixtures())
        .arg("--json-out")
        .arg(&json_path)
        .arg("--markdown-out")
        .arg(&md_path)
        .status()
        .expect("run image-check");
    assert!(matches!(status.code(), Some(0 | 10 | 20)));

    let json: Value = serde_json::from_str(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(json.as_array().unwrap().len(), 5);
    let md = std::fs::read_to_string(&md_path).unwrap();
    assert!(md.contains("Outdated third-party images"));
}
