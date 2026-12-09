use super::{sourcemap, LinkedScript};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Permissions};
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

const SLOT: &str = "-- pristine:";
const GENERATED: &str = "-- pristine-generated: ";
const HASH: &str = "-- pristine-sha256: ";

fn digest(slot: &str, body: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(slot.as_bytes());
    hash.update(b"\n");
    hash.update(body.replace("\r\n", "\n").as_bytes());
    format!("{:x}", hash.finalize())
}

pub(super) fn marker(source: &str) -> Result<Option<&str>, String> {
    if let Some(slot) = source.trim().strip_prefix(SLOT) {
        if !slot.contains(['\n', '\r']) {
            return Ok(Some(slot));
        }
    }
    let mut rest = source;
    let mut has_strict = false;
    while let Some((raw_line, tail)) = rest.split_once('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.starts_with("--!") {
            if line == "--!strict" {
                has_strict = true;
            }
            rest = tail;
        } else {
            break;
        }
    }
    let mut header = rest.splitn(3, '\n');
    let mut next_line = || {
        let line = header.next().unwrap_or("");
        line.strip_suffix('\r').unwrap_or(line)
    };
    let slot_line = next_line();
    let checksum_line = next_line();
    let slot = slot_line.strip_prefix(GENERATED);
    if has_strict {
        if let (Some(slot), Some(checksum), Some(body)) =
            (slot, checksum_line.strip_prefix(HASH), header.next())
        {
            if !slot.contains('\r') && checksum == digest(slot, body) {
                return Ok(Some(slot));
            }
        }
    }
    let stray_slot = slot.or_else(|| checksum_line.strip_prefix(GENERATED));
    if stray_slot.is_some()
        || checksum_line.starts_with(HASH)
        || slot_line.starts_with(HASH)
    {
        let marker = stray_slot.map_or_else(
            || "the original slot marker".into(),
            |s| format!("{SLOT}{s}"),
        );
        return Err(format!("modified Pristine generated source; replace the entire file with {marker} to regenerate"));
    }
    Ok(None)
}

pub(super) fn render(script: &LinkedScript) -> Result<String, String> {
    let code = script.code.replace("\r\n", "\n");
    let mut rest = code.as_str();
    let mut directives = String::new();
    let mut has_strict = false;
    while let Some((line, tail)) = rest.split_once('\n') {
        if line.starts_with("--!") {
            if line == "--!strict" {
                has_strict = true;
            }
            directives.push_str(line);
            directives.push('\n');
            rest = tail;
        } else {
            break;
        }
    }
    if !has_strict {
        return Err("linked script is missing --!strict".into());
    }
    let body = rest;
    let slot = &script.marker;
    let checksum = digest(slot, body);
    Ok(format!(
        "{directives}{GENERATED}{slot}\n{HASH}{checksum}\n{body}"
    ))
}

struct Change {
    path: PathBuf,
    original: String,
    output: String,
    permissions: Permissions,
}

fn io_error(path: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", path.display())
}

#[cfg(unix)]
fn file_id(path: &Path) -> Result<(u64, u64), String> {
    use std::os::unix::fs::MetadataExt;
    let metadata = fs::metadata(path).map_err(|e| io_error(path, e))?;
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
fn file_id(path: &Path) -> Result<PathBuf, String> {
    fs::canonicalize(path).map_err(|e| io_error(path, e))
}

fn changes(
    paths: &BTreeMap<Vec<String>, Vec<PathBuf>>,
    scripts: &[LinkedScript],
) -> Result<Vec<Change>, String> {
    let mut owners = BTreeMap::new();
    for path in paths.values().flatten() {
        *owners.entry(file_id(path)?).or_insert(0usize) += 1;
    }
    let mut result = Vec::new();
    let mut seen = BTreeSet::new();
    for script in scripts {
        let slot = &script.ancestry;
        let [path] = paths.get(slot).map(Vec::as_slice).unwrap_or_default() else {
            return Err(format!("slot {slot:?} requires exactly one .lua or .luau source file in the Rojo sourcemap"));
        };
        let path = fs::canonicalize(path).map_err(|e| io_error(path, e))?;
        let id = file_id(&path)?;
        if owners.get(&id) != Some(&1) || !seen.insert(id) {
            return Err(io_error(
                &path,
                "source file is shared by multiple Rojo slots or scripts",
            ));
        }
        let metadata = fs::metadata(&path).map_err(|e| io_error(&path, e))?;
        if !metadata.is_file() {
            return Err(io_error(&path, "expected a regular script file"));
        }
        let original = fs::read_to_string(&path).map_err(|e| io_error(&path, e))?;
        let normalized = original.replace("\r\n", "\n");
        if marker(&original).map_err(|e| io_error(&path, e))? != Some(script.marker.as_str())
            || normalized != script.original.replace("\r\n", "\n")
        {
            return Err(io_error(
                &path,
                "file contents differ from the resolved Rojo slot",
            ));
        }
        let output = render(script)?;
        if output != normalized {
            result.push(Change {
                path,
                original,
                output,
                permissions: metadata.permissions(),
            });
        }
    }
    Ok(result)
}

fn stage(change: &Change, contents: &str) -> Result<NamedTempFile, String> {
    let write = || -> std::io::Result<NamedTempFile> {
        // Extensionless scratch files do not become scripts in a served directory.
        let mut file = NamedTempFile::new_in(change.path.parent().unwrap())?;
        file.write_all(contents.as_bytes())?;
        file.as_file().set_permissions(change.permissions.clone())?;
        Ok(file)
    };
    write().map_err(|e| io_error(&change.path, e))
}

fn replace(path: &Path, expected: &str, file: NamedTempFile) -> Result<(), String> {
    if fs::read(path).map_err(|e| io_error(path, e))? != expected.as_bytes() {
        return Err(io_error(path, "source changed during publication"));
    }
    file.persist(path).map_err(|e| io_error(path, e.error))?;
    Ok(())
}

pub(super) fn publish(
    project: &Path,
    scripts: &[LinkedScript],
    verify: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let paths = sourcemap::script_paths(project)?;
    // Serialize publishers for this project. Rojo and external editors do not
    // take this lock; the check immediately before rename is best effort for them.
    let project_file = if project.is_dir() {
        project.join("default.project.json")
    } else {
        project.to_owned()
    };
    #[cfg(windows)]
    let lock = {
        // Windows file locks also exclude ordinary readers, including the
        // verifying Rojo process. Lock a stable per-project sidecar in TEMP.
        let path = fs::canonicalize(&project_file).map_err(|e| io_error(&project_file, e))?;
        let key = Sha256::digest(path.as_os_str().as_encoded_bytes());
        let sidecar = std::env::temp_dir().join(format!("pristine-emit-tree-{key:x}.lock"));
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&sidecar)
            .map_err(|e| io_error(&sidecar, e))?
    };
    #[cfg(not(windows))]
    let lock = File::open(&project_file).map_err(|e| io_error(&project_file, e))?;
    lock.lock().map_err(|e| io_error(&project_file, e))?;
    install(&changes(&paths, scripts)?, verify)
}

fn install(changes: &[Change], verify: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    if changes.is_empty() {
        return Ok(());
    }
    let mut staged = Vec::new();
    for change in changes {
        staged.push((
            change,
            stage(change, &change.output)?,
            stage(change, &change.original)?,
        ));
    }
    // Each rename is atomic. Rollback handles ordinary errors, not process
    // termination between renames or a reader observing a partially updated tree.
    let mut applied = Vec::new();
    let result = staged.into_iter().try_for_each(|(change, new, old)| {
        replace(&change.path, &change.original, new)?;
        applied.push((change, old));
        Ok(())
    });
    result.and_then(|()| verify()).map_err(|mut err| {
        for (prior, backup) in applied.into_iter().rev() {
            if let Err(rollback) = replace(&prior.path, &prior.output, backup) {
                err.push_str(&format!("; rollback: {rollback}"));
            }
        }
        err
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_verification_reverts_only_files_still_owned_by_the_publish() {
        let dir = tempfile::tempdir().unwrap();
        let changes: Vec<_> = ["one.lua", "two.lua"]
            .iter()
            .map(|name| {
                let path = dir.path().join(name);
                fs::write(&path, "original").unwrap();
                Change {
                    permissions: fs::metadata(&path).unwrap().permissions(),
                    path,
                    original: "original".into(),
                    output: "generated".into(),
                }
            })
            .collect();
        let error = install(&changes, || {
            for change in &changes {
                assert_eq!(fs::read_to_string(&change.path).unwrap(), "generated");
            }
            fs::write(&changes[1].path, "authored edit").unwrap();
            Err("failed Rojo verification".into())
        })
        .unwrap_err();
        assert!(error.contains("failed Rojo verification") && error.contains("rollback"));
        assert_eq!(fs::read_to_string(&changes[0].path).unwrap(), "original");
        assert_eq!(
            fs::read_to_string(&changes[1].path).unwrap(),
            "authored edit"
        );
    }

    #[test]
    fn preflight_skips_crlf_rebuild_and_rejects_an_unmarked_alias() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("slot.luau");
        let mut script = LinkedScript {
            range: 0..0,
            ancestry: vec!["Slot".into()],
            marker: "bootstrap".into(),
            original: String::new(),
            code: "--!strict\nreturn {}\n".into(),
        };
        script.original = render(&script).unwrap();
        fs::write(&file, script.original.replace('\n', "\r\n")).unwrap();
        let mut paths = BTreeMap::from([(script.ancestry.clone(), vec![file.clone()])]);
        let scripts = [script];
        assert!(changes(&paths, &scripts).unwrap().is_empty());
        paths.insert(vec!["Authored".into()], vec![file]);
        assert!(changes(&paths, &scripts).is_err());
    }

    #[test]
    fn marker_checks_identity_and_body_and_accepts_crlf() {
        let slot = "module server/example";
        let body = "return {}\n";
        let src = format!(
            "--!strict\n{GENERATED}{slot}\n{HASH}{}\n{body}",
            digest(slot, body)
        );
        assert_eq!(marker(&src.replace('\n', "\r\n")).unwrap(), Some(slot));
        assert!(marker(&src.replace("server", "client")).is_err());
        assert!(marker(&src.replace("{}", "nil")).is_err());
        assert!(marker(&src.replacen("--!strict", "", 1)).is_err());
        let quoted = format!("--!strict\nlocal example = [[\n{src}]]\nreturn example");
        assert_eq!(marker(&quoted).unwrap(), None);
        assert_eq!(marker("-- pristine:bootstrap\nprint(1)").unwrap(), None);
        assert_eq!(
            marker("-- pristine:bootstrap\r\n").unwrap(),
            Some("bootstrap")
        );
    }
}
