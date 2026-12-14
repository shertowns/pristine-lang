use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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

fn copy_checked_in(manifest_dir: &Path, out_dir: &Path) {
    let bindings = manifest_dir.join("bindings");
    for file in ["enum_items.txt", "properties.txt"] {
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
    println!("cargo:rerun-if-changed=bindings/enum_items.txt");
    println!("cargo:rerun-if-changed=bindings/properties.txt");
    println!("cargo:rerun-if-env-changed=PRISTINE_API_DUMP");
    println!("cargo:rerun-if-env-changed=PRISTINE_API_DUMP_OFFLINE");
    println!("cargo:rerun-if-env-changed=PRISTINE_FETCH_API_DUMP");
    println!("cargo:rerun-if-env-changed=CARGO_NET_OFFLINE");

    if let Ok(dump_path) = env::var("PRISTINE_API_DUMP") {
        println!("cargo:rerun-if-changed={dump_path}");
        let py = python_command()
            .expect("PRISTINE_API_DUMP requires python3 on PATH to extract Roblox catalogs");
        let out = Command::new(py)
            .arg(&extractor)
            .arg(&dump_path)
            .arg("--allow-unpinned")
            .arg("--emit-dir")
            .arg(&out_dir)
            .output()
            .expect("failed to invoke bindings/extract.py");
        assert!(
            out.status.success(),
            "bindings/extract.py failed on PRISTINE_API_DUMP={dump_path}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        return;
    }

    let offline = env::var("CARGO_NET_OFFLINE").is_ok_and(|v| v == "true" || v == "1")
        || env::var("PRISTINE_API_DUMP_OFFLINE").is_ok_and(|v| v == "1" || v == "true");
    let fetch_mode = env::var("PRISTINE_FETCH_API_DUMP").unwrap_or_default();

    if !offline {
        if let Some(py) = python_command() {
            let cache = cache_dir(&out_dir);
            let out = Command::new(py)
                .arg(&extractor)
                .arg("--fetch")
                .arg("--cache-dir")
                .arg(&cache)
                .arg("--emit-dir")
                .arg(&out_dir)
                .arg("--timeout")
                .arg("5")
                .output();
            match out {
                Ok(res) if res.status.success() => return,
                Ok(res) => {
                    let msg = String::from_utf8_lossy(&res.stderr).trim().to_string();
                    if fetch_mode == "require" {
                        panic!("failed to fetch newest Roblox Studio API dump: {msg}");
                    }
                    if !fetch_mode.is_empty() {
                        println!(
                            "cargo:warning=could not fetch newest Roblox Studio API dump ({msg}); using checked-in bindings catalog"
                        );
                    }
                }
                Err(err) => {
                    if fetch_mode == "require" {
                        panic!("failed to invoke bindings/extract.py: {err}");
                    }
                }
            }
        } else if fetch_mode == "require" {
            panic!("PRISTINE_FETCH_API_DUMP=require needs python3 on PATH");
        }
    }

    copy_checked_in(&manifest_dir, &out_dir);
}
