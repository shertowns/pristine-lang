use super::*;
use std::io::Write;
use std::path::{Component, PathBuf};
use std::process::{Command, Stdio};

pub(super) fn executable() -> PathBuf {
    // Both the proof cache and the solver must use the very same executable.
    // Accept a path (including spaces) or an executable name, never shell text.
    let name = std::env::var_os("PRISTINE_Z3").unwrap_or_else(|| "z3".into());
    resolve_executable(
        name.into(),
        std::env::var_os("PATH").as_deref(),
        std::env::consts::EXE_SUFFIX,
    )
}

fn resolve_executable(mut name: PathBuf, path: Option<&std::ffi::OsStr>, suffix: &str) -> PathBuf {
    // On Windows Command can add .exe for us, but the cache hashes the file
    // directly. Normalize both explicit paths and bare names before lookup.
    if !suffix.is_empty() && name.file_name().is_some() && name.extension().is_none() {
        name.as_mut_os_string().push(suffix);
    }
    let mut parts = name.components();
    if !matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    ) {
        return name;
    }
    path.and_then(|path| {
        std::env::split_paths(path)
            .map(|p| p.join(&name))
            .find(|p| {
                let Ok(meta) = p.metadata() else { return false };
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    // A non-executable file earlier on PATH must not mask
                    // the installed solver or become its cache fingerprint.
                    if suffix.is_empty() && meta.permissions().mode() & 0o111 == 0 {
                        return false;
                    }
                }
                meta.is_file()
            })
    })
    .unwrap_or(name)
}

pub(super) fn timeout_ms() -> Check<u32> {
    match std::env::var_os("PRISTINE_Z3_TIMEOUT_MS") {
        None => Ok(3000),
        Some(ms) => ms
            .to_str()
            .and_then(|s| s.parse().ok())
            .filter(|n| *n > 0)
            .ok_or_else(|| Outcome::InvalidConfiguration("invalid PRISTINE_Z3_TIMEOUT_MS")),
    }
}

fn process_deadline(timeout_ms: u32) -> String {
    // Allow time for SMT parsing and model output outside check-sat.
    format!("-T:{}", timeout_ms.div_ceil(1000) + 2)
}

fn query(script: &str, assertion: &str, commands: &str) -> Check<String> {
    let timeout = timeout_ms()?;
    // Z3's process-wide deadline also bounds parsing and model generation.
    let mut child = Command::new(executable())
        .args(["-in", "-smt2", &process_deadline(timeout)])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Outcome::ToolError(
                    "Z3 was not found. Install z3 on PATH or set PRISTINE_Z3 to the solver executable".into(),
                )
            } else if e.kind() == std::io::ErrorKind::PermissionDenied {
                Outcome::ToolError(
                    "Cannot execute Z3. Check executable permissions or set PRISTINE_Z3 to an executable solver".into(),
                )
            } else {
                Outcome::ToolError(format!("starting Z3: {e}"))
            }
        })?;
    let written = write!(
        child.stdin.take().unwrap(),
        "(set-option :timeout {timeout})\n{script}(assert {assertion})\n(check-sat)\n{commands}\n"
    );
    let output = child
        .wait_with_output()
        .map_err(|e| Outcome::ToolError(format!("waiting for Z3: {e}")))?;
    let stdout = String::from_utf8(output.stdout)
        .map_err(|_| Outcome::ToolError("invalid Z3 output".into()))?;
    if stdout.lines().any(|line| line.trim() == "timeout") {
        return Err(Outcome::Timeout);
    }
    written.map_err(|e| Outcome::ToolError(format!("writing to Z3: {e}")))?;
    if !output.status.success() || !output.stderr.is_empty() {
        return Err(Outcome::ToolError(format!(
            "Z3 failed: {} {}",
            stdout.trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(stdout)
}

pub(super) fn sat(script: &str, assertion: &str) -> Check<bool> {
    let out = query(script, assertion, "(get-info :reason-unknown)")?;
    parse_status(&out)
}

fn parse_status(out: &str) -> Check<bool> {
    let (status, info) = out
        .trim()
        .split_once('\n')
        .ok_or_else(|| unknown("incomplete solver status"))?;
    // Windows solvers can emit CRLF. Accept only the CR immediately
    // preceding the line feed, keeping the rest of the response exact.
    let status = status.strip_suffix('\r').unwrap_or(status);
    match (status, info) {
        ("sat", r#"(:reason-unknown "")"#) => Ok(true),
        ("unsat", r#"(:reason-unknown "")"#) => Ok(false),
        ("unknown", r#"(:reason-unknown "timeout")"#) => Err(Outcome::Timeout),
        _ => Err(unknown(format!("Z3: {status} {info}"))),
    }
}

pub(super) fn model(script: &str, assertion: &str, types: &[Type]) -> Check<Vec<Value>> {
    if types.is_empty() {
        return Ok(Vec::new());
    }
    let names = (0..types.len())
        .map(|i| format!("p{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let out = query(script, assertion, &format!("(get-value ({names}))"))?;
    parse_model(&out, types)
}

// Parse only the precise get-value response requested above, including the
// standard SMT-LIB unary-minus representation. Reject extra or missing values.
fn parse_model(out: &str, types: &[Type]) -> Check<Vec<Value>> {
    let spaced = out.replace('(', " ( ").replace(')', " ) ");
    let mut tokens = spaced.split_whitespace();
    let invalid = || unknown("invalid scalar counterexample model");
    let take = |tokens: &mut std::str::SplitWhitespace<'_>, want: &str| {
        if tokens.next() == Some(want) {
            Ok(())
        } else {
            Err(invalid())
        }
    };
    take(&mut tokens, "sat")?;
    take(&mut tokens, "(")?;
    let mut values = Vec::new();
    for (i, ty) in types.iter().enumerate() {
        take(&mut tokens, "(")?;
        take(&mut tokens, &format!("p{i}"))?;
        let token = tokens.next().ok_or_else(invalid)?;
        let value = match (ty, token) {
            (Type::Bool, "true") => Value::Bool(true),
            (Type::Bool, "false") => Value::Bool(false),
            (ty, s) if ty.is_number() => {
                let hex = s
                    .strip_prefix("#x")
                    .filter(|h| h.len() == 16 && h.bytes().all(|c| c.is_ascii_hexdigit()))
                    .ok_or_else(invalid)?;
                let n = f64::from_bits(u64::from_str_radix(hex, 16).map_err(|_| invalid())?);
                if !n.is_finite() || matches!(ty, Type::Refined(bounds) if !bounds.contains(n)) {
                    return Err(invalid());
                }
                Value::Number(n)
            }
            (Type::Int, s) => {
                let negative = s == "(";
                let digits = if negative {
                    take(&mut tokens, "-")?;
                    tokens.next().ok_or_else(invalid)?
                } else {
                    s
                };
                if !digits.bytes().all(|c| c.is_ascii_digit()) {
                    return Err(invalid());
                }
                let n: i64 = digits.parse().map_err(|_| invalid())?;
                if n > MAX_INT {
                    return Err(invalid());
                }
                if negative {
                    take(&mut tokens, ")")?;
                }
                Value::Int(if negative { -n } else { n })
            }
            _ => return Err(invalid()),
        };
        take(&mut tokens, ")")?;
        values.push(value);
    }
    take(&mut tokens, ")")?;
    if tokens.next().is_some() {
        return Err(invalid());
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_solver_and_cache_use_the_same_executable() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin with spaces");
        std::fs::create_dir(&bin).unwrap();
        let name = bin.join("z3");
        let exe = bin.join("z3.exe");
        std::fs::write(&name, "unrelated file").unwrap();
        std::fs::write(&exe, "solver").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&name, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = std::env::join_paths([&bin]).unwrap();
        for candidate in [name.clone(), exe.clone(), "z3".into(), "z3.exe".into()] {
            assert_eq!(resolve_executable(candidate, Some(&path), ".exe"), exe);
        }
        assert_eq!(resolve_executable("z3".into(), Some(&path), ""), name);
        assert_eq!(
            resolve_executable("./z3".into(), Some(&path), ".exe"),
            PathBuf::from("./z3.exe")
        );
    }

    #[test]
    fn process_deadline_tracks_the_solver_timeout() {
        assert_eq!(process_deadline(3000), "-T:5");
        assert_eq!(process_deadline(5001), "-T:8");
        assert_eq!(process_deadline(u32::MAX), "-T:4294970");
    }

    #[test]
    fn solver_status_accepts_lf_and_crlf_without_relaxing_the_protocol() {
        for newline in ["\n", "\r\n"] {
            for (status, sat) in [("sat", true), ("unsat", false)] {
                let out = format!("{status}{newline}(:reason-unknown \"\"){newline}");
                assert_eq!(parse_status(&out), Ok(sat));
            }
            let timeout = format!("unknown{newline}(:reason-unknown \"timeout\"){newline}");
            assert_eq!(parse_status(&timeout), Err(Outcome::Timeout));
        }
        for out in [
            "unsat\r\r\n(:reason-unknown \"\")",
            "unsat\r\n(:reason-unknown \"\")\r\nsat",
            "unsat\r\n(error \"failure\")",
        ] {
            assert!(matches!(parse_status(out), Err(Outcome::Unknown(_))));
        }
    }

    #[test]
    fn unknown_timeout_and_malformed_status_never_prove() {
        assert_eq!(
            parse_status("unknown\n(:reason-unknown \"timeout\")"),
            Err(Outcome::Timeout)
        );
        for out in [
            "unknown\n(:reason-unknown \"incomplete\")",
            "unsat",
            "unsat\n(error \"failure\")",
            "sat\n(:reason-unknown \"\")\nunsat",
        ] {
            assert!(matches!(parse_status(out), Err(Outcome::Unknown(_))));
        }
    }

    #[test]
    fn fp_model_preserves_signed_zero_and_rejects_nonfinite_inputs() {
        let script = "(declare-const p0 (_ BitVec 64))";
        for bits in [0_u64, 1_u64 << 63, 1, f64::MAX.to_bits()] {
            let model = model(script, &format!("(= p0 #x{bits:016x})"), &[Type::Number]).unwrap();
            assert!(matches!(model[..], [Value::Number(x)] if x.to_bits() == bits));
        }
        for bad in ["#x7ff0000000000000", "#x7ff8000000000000", "#x001"] {
            assert!(parse_model(&format!("sat ((p0 {bad}))"), &[Type::Number]).is_err());
        }
    }

    #[test]
    fn model_requires_complete_typed_safe_values() {
        let types = [Type::Int, Type::Bool];
        assert_eq!(
            parse_model("sat ((p0 (- 9))(p1 true))", &types).unwrap(),
            [Value::Int(-9), Value::Bool(true)]
        );
        for bad in [
            "sat ((p0 1))",
            "sat ((p0 0)(p0 true))",
            "sat ((p0 9007199254740992)(p1 true))",
            "sat ((p0 1)(p1 0))",
            "unknown",
            "sat ((p0 1)(p1 true)) error",
        ] {
            assert!(parse_model(bad, &types).is_err());
        }
    }
}
