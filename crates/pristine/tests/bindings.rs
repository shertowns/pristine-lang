use pristine::bindings::lookup;
use pristine_packages::effects::{Context, Effect, Effects};
use pristine_packages::Realm;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[test]
fn inheritance_security_and_effects_are_checked_separately() {
    let wait = lookup("Folder", "WaitForChild", "call").unwrap();
    assert_eq!(wait.declared_on, "Instance");
    assert_eq!(wait.engine_parameters[1].name, "timeOut");
    assert_eq!(wait.overloads.len(), 1);
    assert_eq!(
        wait.overloads[0].arguments,
        ["string", "finite_positive_seconds"]
    );
    assert_eq!(wait.overloads[0].returns, ["Option<Instance>"]);
    assert_eq!(
        wait.contract().unwrap().invocation,
        Effects::from([Effect::Reads, Effect::Yields])
    );
    assert!(wait.check_ordinary(Realm::Client).is_ok());

    let parent = lookup("Folder", "Parent", "write").unwrap();
    assert_eq!(parent.declared_on, "Instance");
    assert_eq!(parent.result_handling, "owned_parent_transfer");
    assert_eq!(parent.overloads[0].arguments, ["Instance"]);
    assert_eq!(
        parent.contract().unwrap().invocation,
        Effects::from([Effect::Writes])
    );
    assert!(parent.check_ordinary(Realm::Client).is_ok());
    assert!(lookup("DataStore", "Parent", "write")
        .unwrap()
        .check_ordinary(Realm::Server)
        .is_err());
    assert!(lookup("Folder", "Parent", "read").is_err());

    let update = lookup("DataStore", "UpdateAsync", "call").unwrap();
    assert_eq!(update.declared_on, "GlobalDataStore");
    assert_eq!(update.realm, "server");
    assert_eq!(update.adapter.as_deref(), Some("store"));
    assert!(update.check_ordinary(Realm::Server).is_err());
    assert!(lookup("DataStore", "Name", "read")
        .unwrap()
        .check_ordinary(Realm::Server)
        .is_err());
    assert_eq!(update.engine_type.name, "Tuple");
    assert_eq!(
        update.overloads[0].returns,
        ["Option<StoreValue>", "Option<DataStoreKeyInfo>"]
    );
    let callback = update.callback.as_ref().unwrap();
    let bound = callback.contract().unwrap();
    assert_eq!(bound.context, Context::NoYield);
    assert!(bound.invocation.is_empty());
    assert!(bound.check_call(&wait.contract().unwrap()).is_err());
    assert_eq!(callback.invocation, "retry_on_conflict");
    assert_eq!(callback.nil, "cancel_without_write");
    assert_eq!(
        callback.returns.iter().map(Vec::len).collect::<Vec<_>>(),
        [1, 1, 2, 3]
    );
    let update_contract = update.contract().unwrap();
    assert_eq!(
        update_contract.authority,
        Effects::from([Effect::Io("datastore"), Effect::Yields])
    );

    assert!(lookup("AudioPlayer", "IsPlaying", "read")
        .unwrap()
        .check_ordinary(Realm::Server)
        .is_ok());
    let write = lookup("AudioPlayer", "IsPlaying", "write").unwrap();
    assert_eq!(write.security, "RobloxSecurity");
    assert!(write.check_ordinary(Realm::Server).is_err());
    assert!(lookup("Folder", "ClassName", "write")
        .unwrap()
        .check_ordinary(Realm::Client)
        .is_err());
    assert!(lookup("Folder", "Name", "write")
        .unwrap()
        .check_ordinary(Realm::Client)
        .is_ok());
    assert!(lookup("Folder", "UpdateAsync", "call").is_err());
    assert!(lookup("Unknown", "Clone", "call").is_err());
}

#[test]
fn offline_cli_builds_reproducibly_and_lune_exercises_its_contracts() {
    let cli = env!("CARGO_BIN_EXE_pristine");
    let generate = || {
        let out = Command::new(cli)
            .args(["bindings", "generate"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let bytes = generate();
    assert_eq!(bytes, generate());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.json");
    fs::write(&path, bytes).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lune = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("../../tools/.bin/lune"));
    let result = Command::new(lune)
        .arg("run")
        .arg(root.join("tests/fixtures/bindings/mock.luau"))
        .arg(path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
