use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "src/bindings/dump/mod.rs"]
mod dump;
#[path = "src/bindings/schema.rs"]
mod schema;

fn python_command() -> Option<&'static str> {
    ["python3", "python"].into_iter().find(|&candidate| {
        Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success())
    })
}

fn cache_dir(out_dir: &Path) -> PathBuf {
    // Share the version-keyed Studio dump cache across profiles inside target/.
    let mut cur = out_dir;
    while let Some(parent) = cur.parent() {
        if cur.file_name().is_some_and(|n| n == "target") {
            return cur.join("pristine-api-cache");
        }
        cur = parent;
    }
    out_dir.join("pristine-api-cache")
}

const CATALOGS: &[&str] = &["catalog.json", "enum_items.txt", "properties.txt"];

fn copy_checked_in(manifest_dir: &Path, out_dir: &Path) {
    let bindings = manifest_dir.join("bindings");
    for file in CATALOGS {
        let src = bindings.join(file);
        let dst = out_dir.join(file);
        fs::copy(&src, &dst).unwrap_or_else(|err| {
            panic!(
                "failed to copy {} to {}: {err}",
                src.display(),
                dst.display()
            )
        });
    }
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let extractor = manifest_dir.join("bindings/extract.py");

    println!("cargo:rerun-if-changed=bindings/extract.py");
    println!("cargo:rerun-if-changed=bindings/pins.json");
    for file in CATALOGS {
        println!("cargo:rerun-if-changed=bindings/{file}");
    }
    for key in ["SSL_CERT_FILE", "SSL_CERT_DIR"] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    println!("cargo:rerun-if-env-changed=PRISTINE_API_DUMP");
    println!("cargo:rerun-if-env-changed=PRISTINE_API_DUMP_OFFLINE");
    println!("cargo:rerun-if-env-changed=PRISTINE_FETCH_API_DUMP");
    println!("cargo:rerun-if-env-changed=CARGO_NET_OFFLINE");

    let dump = env::var("PRISTINE_API_DUMP").ok();
    let latest = dump.as_deref() == Some("latest");
    if let Some(dump_path) = dump.filter(|_| !latest) {
        println!("cargo:rerun-if-changed={dump_path}");
        let snapshot =
            dump::load(Path::new(&dump_path)).unwrap_or_else(|e| panic!("PRISTINE_API_DUMP: {e}"));
        let catalog = serde_json::to_vec(&snapshot.api).expect("serialize Roblox API catalog");
        fs::write(out_dir.join("catalog.json"), catalog).expect("write Roblox API catalog");
        fs::write(out_dir.join("properties.txt"), snapshot.properties)
            .expect("write property index");
        fs::write(out_dir.join("enum_items.txt"), snapshot.enums).expect("write enum index");
        return;
    }

    let offline = env::var("CARGO_NET_OFFLINE").is_ok_and(|v| v == "true" || v == "1")
        || env::var("PRISTINE_API_DUMP_OFFLINE").is_ok_and(|v| v == "1" || v == "true");
    let fetch_mode = env::var("PRISTINE_FETCH_API_DUMP").unwrap_or_default();
    assert!(
        !(offline && latest),
        "PRISTINE_API_DUMP=latest conflicts with offline mode"
    );

    if !offline {
        let failure = if let Some(py) = python_command() {
            let out = Command::new(py)
                .arg(&extractor)
                .arg("--fetch")
                .arg("--cache-dir")
                .arg(cache_dir(&out_dir))
                .arg("--emit-dir")
                .arg(&out_dir)
                .output();
            match out {
                Ok(res) if res.status.success() => return,
                Ok(res) => String::from_utf8_lossy(&res.stderr)
                    .lines()
                    .last()
                    .unwrap_or("extractor failed")
                    .to_owned(),
                Err(err) => err.to_string(),
            }
        } else {
            "Python 3 is unavailable".into()
        };
        if latest || fetch_mode == "require" {
            panic!("failed to fetch newest Roblox Studio API dump: {failure}");
        }
        println!("cargo:warning=could not fetch newest Roblox Studio API dump ({failure}), using checked-in bindings catalog");
    }
    copy_checked_in(&manifest_dir, &out_dir);
}
