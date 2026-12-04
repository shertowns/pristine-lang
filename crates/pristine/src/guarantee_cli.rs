use super::{diagnostic, InputError, Path, PathBuf};
use pristine::guarantees::{compare, generate, Summary};
use std::fs;

fn read(path: &Path, snapshot: bool) -> Result<Summary, String> {
    if snapshot && path.extension().is_some_and(|ext| ext == "json") && !path.is_dir() {
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        return Summary::from_json(&bytes).map_err(|e| format!("{}: {e}", path.display()));
    }
    generate(path).map_err(|e| match e {
        InputError::Source(d) => diagnostic(path, d, false),
        InputError::Verification(r) => diagnostic(path, r.diagnostic, false),
        InputError::Load(s) => s,
    })
}

pub(super) fn run(diff: bool, args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut json = false;
    let mut paths = Vec::new();
    for arg in args {
        if arg == "--json" && !json {
            json = true;
        } else if arg.starts_with('-') {
            return Err(format!("unexpected argument {arg}"));
        } else {
            paths.push(PathBuf::from(arg));
        }
    }
    let output = match (diff, paths.as_slice()) {
        (false, [path]) => {
            let summary = read(path, false)?;
            if json {
                serde_json::to_string_pretty(&summary).unwrap()
            } else {
                summary.readable()
            }
        }
        (true, [old, new]) => {
            let result = compare(&read(old, true)?, &read(new, true)?);
            if json {
                serde_json::to_string_pretty(&result).unwrap()
            } else {
                result.readable()
            }
        }
        _ => return Err(super::HELP.into()),
    };
    println!("{}", output.trim_end());
    Ok(())
}
