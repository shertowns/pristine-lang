//! Replay and local test-cache identities are content based. Do not rely on
//! the mtime, a version label, or a particular installation path.
use sha2::{Digest, Sha256};
use std::env;
use std::path::Path;

pub(super) fn digest(path: &Path) -> Result<String, String> {
    let mut input =
        std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
    let mut hash = Sha256::new();
    std::io::copy(&mut input, &mut hash)
        .map_err(|e| format!("cannot fingerprint {}: {e}", path.display()))?;
    Ok(format!("{:x}", hash.finalize()))
}

pub(super) fn compiler() -> Result<String, String> {
    let exe = digest(&env::current_exe().map_err(|e| e.to_string())?)?;
    match pristine::bindings::override_digest() {
        Some(api) => Ok(format!("{:x}", Sha256::digest(format!("{exe}:{api}")))),
        None => Ok(exe),
    }
}

pub(super) fn lune() -> Result<String, String> {
    let runner = super::lune_runner();
    if runner.components().count() > 1 {
        return digest(&runner);
    }
    for dir in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        let candidate = dir.join(&runner);
        if candidate.is_file() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if std::fs::metadata(&candidate).is_ok_and(|m| m.permissions().mode() & 0o111 == 0)
                {
                    continue;
                }
            }
            return digest(&candidate);
        }
    }
    Err(format!("cannot find {} in PATH", runner.display()))
}

// A multi-seed test campaign and its reductions share the very same tools.
// Hash each executable once per CLI process, not once per candidate.
pub(super) fn test_tools(use_lune: bool) -> Result<serde_json::Value, (&'static str, String)> {
    use std::sync::OnceLock;
    static COMPILER: OnceLock<Result<String, String>> = OnceLock::new();
    static LUNE: OnceLock<Result<String, String>> = OnceLock::new();
    let compiler = COMPILER
        .get_or_init(compiler)
        .clone()
        .map_err(|e| ("pristine", e))?;
    let runner = use_lune
        .then(|| LUNE.get_or_init(lune).clone())
        .transpose()
        .map_err(|e| ("lune", e))?;
    Ok(serde_json::json!([compiler, runner]))
}
