//! Exercise the same generator, reference oracle and six Luau profiles as the
//! installed CLI. The published multi-seed replay script uses this test name.
mod support;

use serde_json::{json, Value};

#[test]
fn seeded_public_module_results_match_luau() {
    let seed = std::env::var("PRISTINE_DIFF_SEED").map_or(20261204, |s| {
        s.parse::<u64>()
            .expect("PRISTINE_DIFF_SEED must be a decimal u64")
    });
    let stdout = support::assert_ok(support::cli_in(
        &support::repo(),
        &[
            "fuzz",
            "--seed",
            &seed.to_string(),
            "--runs",
            "1",
            "--json=v1",
        ],
    ));
    let report: Value = serde_json::from_str(&stdout).unwrap();
    let result = &report["result"];
    assert_eq!(report["outcome"], "ok");
    assert_eq!(result["seed"], seed.to_string());
    assert_eq!(result["programs"], 168);
    assert_eq!(result["profiles"], json!(["dev", "release"]));
    assert_eq!(result["optimize"], json!([0, 1, 2]));
    assert_eq!(result["comparisons"], 168 * 18 * 6);
    assert_eq!(result["completed"], 1);
}
