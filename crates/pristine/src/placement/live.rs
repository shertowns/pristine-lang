use super::{sourcemap, LinkedScript};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, Permissions};
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

mod project;

const SLOT: &str = "-- pristine:";
const GENERATED: &str = "-- pristine-generated: ";
const HASH: &str = "-- pristine-sha256: ";

fn digest(slot: &str, directives: &str, body: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(slot.as_bytes());
    hash.update(b"\n");
    // Chunks may be deleted on shrink. Sign their directives as well, while
    // retaining the original digest format for existing parent slots.
    if slot.starts_with("chunk ") {
        hash.update(directives.replace("\r\n", "\n").as_bytes());
        hash.update(b"\0");
    }
    hash.update(body.replace("\r\n", "\n").as_bytes());
    format!("{:x}", hash.finalize())
}

fn split_directives(source: &str) -> (&str, &str, bool) {
    let mut rest = source;
    let mut has_strict = false;
    while let Some((raw_line, tail)) = rest.split_once('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if line.starts_with("--!") {
            has_strict |= line == "--!strict";
            rest = tail;
        } else {
            break;
        }
    }
    (&source[..source.len() - rest.len()], rest, has_strict)
}

pub(super) fn marker(source: &str) -> Result<Option<&str>, String> {
    if let Some(slot) = source.trim().strip_prefix(SLOT) {
        if !slot.contains(['\n', '\r']) {
            if slot == "chunk" || slot.starts_with("chunk ") {
                return Err("generated chunk requires a valid Pristine checksum".into());
            }
            return Ok(Some(slot));
        }
    }
    let (directives, rest, has_strict) = split_directives(source);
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
            if !slot.contains('\r') && checksum == digest(slot, directives, body) {
                return Ok(Some(slot));
            }
        }
    }
    let stray_slot = slot.or_else(|| checksum_line.strip_prefix(GENERATED));
    if stray_slot.is_some_and(|s| s.starts_with("chunk ")) {
        return Err(
            "modified Pristine generated chunk; restore its original contents before regenerating"
                .into(),
        );
    }
    if stray_slot.is_some() || checksum_line.starts_with(HASH) || slot_line.starts_with(HASH) {
        let marker = stray_slot.map_or_else(
            || "the original slot marker".into(),
            |s| format!("{SLOT}{s}"),
        );
        return Err(format!("modified Pristine generated source; replace the entire file with {marker} to regenerate"));
    }
    Ok(None)
}

pub(super) fn render(script: &LinkedScript) -> Result<String, String> {
    render_source(&script.marker, &script.code)
}

pub(super) fn chunk_marker(parent_marker: &str, name: &str) -> Result<String, String> {
    let parent = parent_marker
        .strip_prefix("module ")
        .ok_or("expected module marker for chunk")?;
    if !super::is_chunk_name(name) {
        return Err(format!("invalid generated chunk name {name:?}"));
    }
    Ok(format!("chunk {parent} {name}"))
}

pub(super) fn render_chunk(parent_marker: &str, name: &str, code: &str) -> Result<String, String> {
    render_source(&chunk_marker(parent_marker, name)?, code)
}

fn render_source(slot: &str, code: &str) -> Result<String, String> {
    let code = code.replace("\r\n", "\n");
    let (directives, body, has_strict) = split_directives(&code);
    if !has_strict {
        return Err("linked script is missing --!strict".into());
    }
    let checksum = digest(slot, directives, body);
    Ok(format!(
        "{directives}{GENERATED}{slot}\n{HASH}{checksum}\n{body}"
    ))
}

struct Change {
    path: PathBuf,
    original: Option<String>,
    output: Option<String>,
    permissions: Permissions,
}

fn io_error(path: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", path.display())
}

#[cfg(unix)]
type FileId = (u64, u64);
#[cfg(not(unix))]
type FileId = PathBuf;

#[cfg(unix)]
fn file_id(path: &Path) -> Result<FileId, String> {
    use std::os::unix::fs::MetadataExt;
    let metadata = fs::metadata(path).map_err(|e| io_error(path, e))?;
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
fn file_id(path: &Path) -> Result<FileId, String> {
    fs::canonicalize(path).map_err(|e| io_error(path, e))
}

fn source_owners(
    paths: &BTreeMap<Vec<String>, Vec<PathBuf>>,
) -> Result<BTreeMap<FileId, usize>, String> {
    let mut owners = BTreeMap::new();
    for path in paths.values().flatten() {
        *owners.entry(file_id(path)?).or_insert(0usize) += 1;
    }
    Ok(owners)
}

fn checked_source(
    path: &Path,
    slot: &str,
    resolved: &str,
    owners: &BTreeMap<FileId, usize>,
    seen: &mut BTreeSet<FileId>,
) -> Result<(String, Permissions), String> {
    let metadata = fs::symlink_metadata(path).map_err(|e| io_error(path, e))?;
    if !metadata.is_file() {
        return Err(io_error(path, "expected a regular script file"));
    }
    let id = file_id(path)?;
    if owners.get(&id) != Some(&1) || !seen.insert(id) {
        return Err(io_error(
            path,
            "source file is shared by multiple Rojo slots or scripts",
        ));
    }
    let source = fs::read_to_string(path).map_err(|e| io_error(path, e))?;
    if marker(&source).map_err(|e| io_error(path, e))? != Some(slot)
        || source.replace("\r\n", "\n") != resolved.replace("\r\n", "\n")
    {
        return Err(io_error(
            path,
            "file contents differ from the resolved Rojo slot",
        ));
    }
    Ok((source, metadata.permissions()))
}

fn changes(
    project_file: &Path,
    paths: &BTreeMap<Vec<String>, Vec<PathBuf>>,
    scripts: &[LinkedScript],
) -> Result<Vec<Change>, String> {
    let mut project = project::Project::open(project_file)?;
    let owners = source_owners(paths)?;
    let mut result = Vec::new();
    let mut chunks = Vec::new();
    let mut removals = Vec::new();
    let mut destinations = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for script in scripts {
        let slot = &script.ancestry;
        let [path] = paths.get(slot).map(Vec::as_slice).unwrap_or_default() else {
            return Err(format!("slot {slot:?} requires exactly one .lua or .luau source file in the Rojo sourcemap"));
        };
        let path = fs::canonicalize(path).map_err(|e| io_error(path, e))?;
        let (original, permissions) =
            checked_source(&path, &script.marker, &script.original, &owners, &mut seen)?;
        let output = render(script)?;
        for (name, child) in project.children(script, &path)? {
            let parent =
                fs::canonicalize(child.parent().unwrap()).map_err(|e| io_error(&child, e))?;
            let child = parent.join(child.file_name().unwrap());
            if Some(parent.as_path()) != path.parent() || !destinations.insert(child.clone()) {
                return Err(io_error(&child, "ambiguous generated child path"));
            }
            let mut ancestry = slot.clone();
            ancestry.push(name.clone());
            let mapped = paths.get(&ancestry).map(Vec::as_slice).unwrap_or_default();
            let (previous, child_permissions) =
                if let Some(resolved) = script.previous_children.get(&name) {
                    let [source] = mapped else {
                        return Err(io_error(
                            &child,
                            "expected exactly one generated child file",
                        ));
                    };
                    if fs::canonicalize(source).map_err(|e| io_error(source, e))? != child {
                        return Err(io_error(&child, "unexpected generated child path"));
                    }
                    let expected = chunk_marker(&script.marker, &name)?;
                    let (contents, mode) =
                        checked_source(&child, &expected, resolved, &owners, &mut seen)?;
                    (Some(contents), mode)
                } else {
                    match fs::symlink_metadata(&child) {
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound && mapped.is_empty() => {
                            (None, permissions.clone())
                        }
                        Err(e) => return Err(io_error(&child, e)),
                        Ok(_) => {
                            return Err(io_error(&child, "refusing to overwrite an existing file"))
                        }
                    }
                };
            let next = script
                .children
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, code)| render_chunk(&script.marker, &name, code))
                .transpose()?;
            if previous.as_deref().map(|s| s.replace("\r\n", "\n")) != next {
                let batch = if next.is_some() {
                    &mut chunks
                } else {
                    &mut removals
                };
                batch.push(Change {
                    path: child,
                    original: previous,
                    output: next,
                    permissions: child_permissions,
                });
            }
        }
        if output != original.replace("\r\n", "\n") {
            result.push(Change {
                path,
                original: Some(original),
                output: Some(output),
                permissions,
            });
        }
    }
    // Install new sources before exposing them and unmap obsolete sources
    // before removing them. The reverse order restores the previous tree.
    chunks.extend(result);
    chunks.extend(project.finish()?);
    chunks.extend(removals);
    Ok(chunks)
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

fn replace(path: &Path, expected: Option<&str>, file: Option<NamedTempFile>) -> Result<(), String> {
    let Some(expected) = expected else {
        file.unwrap()
            .persist_noclobber(path)
            .map_err(|e| io_error(path, e.error))?;
        return Ok(());
    };
    if !fs::symlink_metadata(path)
        .map_err(|e| io_error(path, e))?
        .is_file()
        || fs::read(path).map_err(|e| io_error(path, e))? != expected.as_bytes()
    {
        return Err(io_error(path, "source changed during publication"));
    }
    if let Some(file) = file {
        file.persist(path).map_err(|e| io_error(path, e.error))?;
    } else {
        fs::remove_file(path).map_err(|e| io_error(path, e))?;
    }
    Ok(())
}

pub(super) fn publish(
    project: &Path,
    scripts: &[LinkedScript],
    verify: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    // Serialize publishers for this project. Rojo and external editors do not
    // take this lock; the check immediately before rename is best effort for them.
    let project_file = if project.is_dir() {
        project.join("default.project.json")
    } else {
        project.to_owned()
    };
    let project_file = fs::canonicalize(&project_file).map_err(|e| io_error(&project_file, e))?;
    #[cfg(windows)]
    let lock = {
        // Windows file locks also exclude ordinary readers, including the
        // verifying Rojo process. Lock a stable per-project sidecar in TEMP.
        let key = Sha256::digest(project_file.as_os_str().as_encoded_bytes());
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
    // The project file itself can be atomically replaced during publication.
    let lock =
        File::open(project_file.parent().unwrap()).map_err(|e| io_error(&project_file, e))?;
    lock.lock().map_err(|e| io_error(&project_file, e))?;
    let paths = sourcemap::script_paths(project)?;
    let batch = changes(&project_file, &paths, scripts)?;
    install(&batch, || {
        // A missing file can also be the target of an unrelated optional
        // mapping. Such aliases only appear in the sourcemap after creation.
        let mut added = batch.iter().filter(|c| c.original.is_none()).peekable();
        if added.peek().is_some() {
            let owners = source_owners(&sourcemap::script_paths(project)?)?;
            for change in added {
                if owners.get(&file_id(&change.path)?) != Some(&1) {
                    return Err(io_error(&change.path, "missing or shared generated child"));
                }
            }
        }
        verify()
    })
}

fn install(changes: &[Change], verify: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
    if changes.is_empty() {
        return Ok(());
    }
    let mut staged = Vec::new();
    for change in changes {
        staged.push((
            change,
            change
                .output
                .as_deref()
                .map(|s| stage(change, s))
                .transpose()?,
            change
                .original
                .as_deref()
                .map(|s| stage(change, s))
                .transpose()?,
        ));
    }
    // Each rename is atomic. Rollback handles ordinary errors, not process
    // termination between renames or a reader observing a partially updated tree.
    let mut applied = Vec::new();
    let result = staged.into_iter().try_for_each(|(change, new, old)| {
        replace(&change.path, change.original.as_deref(), new)?;
        applied.push((change, old));
        Ok(())
    });
    result.and_then(|()| verify()).map_err(|mut err| {
        for (prior, backup) in applied.into_iter().rev() {
            if let Err(rollback) = replace(&prior.path, prior.output.as_deref(), backup) {
                err.push_str(&format!("; rollback: {rollback}"));
            }
        }
        err
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split_script() -> LinkedScript {
        LinkedScript {
            range: 0..0,
            ancestry: vec!["Slot".into()],
            marker: "module client/app".into(),
            original: "-- pristine:module client/app\n".into(),
            code: "--!strict\nreturn {}\n".into(),
            children: vec![("__Pristine_001".into(), "--!strict\nreturn 1\n".into())],
            previous_children: BTreeMap::new(),
        }
    }

    #[test]
    fn failed_verification_reverts_manifest_and_child_creation_and_removal() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("slot.lua");
        let child = dir.path().join("slot.__Pristine_001.luau");
        let project = dir.path().join("default.project.json");
        let manifest = r#"{"tree":{"Slot": {
            "$path": "slot.lua",
            "__Pristine_Player": {"$path": "other.luau"}
        }}, "name":"escaped \"}"}"#
            .replace('\n', "\r\n");
        let mut script = split_script();
        fs::write(&parent, &script.original).unwrap();
        fs::write(&project, &manifest).unwrap();
        let mut paths = BTreeMap::from([(script.ancestry.clone(), vec![parent.clone()])]);
        let plan = |script: &LinkedScript, paths: &_| {
            changes(&project, paths, std::slice::from_ref(script)).unwrap()
        };
        let grow = plan(&script, &paths);
        assert!(install(&grow, || Err("failed verification".into())).is_err());
        assert_eq!(fs::read_to_string(&project).unwrap(), manifest);
        assert_eq!(fs::read_to_string(&parent).unwrap(), script.original);
        assert!(!child.exists());

        install(&grow, || Ok(())).unwrap();
        let published = fs::read_to_string(&project).unwrap();
        let contents = fs::read_to_string(&child).unwrap();
        script.original = fs::read_to_string(&parent).unwrap();
        let (name, _) = script.children.pop().unwrap();
        paths.insert(vec!["Slot".into(), name.clone()], vec![child.clone()]);
        script.previous_children.insert(name, contents.clone());
        let shrink = plan(&script, &paths);
        assert!(install(&shrink, || Err("failed verification".into())).is_err());
        assert_eq!(fs::read_to_string(&project).unwrap(), published);
        assert_eq!(fs::read_to_string(&child).unwrap(), contents);
        install(&shrink, || Ok(())).unwrap();
        assert_eq!(fs::read_to_string(&project).unwrap(), manifest);
        assert!(!child.exists());
    }

    #[test]
    fn mounted_init_uses_discovered_children_without_manifest_edits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let project = root.join("default.project.json");
        fs::write(&project, r#"{"tree":{"Slot":{"$path":"."}}}"#).unwrap();
        let script = split_script();
        let parent = root.join("init.luau");
        fs::write(&parent, &script.original).unwrap();
        let paths = BTreeMap::from([(script.ancestry.clone(), vec![parent.clone()])]);
        let batch = changes(&project, &paths, &[script]).unwrap();
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].path, root.join("__Pristine_001.luau"));
        assert_eq!(batch[1].path, parent);
    }

    #[test]
    fn duplicate_or_authored_mappings_are_never_claimed_as_missing_chunks() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("default.project.json");
        let parent = dir.path().join("slot.luau");
        let script = split_script();
        fs::write(&parent, &script.original).unwrap();
        let paths = BTreeMap::from([(script.ancestry.clone(), vec![parent])]);
        for conflict in [
            r#""$path":"slot.luau""#,
            r#""__Pristine_001":{"$path":{"optional":"authored.luau"}}"#,
            r#""__Pristine_001":{"$path":{"optional":"slot.__Pristine_001.luau"},"$properties":{}}"#,
        ] {
            let source = format!(r#"{{"tree":{{"Slot":{{"$path":"slot.luau",{conflict}}}}}}}"#);
            fs::write(&project, source).unwrap();
            assert!(changes(&project, &paths, std::slice::from_ref(&script)).is_err());
        }
    }

    #[test]
    fn chunk_directives_and_identity_are_checksummed() {
        let src = render_chunk(
            "module client/app",
            "__Pristine_001",
            "--!strict\n--!native\nreturn 1\n",
        )
        .unwrap();
        assert_eq!(
            marker(&src.replace('\n', "\r\n")).unwrap(),
            Some("chunk client/app __Pristine_001")
        );
        assert!(marker(&src.replace("--!native\n", "")).is_err());
        assert!(marker(&src.replace("_001", "_002")).is_err());
        assert!(marker("-- pristine:chunk client/app __Pristine_001").is_err());
    }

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
                    original: Some("original".into()),
                    output: Some("generated".into()),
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
        let project_file = dir.path().join("default.project.json");
        fs::write(&project_file, "{}").unwrap();
        let mut script = LinkedScript {
            range: 0..0,
            ancestry: vec!["Slot".into()],
            marker: "bootstrap".into(),
            original: String::new(),
            code: "--!strict\nreturn {}\n".into(),
            children: Vec::new(),
            previous_children: BTreeMap::new(),
        };
        script.original = render(&script).unwrap();
        fs::write(&file, script.original.replace('\n', "\r\n")).unwrap();
        let mut paths = BTreeMap::from([(script.ancestry.clone(), vec![file.clone()])]);
        let scripts = [script];
        assert!(changes(&project_file, &paths, &scripts).unwrap().is_empty());
        paths.insert(vec!["Authored".into()], vec![file]);
        assert!(changes(&project_file, &paths, &scripts).is_err());
    }

    #[test]
    fn marker_checks_identity_and_body_and_accepts_crlf() {
        let slot = "module server/example";
        let body = "return {}\n";
        let src = format!(
            "--!strict\n{GENERATED}{slot}\n{HASH}{}\n{body}",
            digest(slot, "--!strict\n", body)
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
