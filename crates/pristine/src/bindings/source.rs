//! A process selects one immutable catalog before assigning type and property
//! IDs. Installed compilers can select a newer dump without rebuilding Rust.
use super::{api::Api, Result};
use std::process::Command;
use std::sync::OnceLock;

pub(super) enum Input<'a> {
    Latest,
    File(&'a str),
}

pub(super) fn load(source: Input<'_>) -> Result<Snapshot> {
    // Use the same extractor as Cargo, including its TLS and validation policy.
    // The distributed CLI can inspect a new dump without a source checkout.
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let script = dir.path().join("extract.py");
    std::fs::write(&script, include_str!("../../bindings/extract.py"))
        .map_err(|e| e.to_string())?;
    for py in ["python3", "python"] {
        let mut cmd = Command::new(py);
        cmd.arg(&script).arg("--emit-dir").arg(dir.path());
        match source {
            Input::Latest => {
                cmd.arg("--fetch").arg("--timeout").arg("15");
                if let Some(cache) = crate::project::user_cache_dir() {
                    cmd.arg("--cache-dir").arg(cache.join("roblox"));
                }
            }
            Input::File(path) => {
                cmd.arg("--allow-unpinned").arg("--").arg(path);
            }
        }
        let output = match cmd.output() {
            Ok(out) => out,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("could not run {py}: {e}")),
        };
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        let data = std::fs::read(dir.path().join("catalog.json")).map_err(|e| e.to_string())?;
        let read = |file| std::fs::read_to_string(dir.path().join(file)).map_err(|e| e.to_string());
        return Ok(Snapshot {
            api: serde_json::from_slice(&data).map_err(|e| e.to_string())?,
            properties: read("properties.txt")?,
            enums: read("enum_items.txt")?,
        });
    }
    Err("selecting a new Roblox dump requires Python 3".into())
}

pub(super) struct Snapshot {
    pub(super) api: Api,
    properties: String,
    enums: String,
}

static SELECTED: OnceLock<Option<Snapshot>> = OnceLock::new();

pub(super) fn snapshot() -> Option<&'static Snapshot> {
    SELECTED.get_or_init(|| None).as_ref()
}

pub(crate) fn enum_index() -> &'static str {
    snapshot().map_or(
        include_str!(concat!(env!("OUT_DIR"), "/enum_items.txt")),
        |s| s.enums.as_str(),
    )
}

pub(super) fn property_index() -> &'static str {
    snapshot().map_or(
        include_str!(concat!(env!("OUT_DIR"), "/properties.txt")),
        |s| s.properties.as_str(),
    )
}

/// The executable already fingerprints its embedded catalog. Cache keys must
/// also cover the active dump when the user explicitly selects another one.
pub fn override_digest() -> Option<&'static str> {
    snapshot().map(|s| s.api.api_sha256.as_str())
}

/// Call before compiling anything in this process. Absence of an override
/// always selects the embedded catalog and requires neither Python nor network.
pub fn configure_from_env() -> Result<()> {
    let source = match std::env::var("PRISTINE_API_DUMP") {
        Ok(value) => value,
        Err(std::env::VarError::NotPresent) => return Ok(()),
        Err(_) => return Err("PRISTINE_API_DUMP requires a UTF-8 path".into()),
    };
    let input = match source.as_str() {
        "latest" => {
            if std::env::var("PRISTINE_API_DUMP_OFFLINE")
                .is_ok_and(|v| matches!(v.as_str(), "1" | "true"))
            {
                return Err(
                    "PRISTINE_API_DUMP=latest conflicts with PRISTINE_API_DUMP_OFFLINE".into(),
                );
            }
            Input::Latest
        }
        "" => return Err("PRISTINE_API_DUMP requires a file path or latest".into()),
        _ => Input::File(&source),
    };
    SELECTED
        .set(Some(load(input)?))
        .map_err(|_| "a Roblox API catalog has already been selected in this process".into())
}
