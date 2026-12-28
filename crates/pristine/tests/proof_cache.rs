use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn cli(command: &str, path: &Path, cache: &OsStr, timeout: &str) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
    cmd.arg(command).arg(path);
    if command == "verify" {
        cmd.arg("--json");
    }
    cmd.env("PRISTINE_PROOF_CACHE", cache)
        .env("PRISTINE_PROOF_CACHE_TRACE", "1")
        .env("PRISTINE_Z3_TIMEOUT_MS", timeout)
        .output()
        .unwrap()
}

fn traces(output: &Output, message: &str) {
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .any(|l| l == message),
        "{output:?}"
    );
}

#[test]
fn selected_solver_is_used_for_proofs_and_warm_cache_validation() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("game");
    fs::create_dir_all(project.join("src")).unwrap();
    let manifest = project.join("pristine.toml");
    let source = project.join("src/lib.pr");
    fs::write(
        &manifest,
        "[crate]\nname='game'\nversion='1.0.0'\nverify=true\n",
    )
    .unwrap();
    fs::write(
        &source,
        "pub fn f(x: int) -> int requires x > 0 ensures result == x { x }",
    )
    .unwrap();
    let cache = dir.path().join("cache");
    let mut name = PathBuf::from(std::env::var_os("PRISTINE_Z3").unwrap_or_else(|| "z3".into()));
    if name.extension().is_none() {
        name.as_mut_os_string().push(std::env::consts::EXE_SUFFIX);
    }
    let installed = if name.components().count() > 1 {
        name
    } else {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|dir| dir.join(&name))
            .find(|path| path.is_file())
            .expect("install Z3 to run the proof tests")
    }
    .canonicalize()
    .unwrap();
    let bin = dir.path().join("solver directory");
    fs::create_dir(&bin).unwrap();
    let alternate = bin.join(format!("solver{}", std::env::consts::EXE_SUFFIX));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&installed, &alternate).unwrap();
    #[cfg(not(unix))]
    fs::copy(&installed, &alternate).unwrap();
    let run = |cmd: &str, path: &Path, solver: &Path| {
        // Include the original directory for installations with adjacent DLLs.
        let search = std::env::join_paths([bin.as_path(), installed.parent().unwrap()]).unwrap();
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg(cmd)
            .arg(path)
            .env("PRISTINE_Z3", solver)
            .env("PATH", search)
            .env("PRISTINE_PROOF_CACHE", &cache)
            .env("PRISTINE_PROOF_CACHE_TRACE", "1")
            .output()
            .unwrap()
    };
    traces(
        &run("check", &project, &bin.join("solver")),
        "proof cache miss f",
    );
    traces(
        &run("check", &project, Path::new("solver")),
        "proof cache hit f",
    );
    traces(&run("check", &project, &alternate), "proof cache hit f");
    #[cfg(unix)]
    {
        let earlier = dir.path().join("not a binary");
        fs::create_dir(&earlier).unwrap();
        fs::write(earlier.join("solver"), "notes").unwrap();
        let search = std::env::join_paths([&earlier, &bin]).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_pristine"))
            .arg("check")
            .arg(&project)
            .env("PRISTINE_Z3", "solver")
            .env("PATH", search)
            .env("PRISTINE_PROOF_CACHE", &cache)
            .env("PRISTINE_PROOF_CACHE_TRACE", "1")
            .output()
            .unwrap();
        traces(&output, "proof cache hit f");
        let denied = run("check", &project, &earlier.join("solver"));
        assert!(!denied.status.success());
        assert!(String::from_utf8_lossy(&denied.stderr).contains("executable permissions"));
    }
    let missing = dir.path().join("missing solver");
    let out = run("check", &project, &missing);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("PRISTINE_Z3"),
        "{out:?}"
    );
    assert!(run("check", &source, &missing).status.success());
    let advisory = run("verify", &source, &installed);
    assert!(advisory.status.success(), "{advisory:?}");
    assert!(String::from_utf8_lossy(&advisory.stdout).contains("Callers must validate"));
    let enforced = run("verify", &project, &installed);
    assert!(enforced.status.success(), "{enforced:?}");
    let message = String::from_utf8_lossy(&enforced.stdout);
    assert!(
        message.contains("satisfying the declared preconditions"),
        "{message}"
    );
    assert!(!message.contains("Callers must validate"));
}

#[test]
fn warm_cold_corrupt_and_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let cache_dir = dir.path().join("cache");
    let cache = cache_dir.as_os_str();
    let path = dir.path().join("f.pr");
    let source = "fn identity(x: int) -> int ensures result == x { x }";
    fs::write(&path, source).unwrap();
    let verify = |cache: &OsStr, timeout| cli("verify", &path, cache, timeout);
    let disabled = verify("off".as_ref(), "3000");
    assert!(disabled.status.success(), "{disabled:?}");
    assert!(disabled.stderr.is_empty());
    let cold = verify(cache, "3000");
    traces(&cold, "proof cache miss identity");
    let entry = fs::read_dir(cache_dir.as_path())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let warm = verify(cache, "3000");
    traces(&warm, "proof cache hit identity");
    assert_eq!(disabled.stdout, warm.stdout);
    traces(&verify(cache, "2999"), "proof cache miss identity");
    for bad in ["pristine proved v1 ", "pristine proved v1 wrong-key\n"] {
        fs::write(&entry, bad).unwrap();
        let recovered = verify(cache, "3000");
        traces(&recovered, "proof cache miss identity");
        assert_eq!(recovered.stdout, disabled.stdout);
        traces(&verify(cache, "3000"), "proof cache hit identity");
    }
    let unavailable = dir.path().join("regular-file");
    fs::write(&unavailable, "unusable cache directory").unwrap();
    let fallback = verify(unavailable.as_os_str(), "3000");
    assert!(fallback.status.success(), "{fallback:?}");
    assert_eq!(fallback.stdout, disabled.stdout);
    let invalid_setting = verify(cache, "invalid");
    assert!(!invalid_setting.status.success());
    assert!(
        String::from_utf8_lossy(&invalid_setting.stderr).contains("invalid PRISTINE_Z3_TIMEOUT_MS")
    );
    fs::write(&path, source.replace("result == x", "result > x")).unwrap();
    for _ in 0..2 {
        let rejected = verify(cache, "3000");
        traces(&rejected, "proof cache miss identity");
        assert!(!rejected.status.success());
        assert!(String::from_utf8_lossy(&rejected.stderr).contains("refuted"));
    }
}

#[test]
fn default_cache_uses_the_users_cache_directory() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("checkout");
    fs::create_dir(&project).unwrap();
    fs::write(
        project.join("f.pr"),
        "fn f() -> int ensures result == 0 { 0 }",
    )
    .unwrap();
    let user_cache = dir.path().join("user-cache");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(&project)
            .args(["verify", "f.pr"])
            .env_remove("PRISTINE_PROOF_CACHE")
            .env_remove("PRISTINE_Z3_TIMEOUT_MS")
            .env("XDG_CACHE_HOME", &user_cache)
            .env("PRISTINE_PROOF_CACHE_TRACE", "1")
            .output()
            .unwrap()
    };
    traces(&run(), "proof cache miss f");
    traces(&run(), "proof cache hit f");
    assert!(user_cache.join("pristine/proofs").is_dir());
    assert_eq!(fs::read_dir(project).unwrap().count(), 1);
}

#[test]
fn verified_package_tracks_dependency_body_contract_type_and_release_checks() {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/contracts/accounts/boundary");
    for pkg in ["caller", "dependency"] {
        fs::create_dir_all(dir.path().join(pkg).join("src")).unwrap();
        for file in ["pristine.toml", "src/lib.pr"] {
            fs::copy(
                fixture.join(pkg).join(file),
                dir.path().join(pkg).join(file),
            )
            .unwrap();
        }
    }
    let types = dir.path().join("types");
    fs::create_dir_all(types.join("src")).unwrap();
    fs::write(
        types.join("pristine.toml"),
        "[crate]\nname='types'\nversion='1.0.0'\n",
    )
    .unwrap();
    let type_file = types.join("src/lib.pr");
    fs::write(&type_file, "pub type Coins = int").unwrap();
    let manifest = dir.path().join("dependency/pristine.toml");
    let original = fs::read_to_string(&manifest).unwrap();
    fs::write(
        &manifest,
        format!("{original}\n[dependencies]\nunits = {{ path = '../types' }}\n"),
    )
    .unwrap();
    let src = dir.path().join("dependency/src/lib.pr");
    let good = format!(
        "use units::Coins;\n{}",
        fs::read_to_string(&src)
            .unwrap()
            .replace("coins: int", "coins: Coins")
    );
    fs::write(&src, &good).unwrap();
    let caller = dir.path().join("caller");
    let cache = dir.path().join("cache");
    let run = |cmd| cli(cmd, &caller, cache.as_os_str(), "3000");
    let cold = run("check");
    assert!(cold.status.success(), "{cold:?}");
    traces(&cold, "proof cache miss purchase");
    traces(&run("check"), "proof cache hit purchase");
    let verified = run("verify");
    traces(&verified, "proof cache hit purchase");
    let uncached = cli("verify", &caller, "off".as_ref(), "3000");
    assert_eq!(verified.stdout, uncached.stdout);
    assert!(String::from_utf8_lossy(&verified.stdout).contains("normal_return_assumptions"));

    let caller_manifest = caller.join("pristine.toml");
    let metadata = fs::read_to_string(&caller_manifest).unwrap();
    fs::write(
        &caller_manifest,
        metadata.replace("verify = true", "verify = true\nrealm = 'server'"),
    )
    .unwrap();
    traces(&run("check"), "proof cache miss purchase");
    traces(&run("check"), "proof cache hit purchase");
    fs::write(&type_file, "type Amount = int\npub type Coins = Amount").unwrap();
    traces(&run("check"), "proof cache miss purchase");
    let bad_body = good.replace("{ account.coins - price }", "{ account.coins }");
    fs::write(&src, bad_body).unwrap();
    traces(&run("check"), "proof cache miss purchase");
    let warm = run("test");
    traces(&warm, "proof cache hit purchase");
    let disabled = cli("test", &caller, "off".as_ref(), "3000");
    for release in [warm, disabled] {
        assert!(!release.status.success());
        assert!(
            String::from_utf8_lossy(&release.stderr).contains("R0006"),
            "{release:?}"
        );
    }
    fs::write(
        &src,
        good.lines()
            .filter(|l| !l.contains("ensures account.coins"))
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    for _ in 0..2 {
        let check = run("check");
        traces(&check, "proof cache miss purchase");
        assert!(!check.status.success());
        assert!(String::from_utf8_lossy(&check.stderr).contains("V0002"));
    }
}
