//! Stage 1 package graph. Each dependency alias resolves relative to its declaring crate.
mod standard;
pub use crate::effects;
use crate::effects::Effects;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
pub use standard::{standard_package, StandardPackage, STANDARD_LIBRARY};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

type Result<T> = std::result::Result<T, String>;

#[derive(Debug)]
pub struct Resolution {
    pub root: PathBuf,
    pub packages: BTreeMap<PathBuf, Package>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Realm {
    Server,
    Client,
    #[default]
    Shared,
    Plugin,
}

#[derive(Debug)]
pub struct Package {
    pub realm: Realm,
    pub directory: PathBuf,
    pub name: String,
    pub version: String,
    pub verify: bool,
    pub release: bool,
    pub capabilities: Effects,
    pub dependencies: BTreeMap<String, PathBuf>,
    pub(crate) embedded_source: Option<&'static str>,
    // Reuse the exact bytes parsed by resolution, even if a concurrent
    // edit reaches disk before an affected run finishes.
    pub(crate) manifest_digest: [u8; 32],
    pub(crate) lock_digest: Option<[u8; 32]>,
}

impl Package {
    /// Checkout-independent root identifier in generated Luau and host ABI reports.
    pub fn logical_id(&self) -> String {
        if self.embedded_source.is_some() {
            return self
                .directory
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
        }
        let realm = match self.realm {
            Realm::Server => "server",
            Realm::Client => "client",
            Realm::Plugin => "plugin",
            Realm::Shared => "shared",
        };
        format!("{realm}/{}", self.name)
    }
}

#[derive(Deserialize)]
struct Manifest {
    #[serde(rename = "crate")]
    metadata: Metadata,
    #[serde(default)]
    dependencies: BTreeMap<String, Dependency>,
}

#[derive(Deserialize)]
struct Metadata {
    #[serde(default)]
    realm: Realm,
    #[serde(default)]
    capabilities: Option<Vec<String>>,
    #[serde(default)]
    verify: bool,
    #[serde(default)]
    release: bool,
    name: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Dependency {
    std: Option<String>,
    path: Option<String>,
    git: Option<String>,
    tag: Option<String>,
    branch: Option<String>,
    rev: Option<String>,
}

#[derive(Serialize, Deserialize, Eq, PartialEq, Default)]
#[serde(deny_unknown_fields)]
struct Lock {
    format: u32,
    // Source -> requested ref -> exact commit.
    git: BTreeMap<String, BTreeMap<String, String>>,
    packages: BTreeMap<String, LockedPackage>,
}

#[derive(Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct LockedPackage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_sha256: Option<String>,
    name: String,
    version: String,
    dependencies: BTreeMap<String, String>,
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<(T, [u8; 32])> {
    let source = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let data = toml::from_str(&source).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((data, Sha256::digest(source.as_bytes()).into()))
}

fn canonical(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))
}

// Filesystem packages are canonical absolute paths. Bundled packages use virtual
// paths, independent of the current directory and of the project checkout.
pub(super) fn location(root: &Path, path: &Path) -> Result<String> {
    if let Ok(name) = path.strip_prefix("std") {
        return Ok(format!(
            "std:{}",
            name.to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/")
        ));
    }
    for base in root.ancestors() {
        if let Ok(tail) = path.strip_prefix(base) {
            let up = root.strip_prefix(base).unwrap().components().count();
            let mut relative = PathBuf::new();
            for _ in 0..up {
                relative.push("..");
            }
            relative.push(tail);
            if relative.as_os_str().is_empty() {
                return Ok(".".into());
            }
            let location = relative
                .to_str()
                .map(|s| s.replace(std::path::MAIN_SEPARATOR, "/"))
                .ok_or_else(|| format!("non-UTF-8 package path {}", path.display()))?;
            // Unix filenames may literally begin with the reserved lock prefix.
            return Ok(if location.starts_with("std:") {
                format!("./{location}")
            } else {
                location
            });
        }
    }
    Err(format!("{} is on a different volume", path.display()))
}

fn check_name(s: &str) -> Result<()> {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        Ok(())
    } else {
        Err(format!("invalid package name or dependency alias {s:?}"))
    }
}

/// Resolve pristine.toml and atomically publish pristine.lock after the graph validates.
/// Offline replay requires an existing matching lock and cached Git checkouts.
pub fn resolve(project: &Path, offline: bool) -> Result<Resolution> {
    let mode = if offline {
        ResolveMode::Offline
    } else {
        ResolveMode::Update
    };
    resolve_graph(project, mode)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResolveMode {
    Update,
    Offline,
    // Honor existing pins but leave the project's lockfile untouched.
    Inspect,
}

fn lock_cache(cache: &mut PathBuf) -> Result<File> {
    fs::create_dir_all(&*cache).map_err(|e| format!("{}: {e}", cache.display()))?;
    *cache = canonical(cache)?;
    let guard = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(cache.join("resolver.lock"))
        .map_err(|e| format!("open resolver lock: {e}"))?;
    guard
        .lock()
        .map_err(|e| format!("acquire resolver lock: {e}"))?;
    Ok(guard)
}

pub(crate) fn resolve_graph(project: &Path, mode: ResolveMode) -> Result<Resolution> {
    let root = canonical(project)?;
    let mut cache = root.join(".pristine/packages");
    let offline = mode == ResolveMode::Offline;
    // A source inspection only needs a writable cache for Git checkouts.
    // Writers still serialize reads and updates of the entire lockfile.
    let guard = if mode == ResolveMode::Inspect {
        None
    } else {
        Some(lock_cache(&mut cache)?)
    };
    let lockfile = root.join("pristine.lock");
    let (old, mut lock_digest) = match fs::metadata(&lockfile) {
        Ok(_) => {
            let (data, hash) = read::<Lock>(&lockfile)?;
            (data, Some(hash))
        }
        Err(e) if e.kind() == ErrorKind::NotFound && !offline => (
            Lock {
                format: 2,
                ..Lock::default()
            },
            None,
        ),
        Err(e) => return Err(format!("{}: {e}", lockfile.display())),
    };
    if !matches!(old.format, 1 | 2) {
        return Err(format!("unsupported pristine.lock format {}", old.format));
    }
    let mut resolver = Resolver {
        root: &root,
        cache,
        guard,
        offline,
        old,
        lock: Lock {
            format: 2,
            ..Lock::default()
        },
        legacy_git: BTreeMap::new(),
        packages: BTreeMap::new(),
        names: BTreeMap::new(),
        active: BTreeSet::new(),
        verified: BTreeSet::new(),
    };
    resolver.visit(&root, None)?;
    if mode != ResolveMode::Inspect && resolver.lock != resolver.old {
        let same_legacy_graph = resolver.old.format == 1
            && resolver.old.packages == resolver.lock.packages
            && resolver.old.git == resolver.legacy_git;
        if offline && !same_legacy_graph {
            return Err("package graph differs from pristine.lock during offline replay".into());
        }
        let contents = toml::to_string_pretty(&resolver.lock).map_err(|e| e.to_string())?;
        let mut file = tempfile::NamedTempFile::new_in(&root).map_err(|e| e.to_string())?;
        file.write_all(contents.as_bytes())
            .map_err(|e| e.to_string())?;
        file.persist(lockfile).map_err(|e| e.to_string())?;
        lock_digest = Some(Sha256::digest(contents.as_bytes()).into());
    }
    resolver
        .packages
        .get_mut(&root)
        .expect("resolved root")
        .lock_digest = lock_digest;
    Ok(Resolution {
        root: root.clone(),
        packages: resolver.packages,
    })
}

struct Resolver<'a> {
    root: &'a Path,
    cache: PathBuf,
    guard: Option<File>,
    offline: bool,
    old: Lock,
    lock: Lock,
    legacy_git: BTreeMap<String, BTreeMap<String, String>>,
    packages: BTreeMap<PathBuf, Package>,
    names: BTreeMap<String, PathBuf>,
    active: BTreeSet<PathBuf>,
    verified: BTreeSet<String>,
}

impl Resolver<'_> {
    // A Git package's path dependencies must come from the same pinned tree.
    fn visit(&mut self, dir: &Path, boundary: Option<&Path>) -> Result<()> {
        if let Some(tree) = boundary {
            check_in_tree(dir, tree)?;
        }
        let manifest = canonical(&dir.join("pristine.toml"))?;
        if let Some(tree) = boundary {
            check_in_tree(&manifest, tree)?;
        }
        if self.packages.contains_key(dir) {
            return Ok(());
        }
        let (manifest, digest) = read(&manifest)?;
        self.add(dir, boundary, manifest, digest, None)
    }

    fn add(
        &mut self,
        dir: &Path,
        boundary: Option<&Path>,
        manifest: Manifest,
        manifest_digest: [u8; 32],
        embedded_source: Option<&'static str>,
    ) -> Result<()> {
        if !self.active.insert(dir.to_owned()) {
            return Err(format!("dependency cycle at {}", dir.display()));
        }
        let Manifest {
            metadata,
            dependencies,
        } = manifest;
        let manifest = dir.join("pristine.toml");
        let capabilities = effects::parse_capabilities(metadata.capabilities)
            .map_err(|why| format!("{}: {why}", manifest.display()))?;
        check_name(&metadata.name)?;
        semver::Version::parse(&metadata.version)
            .map_err(|e| format!("{}: invalid crate version: {e}", manifest.display()))?;
        // A bundled name is never a path or Git crate's identity. The
        // manifest's aliases still have to be unique within each importer.
        let identity = if embedded_source.is_some() {
            dir.to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/")
        } else {
            metadata.name.clone()
        };
        if let Some(other) = self.names.insert(identity, dir.to_owned()) {
            return Err(format!(
                "conflicting locations for crate {}: {} and {}",
                metadata.name,
                other.display(),
                dir.display()
            ));
        }
        let mut aliases = BTreeMap::new();
        let mut locked_aliases = BTreeMap::new();
        for (alias, dep) in dependencies {
            check_name(&alias)?;
            let child = self
                .dependency(dir, boundary, &alias, dep)
                .map_err(|e| format!("{} dependency {alias}: {e}", metadata.name))?;
            let dependency = &self.packages[&child];
            if dependency.realm != Realm::Shared && dependency.realm != metadata.realm {
                return Err(format!(
                    "invalid realm dependency: {} ({:?}) -> {} ({:?})",
                    metadata.name, metadata.realm, dependency.name, dependency.realm
                ));
            }
            locked_aliases.insert(alias.clone(), location(self.root, &child)?);
            aliases.insert(alias, child);
        }
        self.lock.packages.insert(
            location(self.root, dir)?,
            LockedPackage {
                source_sha256: embedded_source
                    .map(|s| format!("{:x}", Sha256::digest(s.as_bytes()))),
                name: metadata.name.clone(),
                version: metadata.version.clone(),
                dependencies: locked_aliases,
            },
        );
        self.packages.insert(
            dir.to_owned(),
            Package {
                realm: metadata.realm,
                directory: dir.to_owned(),
                name: metadata.name,
                version: metadata.version,
                dependencies: aliases,
                embedded_source,
                manifest_digest,
                lock_digest: None,
                verify: metadata.verify,
                release: metadata.release,
                capabilities,
            },
        );
        self.active.remove(dir);
        Ok(())
    }

    fn dependency(
        &mut self,
        dir: &Path,
        boundary: Option<&Path>,
        alias: &str,
        dep: Dependency,
    ) -> Result<PathBuf> {
        let selectors = [dep.rev.as_ref(), dep.tag.as_ref(), dep.branch.as_ref()]
            .iter()
            .flatten()
            .count();
        if let Some(name) = dep.std {
            if dep.path.is_some() || dep.git.is_some() || selectors != 0 {
                return Err("std dependency accepts only a bundled package name".into());
            }
            let package = standard_package(&name)?;
            let child = Path::new("std").join(package.name);
            if !self.packages.contains_key(&child) {
                let manifest: Manifest = toml::from_str(package.manifest)
                    .map_err(|e| format!("std/{name}/pristine.toml: {e}"))?;
                // The exact registry match above owns the path. Authored crate
                // names and aliases remain flat identifiers, including in locks.
                if manifest.metadata.name != name.replace('/', "-")
                    || manifest.dependencies.values().any(|d| d.std.is_none())
                {
                    return Err(format!("invalid bundled manifest for std/{name}"));
                }
                self.add(
                    &child,
                    None,
                    manifest,
                    Sha256::digest(package.manifest.as_bytes()).into(),
                    Some(package.source),
                )?;
            }
            return Ok(child);
        }
        if let Some(path) = dep.path {
            if path.is_empty() || dep.git.is_some() || selectors != 0 {
                return Err("path dependency requires only a nonempty path".into());
            }
            let child = canonical(&dir.join(path))?;
            self.visit(&child, boundary)?;
            return Ok(child);
        }
        let source = dep
            .git
            .ok_or("dependency requires a path, git or std source")?;
        if self.guard.is_none() {
            self.guard = Some(lock_cache(&mut self.cache)?);
        }
        if selectors > 1 {
            return Err("git dependency accepts only one of rev, tag or branch".into());
        }
        let selector = if let Some(rev) = dep.rev {
            if !valid_oid(&rev) {
                return Err("git rev must be a full lowercase commit ID".into());
            }
            rev
        } else if let Some(reference) = dep
            .tag
            .map(|s| format!("refs/tags/{s}"))
            .or_else(|| dep.branch.map(|s| format!("refs/heads/{s}")))
        {
            git(dir, &["check-ref-format", &reference])?;
            reference
        } else {
            "HEAD".into()
        };
        let mut legacy_key = None;
        let (key, remote) = if source.starts_with("https://") {
            (source.clone(), source)
        } else {
            if boundary.is_some()
                || source.is_empty()
                || source.contains(':')
                || source.starts_with('-')
            {
                return Err(
                    "git source must be HTTPS or a local filesystem path in a local manifest"
                        .into(),
                );
            }
            // Keep the declared local origin identifiable even after it goes offline.
            let origin = dir.join(&source);
            let key = if Path::new(&source).is_absolute() {
                if self.old.format == 1 {
                    legacy_key = Some(format!("path:{}", location(self.root, &origin)?));
                }
                format!("absolute:{source}")
            } else {
                format!("path:{}", location(self.root, &origin)?)
            };
            (
                key,
                origin.to_str().ok_or("non-UTF-8 git source")?.to_owned(),
            )
        };
        let previous_key = legacy_key.as_ref().unwrap_or(&key);
        let pin = self
            .lock
            .git
            .get(&key)
            .and_then(|refs| refs.get(&selector))
            .or_else(|| {
                self.old
                    .git
                    .get(previous_key)
                    .and_then(|refs| refs.get(&selector))
            })
            .cloned();
        if legacy_key.is_some() && !valid_oid(&selector) {
            let package = location(self.root, dir)?;
            if let Some(edge) = self
                .old
                .packages
                .get(&package)
                .and_then(|p| p.dependencies.get(alias))
            {
                let pinned_dir = pin
                    .as_ref()
                    .map(|id| location(self.root, &self.cache.join(id)))
                    .transpose()?;
                if pinned_dir.as_ref() != Some(edge) {
                    return Err("cannot identify the old absolute Git origin in a format-1 lock; migrate from the original project location or specify a full commit in the manifest".into());
                }
            }
        }
        if pin
            .as_ref()
            .is_some_and(|p| !valid_oid(p) || (valid_oid(&selector) && p != &selector))
        {
            return Err(format!("invalid locked commit for {key} {selector}"));
        }
        let commit = self.checkout(&remote, &selector, pin.as_deref())?;
        if self.old.format == 1 {
            self.legacy_git
                .entry(previous_key.clone())
                .or_default()
                .insert(selector.clone(), commit.clone());
        }
        let dir = self.cache.join(&commit);
        self.lock
            .git
            .entry(key)
            .or_default()
            .insert(selector, commit);
        self.visit(&dir, Some(&dir))?;
        Ok(dir)
    }

    fn checkout(&mut self, source: &str, selector: &str, pin: Option<&str>) -> Result<String> {
        if let Some(commit) = pin {
            let dir = self.cache.join(commit);
            if self.verified.contains(commit) {
                return Ok(commit.into());
            }
            if dir.exists() {
                if canonical(&dir)? != dir
                    || git(&dir, &["rev-parse", "HEAD"])? != commit
                    || !git(
                        &dir,
                        &[
                            "status",
                            "--porcelain",
                            "--untracked-files=all",
                            "--ignored",
                        ],
                    )?
                    .is_empty()
                {
                    return Err(format!("modified cached Git checkout {}", dir.display()));
                }
                validate_git_tree(&dir, commit)?;
                self.verified.insert(commit.to_owned());
                return Ok(commit.into());
            }
        }
        if self.offline {
            return Err(format!(
                "missing offline pin or cached checkout for {source} {selector}"
            ));
        }
        let temp = tempfile::tempdir_in(&self.cache).map_err(|e| e.to_string())?;
        let dir = temp.path();
        git(dir, &["init", "--quiet", "--template="])?;
        git(
            dir,
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-recurse-submodules",
                "--depth=1",
                "--",
                source,
                pin.unwrap_or(selector),
            ],
        )?;
        let commit = git(dir, &["rev-parse", "--verify", "FETCH_HEAD^{commit}"])?;
        if !valid_oid(&commit)
            || pin.is_some_and(|p| p != commit)
            || (valid_oid(selector) && selector != commit)
        {
            return Err(format!("unexpected fetched commit {commit}"));
        }
        let dest = self.cache.join(&commit);
        if dest.exists() {
            return self.checkout(source, selector, Some(&commit));
        }
        git(dir, &["checkout", "--quiet", "--detach", &commit])?;
        validate_git_tree(dir, &commit)?;
        fs::rename(dir, &dest).map_err(|e| format!("cache {}: {e}", dest.display()))?;
        self.verified.insert(commit.clone());
        Ok(commit)
    }
}

fn check_in_tree(path: &Path, tree: &Path) -> Result<()> {
    if path.starts_with(tree) && !path.starts_with(tree.join(".git")) {
        Ok(())
    } else {
        Err(format!("{} escapes pinned Git tree", path.display()))
    }
}

fn validate_git_tree(dir: &Path, commit: &str) -> Result<()> {
    let entries = git(dir, &["ls-tree", "-rz", commit])?;
    for entry in entries.split_terminator('\0') {
        let (header, name) = entry.split_once('\t').ok_or("invalid git ls-tree output")?;
        if header.starts_with("160000 ") {
            return Err(format!("Git submodule {name} has no package lock entry"));
        }
        if header.starts_with("120000 ") {
            let path = dir.join(name);
            if fs::read_link(&path)
                .map_err(|e| e.to_string())?
                .is_absolute()
            {
                return Err(format!("{name} has a non-relocatable absolute symlink"));
            }
            check_in_tree(&canonical(&path)?, dir)?;
        }
    }
    Ok(())
}

fn valid_oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = Command::new("git");
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            cmd.env_remove(key);
        }
    }
    let out = cmd
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "https:file")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(args)
        .output()
        .map_err(|e| format!("run git {}: {e}", args[0]))?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    String::from_utf8(out.stdout)
        .map(|s| s.trim().to_owned())
        .map_err(|_| format!("git {} returned a non-UTF-8 path or value", args[0]))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn package(dir: &Path, name: &str, dependencies: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join("pristine.toml"), format!(
            "[crate]\nname = '{name}'\nversion = '0.1.0'\nrealm = 'shared'\ncapabilities = [\n 'reads',\n]\n[dependencies]\n{dependencies}\n"
        )).unwrap();
    }

    #[test]
    fn resolves_aliases_and_diamonds_relative_to_each_manifest() {
        let temp = tempfile::tempdir().unwrap();
        let base = canonical(temp.path()).unwrap();
        let root = base.join("root");
        package(
            &root,
            "game",
            "left = {path = '../lib'}\nother = {path = '../common'}",
        );
        package(
            &base.join("lib"),
            "library",
            "renamed = { path = '../common' }",
        );
        package(&base.join("common"), "shared-types", "");
        let result = resolve(&root, false).unwrap();
        assert_eq!(result.root, root);
        assert_eq!(result.packages.len(), 3);
        assert_eq!(
            result.packages[&root].dependencies["left"],
            base.join("lib")
        );
        let lib = &result.packages[&base.join("lib")];
        assert_eq!(
            (&lib.name, &lib.version, &lib.directory),
            (&"library".into(), &"0.1.0".into(), &base.join("lib"))
        );
        assert_eq!(
            lib.dependencies["renamed"],
            result.packages[&root].dependencies["other"]
        );
        let lock = fs::read_to_string(root.join("pristine.lock")).unwrap();
        assert!(!lock.contains(base.to_str().unwrap()));
        assert!(resolve(&root, true).is_ok());
        package(&base.join("common"), "new-name", "");
        assert!(resolve(&root, true).unwrap_err().contains("differs"));
        assert_eq!(
            fs::read_to_string(root.join("pristine.lock")).unwrap(),
            lock
        );
    }

    #[test]
    fn catches_cycles_and_conflicting_crate_names_before_locking() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        package(root, "root", "lib = {path='lib'}");
        package(&root.join("lib"), "lib", "again = {path='..'}");
        assert!(resolve(root, false)
            .unwrap_err()
            .contains("dependency cycle"));
        package(&root.join("lib"), "root", "");
        assert!(resolve(root, false)
            .unwrap_err()
            .contains("conflicting locations"));
        assert!(!root.join("pristine.lock").exists());
    }

    #[test]
    fn rejects_ambiguous_malformed_and_unsupported_dependencies() {
        let temp = tempfile::tempdir().unwrap();
        for (dep, msg) in [
            ("x = {git='.', path='.'}", "path dependency"),
            ("x = {git='.', branch='main', tag='v1'}", "only one"),
            ("x = {git='ext::false'}", "git source"),
            ("x = {git='.', rev='--help'}", "full lowercase commit"),
            ("x = {git='.', tag='bad..tag'}", "check-ref-format"),
            ("x = {version='latest'}", "unknown field"),
            ("x = {path='.'}\nx = {path='.'}", "duplicate"),
        ] {
            package(temp.path(), "a", dep);
            let error = resolve(temp.path(), false).unwrap_err();
            assert!(error.contains(msg), "{error}");
        }
    }

    fn commit(dir: &Path) -> String {
        git(dir, &["add", "."]).unwrap();
        git(
            dir,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-qm",
                "test",
            ],
        )
        .unwrap();
        git(dir, &["rev-parse", "HEAD"]).unwrap()
    }

    #[test]
    fn inspection_can_cache_git_and_reuse_pins_without_publishing_a_lock() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        let repo = temp.path().join("origin");
        package(&repo, "library", "");
        git(&repo, &["init", "--quiet", "--template="]).unwrap();
        let first = commit(&repo);
        package(&project, "game", "dep = {git='../origin'}");

        let checkout = || {
            let graph = resolve_graph(&project, ResolveMode::Inspect).unwrap();
            graph.packages[&graph.root].dependencies["dep"].clone()
        };
        let dir = checkout();
        assert_eq!(dir.file_name().unwrap().to_str().unwrap(), first);
        let lockfile = project.join("pristine.lock");
        assert!(!lockfile.exists());
        resolve(&project, false).unwrap();
        let lock = fs::read(&lockfile).unwrap();
        fs::write(repo.join("extra"), "new revision").unwrap();
        assert_ne!(commit(&repo), first);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(checkout(), dir);
        assert!(!dir.join("extra").exists());
        assert_eq!(fs::read(lockfile).unwrap(), lock);
    }

    #[test]
    fn pinned_tag_survives_moved_ref_lost_origin_and_cold_cache() {
        let temp = tempfile::tempdir().unwrap();
        let project = temp.path().join("project");
        let repo = temp.path().join("origin");
        package(&repo, "library", "local = {path='inner'}");
        package(&repo.join("inner"), "inner", "");
        git(&repo, &["init", "--quiet", "--template="]).unwrap();
        let first = commit(&repo);
        git(&repo, &["tag", "stable"]).unwrap();
        package(&project, "game", "dep = {git='../origin', tag='stable'}");
        let original = resolve(&project, false).unwrap();
        let checkout = original.packages[&original.root].dependencies["dep"].clone();
        assert_eq!(checkout.file_name().unwrap().to_str().unwrap(), first);
        assert_eq!(
            original.packages[&checkout].dependencies["local"],
            checkout.join("inner")
        );
        let lock = fs::read(project.join("pristine.lock")).unwrap();
        fs::write(repo.join("extra"), "new revision").unwrap();
        assert_ne!(commit(&repo), first);
        git(&repo, &["tag", "-f", "stable"]).unwrap();

        fs::remove_dir_all(&checkout).unwrap();
        assert!(resolve(&project, true)
            .unwrap_err()
            .contains("missing offline"));
        resolve(&project, false).unwrap();
        assert!(!checkout.join("extra").exists());
        fs::remove_dir_all(&repo).unwrap();
        resolve(&project, true).unwrap();
        assert_eq!(lock, fs::read(project.join("pristine.lock")).unwrap());

        fs::write(checkout.join("rogue.pr"), "dirty").unwrap();
        assert!(resolve(&project, true)
            .unwrap_err()
            .contains("modified cached"));
    }

    #[test]
    fn absolute_git_pin_survives_lock_upgrade_and_project_move() {
        let temp = tempfile::tempdir().unwrap();
        let base = canonical(temp.path()).unwrap();
        let repo = base.join("origin");
        let project = base.join("project");
        package(&repo, "library", "");
        git(&repo, &["init", "--quiet", "--template="]).unwrap();
        let first = commit(&repo);
        package(
            &project,
            "game",
            &format!("dep = {{ git = '{}' }}", repo.display()),
        );
        resolve(&project, false).unwrap();
        let path = project.join("pristine.lock");
        let current = fs::read(&path).unwrap();
        let (mut legacy, _) = read::<Lock>(&path).unwrap();
        legacy.format = 1;
        let refs = legacy
            .git
            .remove(&format!("absolute:{}", repo.display()))
            .unwrap();
        legacy.git.insert("path:../origin".into(), refs);
        let legacy_bytes = toml::to_string_pretty(&legacy).unwrap();
        fs::write(&path, &legacy_bytes).unwrap();
        fs::write(repo.join("change"), "second revision").unwrap();
        assert_ne!(commit(&repo), first);
        resolve(&project, true).unwrap();
        assert_eq!(fs::read(&path).unwrap(), current);

        let parent = base.join("nested");
        fs::create_dir(&parent).unwrap();
        let moved = parent.join("project");
        fs::rename(project, &moved).unwrap();
        for offline in [true, false] {
            let graph = resolve(&moved, offline).unwrap();
            let checkout = &graph.packages[&graph.root].dependencies["dep"];
            assert_eq!(checkout.file_name().unwrap().to_str().unwrap(), first);
            assert_eq!(fs::read(moved.join("pristine.lock")).unwrap(), current);
        }
        // After the move the legacy path can be missing or collide with a
        // different repository's pin. Neither authorizes changing this edge.
        let colliding_key = format!("path:{}", location(&moved, &repo).unwrap());
        for collides in [false, true] {
            if collides {
                legacy.git.insert(
                    colliding_key.clone(),
                    BTreeMap::from([("HEAD".into(), git(&repo, &["rev-parse", "HEAD"]).unwrap())]),
                );
            }
            let bytes = toml::to_string_pretty(&legacy).unwrap();
            fs::write(moved.join("pristine.lock"), &bytes).unwrap();
            for offline in [false, true] {
                assert!(resolve(&moved, offline)
                    .unwrap_err()
                    .contains("format-1 lock"));
                assert_eq!(
                    fs::read(moved.join("pristine.lock")).unwrap(),
                    bytes.as_bytes()
                );
            }
        }
    }

    #[test]
    fn rejects_git_path_dependency_outside_the_pinned_tree() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("origin");
        let project = temp.path().join("project");
        package(&repo, "library", "outside = {path='..'}");
        git(&repo, &["init", "--quiet", "--template="]).unwrap();
        commit(&repo);
        package(&project, "game", "dep = {git='../origin'}");
        assert!(resolve(&project, false)
            .unwrap_err()
            .contains("escapes pinned Git tree"));
        assert!(!project.join("pristine.lock").exists());
    }
}
