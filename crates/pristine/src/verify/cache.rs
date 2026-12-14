//! Only a completed declaration proof is reusable. Every diagnostic and release
//! assumption is reconstructed from the current checked module.
use super::{solver, Function, Module, Outcome};
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

#[derive(Clone, Default)]
pub(crate) struct Inputs(Sha256);

impl Inputs {
    pub(crate) fn digest(&self) -> [u8; 32] {
        self.0.clone().finalize().into()
    }

    pub(crate) fn add(&mut self, field: &[u8]) {
        self.0.update((field.len() as u64).to_le_bytes());
        self.0.update(field);
    }

    // Include the original declaration site independently of symbol allocation.
    // In particular, flattening submodules can preserve text but change scope.
    fn declaration(&mut self, f: &Function) {
        self.add(f.name.text.as_bytes());
        let mut span = f.name.span;
        if let Some(source) = &f.source {
            let (file, local) = source
                .resolve(span)
                .unwrap_or_else(|| (source.clone(), span));
            self.add(file.path.as_os_str().as_encoded_bytes());
            span = local;
        } else {
            self.add(b"");
        }
        self.add(&(span.start as u64).to_le_bytes());
        self.add(&(span.end as u64).to_le_bytes());
    }
}

fn file_hash(path: &Path) -> Option<[u8; 32]> {
    let mut sha = Sha256::new();
    io::copy(&mut std::fs::File::open(path).ok()?, &mut sha).ok()?;
    Some(sha.finalize().into())
}

pub(super) struct Cache {
    directory: PathBuf,
    inputs: Inputs,
    trace: bool,
}

fn user_cache_dir() -> Option<PathBuf> {
    let absolute = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = absolute("XDG_CACHE_HOME").or_else(|| {
        if cfg!(windows) {
            absolute("LOCALAPPDATA")
        } else {
            absolute("HOME").map(|p| {
                p.join(if cfg!(target_os = "macos") {
                    "Library/Caches"
                } else {
                    ".cache"
                })
            })
        }
    })?;
    Some(base.join("pristine/proofs"))
}

impl Cache {
    pub(super) fn open(module: &Module) -> Option<Self> {
        let directory = match std::env::var_os("PRISTINE_PROOF_CACHE") {
            Some(value) if value == "off" || value.is_empty() => return None,
            Some(path) => PathBuf::from(path),
            None => user_cache_dir()?,
        };
        let mut inputs = module.proof_inputs.clone();
        inputs.add(b"pristine-declared-proof-v2");
        // The executing image covers the compiler, verifier, embedded runtime
        // model, build features and fixed solver command-line options.
        static COMPILER: OnceLock<Option<[u8; 32]>> = OnceLock::new();
        inputs.add(
            COMPILER
                .get_or_init(|| file_hash(&std::env::current_exe().ok()?))
                .as_ref()?,
        );
        let executable = solver::executable();
        let version = Command::new(&executable).arg("-version").output().ok()?;
        if !version.status.success()
            || !version.stderr.is_empty()
            || !version.stdout.starts_with(b"Z3 version ")
        {
            return None;
        }
        inputs.add(&file_hash(&executable)?);
        inputs.add(&version.stdout);
        inputs.add(&solver::timeout_ms().ok()?.to_le_bytes());
        // Package checking promotes entry and return boundaries in phases.
        for f in &module.functions {
            inputs.declaration(f);
            inputs.add(&[f.checked_entry as u8, f.checked_return as u8]);
        }
        Some(Self {
            directory,
            inputs,
            trace: std::env::var_os("PRISTINE_PROOF_CACHE_TRACE").as_deref() == Some("1".as_ref()),
        })
    }
}

pub(super) fn declared(cache: Option<&Cache>, module: &Module, f: &Function) -> Outcome {
    let Some(cache) = cache else {
        return super::declared(module, f);
    };
    let mut inputs = cache.inputs.clone();
    inputs.declaration(f);
    let key = format!("{:x}", inputs.0.finalize());
    let path = cache.directory.join(&key);
    let entry = format!("pristine proved v2 {key}\n");
    let hit = std::fs::File::open(&path).is_ok_and(|file| {
        let mut bytes = Vec::with_capacity(entry.len() + 1);
        file.take(entry.len() as u64 + 1)
            .read_to_end(&mut bytes)
            .is_ok()
            && bytes == entry.as_bytes()
    });
    if cache.trace {
        eprintln!(
            "proof cache {} {}",
            if hit { "hit" } else { "miss" },
            f.name.text
        );
    }
    if hit {
        return Outcome::Proved;
    }
    let outcome = super::declared(module, f);
    if outcome == Outcome::Proved {
        // A failed write only loses an optimization. Readers observe either the
        // complete old entry or the complete replacement in the same directory.
        let _ = store(&cache.directory, &path, entry.as_bytes());
    }
    outcome
}

fn store(directory: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
    std::fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    file.write_all(bytes)?;
    file.persist(path)?;
    Ok(())
}
