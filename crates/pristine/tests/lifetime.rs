mod support;
use pristine::{project::compile_input, EmitTarget};
use support::{assert_ok, cli, luau_analyze, temp_project};

const MANIFEST: &str = "[crate]\nname='lifetime'\nversion='1.0.0'\nrealm='server'\ncapabilities=['reads','writes','yields','marketplace']\n";

#[test]
fn scoped_cleanup_survives_reentry_late_ownership_and_stale_tasks() {
    let dir = temp_project(MANIFEST, include_str!("fixtures/lifetime.pr"));
    for flags in [
        &[][..],
        &["--backend", "lune", "--optimize", "0"],
        &["--release", "--optimize", "2"],
    ] {
        assert_ok(cli("test", dir.path(), flags));
    }
    let m = compile_input(dir.path()).ok().unwrap();
    for target in [EmitTarget::Module, EmitTarget::Tests] {
        let src = m.emit(target, None).unwrap();
        luau_analyze::check_clean("life", &src);
    }
}

#[test]
fn a_lifetime_is_a_synchronous_owner_and_cannot_submit_work() {
    for case in [
        "Engine.onCleanup(life,|| { sleep(1.0) })",
        "let t = TaskScope.new() life.own(t)",
        "dispose(life)",
        "let copy = Engine.lifetime(42)",
        "Engine.endLifetime(owner)",
        "let result = spawn(life) { () }",
    ] {
        let src=format!("test \"bad\" {{ let owner = Scope.new() let life = Engine.lifetime(owner) {case} dispose(owner) }}");
        let p = temp_project(MANIFEST, &src);
        assert!(!cli("check", p.path(), &[]).status.success(), "{case}");
    }
}

#[test]
fn cleanup_authority_does_not_replace_immediate_read_effects() {
    let source = r#"
        fn register(life: Lifetime, state: atom<int>, output: atom<int>)
            uses writes in no_yield authority(reads,writes)
        {
            Engine.onCleanup(life,|| { output.set(state.get()) })
        }
    "#;
    let project = temp_project(MANIFEST, source);
    let failure = cli("check", project.path(), &[]);
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("reads"));
}

#[test]
fn readiness_respawns_and_tag_lifecycle_agree_across_hosts() {
    let dir = temp_project(
        "[crate]\nname='lifetime'\nversion='1.0.0'\nrealm='server'\ncapabilities=['reads','writes']\n",
        include_str!("fixtures/world_events.pr"),
    );
    for flags in [
        &[][..],
        &["--backend", "lune", "--optimize", "0"],
        &["--release", "--optimize", "2"],
    ] {
        assert_ok(cli("test", dir.path(), flags));
    }
    let m = compile_input(dir.path()).ok().unwrap();
    for target in [EmitTarget::Module, EmitTarget::Tests] {
        let src = m.emit(target, None).unwrap();
        luau_analyze::check_clean("events", &src);
    }
    for source in [
        "pub fn bad(p: Player) -> bool uses reads { Engine.connected(p) }",
        "pub fn bad(p: Player, s: Lifetime) uses reads,writes { Engine.presenceChanged(s,p,|| {}) }",
        "pub fn bad(p: Player, s: Lifetime) uses reads,writes { Engine.characterRemoving(s,p,|c| {}) }",
    ] {
        let p=temp_project(&MANIFEST.replace("server","client"),source);
        assert!(!cli("check",p.path(),&[]).status.success(),"{source}");
    }
}

#[test]
fn scope_transfers_cannot_form_cycles_or_reset_lifetime_depth() {
    for (body, why) in [
        (
            "let root = Scope.new() let life = Engine.lifetime(root) life.own(root)",
            "cyclic lifetime ownership",
        ),
        (
            r#"
        let root = Scope.new()
        var at = Engine.lifetime(root)
        for i in range(0,64) {
            let bridge = Scope.new()
            let next = Engine.lifetime(bridge)
            let parent = at
            parent.own(bridge)
            at = next
        }
        dispose(root)
        "#,
            "lifetime nesting exceeds 64",
        ),
    ] {
        let project = temp_project(MANIFEST, &format!("test \"invalid\" {{ {body} }}"));
        assert_ok(cli("check", project.path(), &[]));
        for mode in [&[][..], &["--backend", "lune"], &["--release"]] {
            let out = cli("test", project.path(), mode);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                !out.status.success() && stderr.contains(why),
                "{mode:?}: {stderr}"
            );
        }
    }
}

#[test]
fn destruction_visits_siblings_and_tags_and_keeps_each_failure() {
    let dir = temp_project(MANIFEST, include_str!("fixtures/world_faults.pr"));
    for flags in [&[][..], &["--backend", "lune"], &["--release"]] {
        let out = cli("test", dir.path(), &[&["--json=v1"][..], flags].concat());
        assert!(!out.status.success());
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let faults = report["diagnostics"].as_array().unwrap();
        assert_eq!(faults.len(), 2, "{report}");
        assert_eq!(faults[0]["code"], "R0002");
        assert_eq!(faults[0]["span"]["line"], 11);
        // The three successful sibling listeners increment a counter. A
        // fifth failure in owner cleanup would signal a skipped listener.
        if flags.is_empty() {
            let attached = faults[0]["attached"].as_array().unwrap();
            assert_eq!(
                attached
                    .iter()
                    .map(|d| d["span"]["line"].as_u64().unwrap())
                    .collect::<Vec<_>>(),
                [13, 15, 17]
            );
        } else {
            let message = faults[0]["message"].as_str().unwrap();
            assert_eq!(message.matches("R0002").count(), 4, "{message}");
            assert_eq!(
                message.matches("attached cleanup failure").count(),
                3,
                "{message}"
            );
        }
        assert_eq!(faults[1]["code"], "E0301");
        assert_eq!(faults[1]["span"]["line"], 34);
        assert!(faults[1]["message"]
            .as_str()
            .unwrap()
            .contains("invalid or protected engine receiver"));
    }
}

#[test]
fn linked_destruction_invalidates_every_descendant_and_rolls_back_on_rejection() {
    use std::fs;
    use support::{cli_in, repo, run_lune_file};

    let project = temp_project(
        MANIFEST,
        r#"
        pub fn remove(parent: Instance) uses writes { Engine.destroy(parent) }
        pub fn inspect(parent: Instance, child: Instance) -> bool uses reads,writes {
            assert Engine.asBasePart(child) != None
            Engine.destroy(parent)
            Engine.destroy(child)
            Engine.asBasePart(child) == None && !Engine.inDataModel(child)
        }
        pub fn tag_after_destroy(parent: Instance, child: Instance) uses reads,writes {
            Engine.destroy(parent)
            Engine.addTag(child,"Ghost")
        }
    "#,
    );
    let root = project.path();
    let rojo = include_str!("../../../tools/studio/recovery/recovery.project.json")
        .replace("module recovery", "module lifetime");
    fs::write(root.join("tree.project.json"), rojo).unwrap();
    let script = repo().join("crates/pristine/tests/fixtures/destroy.luau");
    for level in ["0", "1", "2"] {
        let mut args = vec![
            "build",
            ".",
            "--rojo",
            "tree.project.json",
            "-o",
            "tree.rbxlx",
            "--optimize",
            level,
        ];
        if level != "0" {
            args.push("--release");
        }
        assert_ok(cli_in(root, &args));
        let path = root.join("tree.rbxlx");
        assert_eq!(luau_analyze::check_rbxlx("tree", &path), 2);
        let source = luau_analyze::rbxlx_sources(&path)
            .into_iter()
            .find(|code| code.contains("local function newEngine("))
            .unwrap();
        let module = root.join("tree.luau");
        fs::write(&module, source).unwrap();
        assert_eq!(
            run_lune_file(&script, &[module.to_str().unwrap(), level]).trim(),
            "confirmed"
        );
    }
}
