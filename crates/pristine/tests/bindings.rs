mod support;

use pristine::bindings::{catalog, lookup};
use pristine::packages::effects::{Context, Effect, Effects};
use pristine::packages::Realm;
use std::fs;
use std::path::Path;
use std::process::Command;

#[test]
fn local_dump_selection_needs_no_python_network_or_temporary_files() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path();
    let raw = include_bytes!("fixtures/bindings/local_api.json");
    fs::write(work.join("studio dump.json"), raw).unwrap();
    fs::write(
        work.join("local.pr"),
        "fn mode(p: Roblox.NewClass) -> Enum.NewEnum uses reads, io(roblox) {
            if p.NewKey == Enum.NewEnum.Old { Enum.NewEnum.NewItem } else { p.NewKey }
        }",
    )
    .unwrap();
    let run = |source: &str, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pristine"));
        cmd.current_dir(work)
            .env("PATH", "")
            .env("PRISTINE_API_DUMP_OFFLINE", "1")
            .env("PRISTINE_API_DUMP", source);
        for key in ["TMPDIR", "TMP", "TEMP"] {
            cmd.env(key, work.join("missing"));
        }
        cmd.args(args).output().unwrap()
    };
    // An explicit --dump takes precedence over a stale environment override.
    let selected = support::assert_ok(run(
        "absent.json",
        &["bindings", "stats", "--dump", "studio dump.json"],
    ));
    let stats: serde_json::Value = serde_json::from_str(&selected).unwrap();
    assert_eq!(stats["build"], "local");
    assert_eq!(stats["classes"], 2);
    assert_eq!(stats["enums"], 2);
    assert_eq!(
        selected,
        support::assert_ok(run("studio dump.json", &["bindings", "stats"]))
    );
    support::assert_ok(run("studio dump.json", &["check", "local.pr"]));
    fs::write(work.join("studio dump.json"), "{").unwrap();
    let invalid = run("studio dump.json", &["bindings", "stats"]);
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("extraction failed"));
}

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

    let get = lookup("DataStore", "GetAsync", "call").unwrap();
    assert_eq!(get.overloads[0].arguments, ["string", "nil"]);
    assert_eq!(
        get.overloads[1].arguments,
        ["string", "DataStoreGetOptions"]
    );
    assert_eq!(get.overloads[0].returns, get.overloads[1].returns);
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
fn indexed_lookups_match_the_complete_sorted_catalog() {
    let rows = &catalog().unwrap().bindings;
    let mut previous = None;
    for row in rows {
        let key = (&row.receiver, &row.member, &row.access);
        assert!(previous.is_none_or(|prior| prior < key), "{key:?}");
        previous = Some(key);
        let found = lookup(&row.receiver, &row.member, &row.access).unwrap();
        assert_eq!(
            serde_json::to_value(found).unwrap(),
            serde_json::to_value(row).unwrap(),
            "{key:?}"
        );
    }
    // All inherit Instance.Name. The first lookup for any receiver must
    // never choose the realm or authority of any of the others.
    for (receiver, realm, adapter) in [
        ("InputAction", "client", Some("input")),
        ("Folder", "shared", None),
        ("Model", "server", Some("players")),
        ("Workspace", "shared", Some("world")),
        ("OrderedDataStore", "server", Some("store")),
        ("Instance", "shared", None),
    ] {
        let row = lookup(receiver, "Name", "read").unwrap();
        assert_eq!(row.declared_on, "Instance");
        assert_eq!(row.receiver, receiver);
        assert_eq!(row.realm, realm);
        assert_eq!(row.adapter.as_deref(), adapter);
        assert_eq!(row.check_ordinary(Realm::Shared).is_ok(), adapter.is_none());
    }
}

#[test]
fn offline_cli_builds_reproducibly_and_lune_exercises_its_contracts() {
    let cli = env!("CARGO_BIN_EXE_pristine");
    let generate = || {
        support::assert_ok(
            Command::new(cli)
                .args(["bindings", "generate"])
                .output()
                .unwrap(),
        )
        .into_bytes()
    };
    let bytes = generate();
    assert_eq!(bytes, generate());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog.json");
    let mock = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bindings/mock.luau");
    // Future LIVE deployments do not inherit the reviewed adapter policies
    // until they have been audited. The pinned output remains available.
    if pristine::bindings::api::embedded()
        .reviewed_api_sha256
        .is_some()
    {
        fs::write(&path, bytes).unwrap();
        support::run_lune_file(&mock, &[path.to_str().unwrap()]);
    }
    let reviewed = support::assert_ok(
        Command::new(cli)
            .args(["bindings", "generate", "--reviewed"])
            .output()
            .unwrap(),
    );
    fs::write(&path, reviewed).unwrap();
    support::run_lune_file(&mock, &[path.to_str().unwrap()]);
}

#[test]
fn game_service_catalog_keeps_native_authority_and_receipt_decisions_distinct() {
    for (receiver, member, access, realm) in [
        ("OrderedDataStore", "GetSortedAsync", "call", "server"),
        ("DataStorePages", "GetCurrentPage", "call", "server"),
        ("Player", "Presence", "read", "server"),
        ("Player", "CharacterRemoving", "connect", "server"),
        ("InputBinding", "UIButton", "write", "client"),
        ("InputAction", "Pressed", "connect", "client"),
        ("InputContext", "Priority", "write", "client"),
        ("Instance", "Destroying", "connect", "shared"),
        (
            "CollectionService",
            "GetInstanceAddedSignal",
            "call",
            "shared",
        ),
        (
            "CollectionService",
            "GetInstanceRemovedSignal",
            "call",
            "shared",
        ),
    ] {
        let row = lookup(receiver, member, access).unwrap();
        assert_eq!(row.realm, realm);
        assert!(row.check_ordinary(Realm::Server).is_err());
        assert!(row.check_ordinary(Realm::Client).is_err());
    }
    assert!(lookup("Player", "Presence", "write").is_err());
    for (member, access, index, result) in [
        ("ProcessReceipt", "install", 0, "ProductPurchaseDecision"),
        ("BindReceiptHandler", "call", 1, "ReceiptDecision"),
    ] {
        let row = lookup("MarketplaceService", member, access).unwrap();
        assert_eq!(row.realm, "server");
        let cb = row.callback.as_ref().unwrap();
        assert_eq!(cb.argument, index);
        assert_eq!(cb.returns, [vec![result]]);
        assert_eq!(cb.nil, "defer_until_confirmed");
    }
}

#[test]
fn nullable_buttons_and_inherited_ordered_value_slots_are_accurate() {
    assert_eq!(
        lookup("InputBinding", "UIButton", "read")
            .unwrap()
            .overloads[0]
            .returns,
        ["Option<GuiButton>"]
    );
    assert_eq!(
        lookup("OrderedDataStore", "GetSortedAsync", "call")
            .unwrap()
            .overloads[0]
            .returns,
        ["Result<DataStorePages, string>"]
    );
    assert_eq!(
        lookup("OrderedDataStore", "SetAsync", "call")
            .unwrap()
            .overloads[0]
            .arguments[1],
        "int"
    );
    assert_eq!(
        lookup("OrderedDataStore", "GetAsync", "call")
            .unwrap()
            .overloads[0]
            .returns,
        ["Result<Option<int>, string>"]
    );
    assert_eq!(
        lookup("OrderedDataStore", "UpdateAsync", "call")
            .unwrap()
            .callback
            .as_ref()
            .unwrap()
            .arguments,
        ["Option<int>", "nil"]
    );
}

#[test]
fn input_events_have_dump_verified_client_shapes() {
    for (name, args) in [
        ("WindowFocused", vec![]),
        ("WindowFocusReleased", vec![]),
        ("TextBoxFocused", vec!["TextBox"]),
        ("TextBoxFocusReleased", vec!["TextBox"]),
        ("GamepadDisconnected", vec!["UserInputType"]),
    ] {
        let binding = lookup("UserInputService", name, "connect").unwrap();
        assert_eq!(binding.realm, "client");
        assert_eq!(binding.callback.as_ref().unwrap().arguments, args);
    }
    assert_eq!(
        lookup("InputAction", "StateChanged", "connect")
            .unwrap()
            .callback
            .as_ref()
            .unwrap()
            .arguments,
        ["Variant"]
    );
    for prop in ["Up", "Down", "Left", "Right"] {
        assert_eq!(
            lookup("InputBinding", prop, "write").unwrap().overloads[0].arguments,
            ["KeyCode"]
        );
    }
}
