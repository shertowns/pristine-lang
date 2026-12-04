#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use pristine::{compile, EmitTarget};
use std::{fs, path::Path, process::Command};

#[test]
fn emitted_source_handoff() {
    let source = include_str!("fixtures/tasks/spawner.pr");
    let code = compile(source)
        .unwrap()
        .emit(EmitTarget::Module, None)
        .unwrap();
    luau_analyze::check("spawner", &code);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("compiled.luau"), code).unwrap();
    fs::write(dir.path().join("tasks.luau"), pristine::tasks::LUAU).unwrap();
    fs::write(
        dir.path().join("run.luau"),
        include_str!("fixtures/tasks/spawner.luau"),
    )
    .unwrap();
    let bin = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin");
    for (name, args) in [
        ("luau-analyze", &["tasks.luau", "run.luau"][..]),
        ("lune", &["run", "run.luau"][..]),
    ] {
        let out = Command::new(bin.join(name))
            .args(args)
            .current_dir(dir.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn imported_record_cannot_hide_a_spawner_capture() {
    use pristine::project::{compile_input, InputError};
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    for (path, text) in [
        ("pristine.toml", "[crate]\nname='app'\nversion='1.0.0'\nrealm='server'\ncapabilities=['writes','yields']\n[dependencies]\nlib={path='lib'}"),
        ("lib/pristine.toml", "[crate]\nname='lib'\nversion='1.0.0'\nrealm='server'\ncapabilities=['writes']"),
        ("lib/src/lib.pr", "record Envelope { value: Option<Spawner<writes>> }\npub fn wrap(h: Spawner<writes>) -> Envelope { Envelope { value: Some(h) } }\npub fn use_handle(e: Envelope) {}"),
    ] {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    fs::create_dir(root.join("src")).unwrap();
    let source = "use lib::wrap; use lib::use_handle;\nfn run() uses writes, yields {\nlet owner = TaskScope<writes>.new()\nlet handle = owner.spawner()\nlet envelope = wrap(handle)\nspawn(owner) { use_handle(envelope) }\njoin(owner)\n}";
    let file = root.join("src/lib.pr");
    fs::write(&file, source).unwrap();
    let Err(InputError::Source(d)) = compile_input(root) else {
        panic!("expected capture rejection")
    };
    let start = source.rfind("envelope").unwrap();
    assert_eq!(
        (d.code, d.span.start, d.span.end),
        ("E0230", start, start + 8),
        "{d:?}"
    );
    let control = source.replace(
        "spawn(owner) { use_handle(envelope) }",
        "use_handle(envelope)",
    );
    fs::write(file, control).unwrap();
    assert!(compile_input(root).is_ok());
}

#[test]
fn borrowed_handle_outlives_owner_but_cannot_cross_reference_modules() {
    let source = include_str!("fixtures/tasks/spawner.pr");
    let module = compile(source).unwrap();
    let expired = module.run("borrowed", &[]).unwrap();
    assert_eq!(
        module
            .run("after_owner", std::slice::from_ref(&expired))
            .unwrap(),
        pristine::Value::Bool(true)
    );
    let foreign = compile(source).unwrap();
    assert_eq!(
        foreign.run("after_owner", &[expired]).unwrap_err().code,
        "E0301"
    );
}
