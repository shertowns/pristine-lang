mod support;

use pristine::packages::STANDARD_LIBRARY;
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use support::{assert_ok, cli, cli_in, luau_analyze, repo, temp_project};

const MANIFEST: &str =
    "[crate]\nname='portable'\nversion='1.0.0'\nrealm='shared'\n[dependencies]\n";
const CONSUMER: &str = r#"
use seq::{find, zip};
use options::ok_or;
use results::ok_value;
use stats::median;
use math::mix;

fn head<T>(items: Array<T>) -> Result<T, int> {
    let first = items.get(0)
    ok_or(first, 0)
}
pub fn probe() -> bool {
    let empty: Option<int> = None
    let items = [empty, Some(2)]
    let found = find(items, |x| x == empty)
    let pair = zip(items, ["a", "b"])
    let wanted: Option<Option<int>> = Some(empty)
    let lookup = ok_value(head(items))
    found == wanted && lookup == wanted && pair == [(empty, "a"), (Some(2), "b")] &&
        head(["a"]) == Ok("a") && median([4.0, 2.0]) == Some(mix(2.0, 4.0, 0.5))
}
test "nested optional" { assert probe() }
"#;

fn packages(realm: &str) -> Vec<&'static pristine::packages::StandardPackage> {
    STANDARD_LIBRARY
        .iter()
        .filter(|pkg| {
            let path = repo().join("std").join(pkg.name).join("pristine.toml");
            let text = fs::read_to_string(path).unwrap();
            let data: toml::Value = toml::from_str(&text).unwrap();
            let owner = data["crate"]["realm"].as_str().unwrap();
            owner == "shared" || owner == realm
        })
        .collect()
}

fn all_packages(realm: &str) -> String {
    let mut manifest = MANIFEST.replace("'shared'", &format!("'{realm}'"));
    for pkg in packages(realm) {
        let alias = if pkg.name == "arrays" {
            "seq"
        } else {
            pkg.name
        };
        let alias = alias.replace('/', "_");
        manifest.push_str(&format!("{alias} = {{ std = '{}' }}\n", pkg.name));
    }
    manifest
}

fn report(dir: &Path, flags: &[&str]) -> Value {
    let mut args = vec!["test", ".", "--json=v1", "--fail-empty"];
    args.extend(flags);
    let response: Value = serde_json::from_str(&assert_ok(cli_in(dir, &args))).unwrap();
    assert_eq!(response["outcome"], "ok");
    let result = &response["result"];
    assert_eq!(result["failed"], 0);
    assert_eq!(result["passed"], result["selected"]);
    result.clone()
}

#[test]
fn discovery_lists_all_packages_and_ships_their_exact_sources() {
    let dir = tempfile::tempdir().unwrap();
    let listing = assert_ok(cli_in(dir.path(), &["std"]));
    let mut names = Vec::new();
    for prefix in ["", "roblox"] {
        let base = repo().join("std");
        for entry in fs::read_dir(base.join(prefix)).unwrap() {
            let path = entry.unwrap().path();
            if path.join("pristine.toml").is_file() {
                names.push(
                    path.strip_prefix(&base)
                        .unwrap()
                        .to_string_lossy()
                        .replace(std::path::MAIN_SEPARATOR, "/"),
                );
            }
        }
    }
    names.sort();
    assert_eq!(listing.lines().collect::<Vec<_>>(), names);
    for name in names {
        let root = repo().join("std").join(&name);
        assert_eq!(
            assert_ok(cli_in(dir.path(), &["std", &name])),
            fs::read_to_string(root.join("src/lib.pr")).unwrap()
        );
        assert_ok(cli("resolve", &root, &["--offline"]));
    }
    for args in [&["std", "unknown"][..], &["std", "arrays", "text"]] {
        assert!(!cli_in(dir.path(), args).status.success());
    }
}

#[test]
fn standalone_standard_modules_have_no_strict_diagnostics() {
    for package in STANDARD_LIBRARY {
        let root = repo().join("std").join(package.name);
        for flags in [&[][..], &["--release"][..]] {
            let source = assert_ok(cli("emit", &root, flags));
            let (ok, diagnostics) = luau_analyze::analyze(&package.name.replace('/', "_"), &source);
            assert!(
                ok && diagnostics.is_empty(),
                "{} {flags:?}\n{diagnostics}",
                package.name
            );
        }
    }
}

#[test]
fn bundled_graph_is_relocatable_and_detects_stale_code_offline() {
    let manifest = all_packages("server");
    let original = temp_project(&manifest, CONSUMER);
    let dir = original.path();
    assert_ok(cli_in(dir, &["resolve", "."]));
    let lock = fs::read_to_string(dir.join("pristine.lock")).unwrap();
    assert!(lock.contains("seq = \"std:arrays\""));
    assert_eq!(lock.matches("[packages.\"std:math\"]").count(), 1);
    assert_eq!(
        lock.matches("source_sha256 = ").count(),
        packages("server").len()
    );
    assert!(!lock.contains(dir.to_str().unwrap()));
    let before = report(dir, &["--root-only"]);
    assert_eq!(before["passed"], 1);
    // A project may have its own std/ directory. It must not shadow the bundle.
    let moved = temp_project(&manifest, CONSUMER);
    let dest = moved.path();
    support::write_package(&dest.join("std/arrays"), "invalid", "invalid");
    let path = dest.join("pristine.lock");
    fs::write(&path, &lock).unwrap();
    assert_ok(cli_in(dest, &["resolve", ".", "--offline"]));
    let after = report(dest, &["--root-only"]);
    assert_eq!(before["fingerprint"], after["fingerprint"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), lock);
    let modified = lock.replacen("source_sha256 = \"", "source_sha256 = \"stale", 1);
    fs::write(&path, &modified).unwrap();
    let out = cli_in(dest, &["resolve", ".", "--offline"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("differs from pristine.lock"));
    assert_eq!(fs::read_to_string(&path).unwrap(), modified);
    assert_ok(cli_in(dest, &["resolve", "."]));
    assert_eq!(fs::read_to_string(path).unwrap(), lock);
}

#[test]
fn invalid_standard_dependencies_are_diagnosed_before_resolution() {
    for (spec, msg) in [
        ("std = 'unlisted'", "unknown standard package"),
        ("std = '../arrays'", "unknown standard package"),
        ("std = 'math', path = '.'", "accepts only"),
        ("std = 'math', git = 'invalid'", "accepts only"),
        ("std = 'math', tag = 'v1'", "accepts only"),
        ("std = 'math', branch = 'main'", "accepts only"),
        ("std = 'math', rev = '123'", "accepts only"),
    ] {
        let project = temp_project(&format!("{MANIFEST}dep = {{ {spec} }}\n"), "");
        let out = cli_in(project.path(), &["resolve", "."]);
        assert!(!out.status.success(), "{spec}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(msg), "{spec}: {err}");
        assert!(!project.path().join("pristine.lock").exists());
    }
}

#[test]
fn combined_library_fits_luau_and_runs_every_package_on_both_backends() {
    for realm in ["shared", "client", "server"] {
        combined(realm);
    }
}

fn combined(realm: &str) {
    let project = temp_project(&all_packages(realm), CONSUMER);
    let dir = project.path();
    assert_ok(cli_in(dir, &["resolve", "."]));
    let reference = report(dir, &[]);
    let tests = reference["tests"].as_array().unwrap();
    let tested: BTreeSet<_> = tests
        .iter()
        .map(|test| test["package"].as_str().unwrap())
        .collect();
    for pkg in packages(realm) {
        assert!(
            tested.contains(pkg.name.replace('/', "-").as_str()),
            "missing tests for {}",
            pkg.name
        );
    }
    for release in [false, true] {
        let mut flags = vec!["emit", "."];
        if release {
            flags.push("--release");
        }
        let code = assert_ok(cli_in(dir, &flags));
        luau_analyze::check("std_combined", &code);
        for opt in ["0", "1", "2"] {
            let mut flags = vec!["--backend", "lune", "--optimize", opt];
            if release {
                flags.push("--release");
            }
            let emitted = report(dir, &flags);
            assert_eq!(emitted["tests"], reference["tests"]);
        }
    }
}

#[test]
fn examples_have_replayable_tests_and_the_documented_output() {
    for (name, output) in [
        ("expense-report", "Lunch 8.25\nTrain 9.99"),
        ("harbor-ferry", "Lina chegou ao cais 3 em 6 s"),
        ("reef-patrol", "Diver cells 9 and 2, carry 50 ms"),
        (
            "treasure-haul",
            "Found shell, retry shell, XP 25, receipts 1",
        ),
        (
            "daily-rewards",
            "Day 2 balance 1,150 coins, next claim in 00:01:30",
        ),
    ] {
        let dir = repo().join("examples").join(name);
        assert_ok(cli("resolve", &dir, &["--offline"]));
        let reference = report(&dir, &["--root-only"]);
        let release = report(&dir, &["--root-only", "--release"]);
        assert_eq!(reference["tests"], release["tests"]);
        for flags in [&["demo"][..], &["demo", "--release"]] {
            assert_eq!(assert_ok(cli("run", &dir, flags)).trim(), output);
        }
        let source = assert_ok(cli("emit", &dir, &["--release"]));
        luau_analyze::check(name, &source);
    }
}

#[test]
fn guide_examples_work_with_their_documented_manifests() {
    for (topic, expected) in [
        ("quality-tools", 2),
        ("roblox-input", 1),
        ("roblox-lifecycle", 2),
        ("roblox-prediction", 1),
        ("roblox-profiles", 1),
        ("roblox-replication", 1),
        ("roblox-schemas", 1),
        ("roblox-ui", 2),
    ] {
        let guide = fs::read_to_string(repo().join(format!("docs/{topic}.md"))).unwrap();
        let mut manifest = MANIFEST;
        let mut examples = 0;
        for fence in guide.split("```").skip(1).step_by(2) {
            if let Some(toml) = fence.strip_prefix("toml\n") {
                manifest = toml;
                continue;
            }
            let Some(source) = fence.strip_prefix("pristine\n") else {
                continue;
            };
            examples += 1;
            let project = temp_project(manifest, source);
            let dir = project.path();
            let name = format!("guide_{topic}_{examples}");
            assert_ok(cli_in(dir, &["resolve", "."]));
            assert_ok(cli_in(dir, &["lint", ".", "--include-tests"]));
            for flags in [&["emit", "."][..], &["emit", ".", "--release"]] {
                luau_analyze::check_clean(&name, &assert_ok(cli_in(dir, flags)));
            }
            if source
                .lines()
                .any(|line| line.starts_with("test ") || line.starts_with("property "))
            {
                let reference = report(dir, &["--root-only"]);
                for flags in [
                    &["--root-only", "--backend", "lune"][..],
                    &["--root-only", "--release"],
                ] {
                    assert_eq!(report(dir, flags)["tests"], reference["tests"]);
                }
            }
        }
        assert_eq!(examples, expected, "examples in {topic}.md");
    }
}

#[test]
fn guide_quickstart_and_linked_server_use_the_same_bundled_graph() {
    let guide = include_str!("../../../std/README.md");
    let snippet = |lang: &str| {
        guide
            .split_once(&format!("```{lang}\n"))
            .unwrap()
            .1
            .split_once("```")
            .unwrap()
            .0
    };
    let work = tempfile::tempdir().unwrap();
    let dir = work.path();
    assert_ok(cli_in(dir, &["init", "report"]));
    let project = dir.join("report");
    let manifest = project.join("pristine.toml");
    let text = fs::read_to_string(&manifest).unwrap() + snippet("toml");
    let source = project.join("src/lib.pr");
    fs::write(&manifest, &text).unwrap();
    fs::write(&source, snippet("pristine")).unwrap();
    assert_ok(cli_in(dir, &["resolve", "report"]));
    assert_eq!(report(&project, &["--root-only"])["passed"], 1);
    assert_eq!(
        assert_ok(cli_in(dir, &["run", "report", "average", "[2,-1,5]"])).trim(),
        "Some(3.5)"
    );
    assert_ok(cli_in(dir, &["test", "report", "--release"]));

    // Compile the example through the per-package Rojo emitter too. The
    // concrete tuple and optional element layouts cross a module boundary.
    fs::write(
        &manifest,
        text.replace("realm = \"shared\"", "realm = \"server\""),
    )
    .unwrap();
    fs::write(
        &source,
        format!(
            r#"
use seq::zip;
{}
pub fn probe() -> bool {{
    let empty: Option<int> = None
    let values = zip([empty, Some(4)], ["a", "b"])
    average([2, -1, 5]) == Some(3.5) && values == [(empty, "a"), (Some(4), "b")]
}}
"#,
            snippet("pristine")
        ),
    )
    .unwrap();
    let mut service = serde_json::json!({
        "Bootstrap": {"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}}
    });
    for name in ["report", "arrays", "stats", "math"] {
        service[name] = serde_json::json!({"$className":"ModuleScript",
            "$properties":{"Source":format!("-- pristine:module {name}")}});
    }
    let rojo = serde_json::json!({"name":"Example","tree":{"$className":"DataModel","ServerScriptService":service}});
    fs::write(dir.join("app.project.json"), rojo.to_string()).unwrap();
    assert_ok(cli_in(dir, &["resolve", "report"]));
    assert_ok(cli_in(
        dir,
        &[
            "build",
            "report",
            "--rojo",
            "app.project.json",
            "--release",
            "-o",
            "out.rbxlx",
        ],
    ));
    assert_eq!(
        luau_analyze::check_rbxlx("std_linked", &dir.join("out.rbxlx")),
        5
    );
    execute_server(dir, "report", "2");
}

fn execute_server(dir: &Path, root: &str, level: &str) {
    fs::write(
        dir.join("runner.luau"),
        include_str!("fixtures/dispatch/load.luau"),
    )
    .unwrap();
    let result = support::run_lune_in(dir, "runner.luau", &[root, level]);
    assert_eq!(result.trim(), "complete");
}

#[test]
fn emitted_modules_keep_only_reachable_bundled_bodies_including_callbacks() {
    let source = r#"
use seq::{reverse, map};
use stats::sum_int;
use format::grouped_int;

pub fn summarize(xs: Array<int>) -> string {
    let labels = map(reverse(xs), grouped_int)
    let total = sum_int(xs)[] ?? 0
    str_join([str_join(labels, "+"), int_text(total)], "=")
}

test "transitive" { assert summarize([1, 2000]) == "2,000+1=2001" }
"#;
    let manifest =
        format!("{MANIFEST}seq={{std='arrays'}}\nstats={{std='stats'}}\nformat={{std='format'}}\n");
    let project = temp_project(&manifest, source);
    let root = project.path();
    for flags in [&[][..], &["--release", "--no-mangle"][..]] {
        let luau = assert_ok(cli("emit", root, flags));
        for name in [
            "_reverse",
            "_map",
            "_grouped_int",
            "_group_digits",
            "_sum_int",
            "_checked_add",
        ] {
            assert!(luau.contains(name), "missing {name}");
        }
        for name in [
            "_drop_first",
            "_binary_search_by",
            "_quantile",
            "_compact_int",
            "_smoothstep",
        ] {
            assert!(!luau.contains(name), "emitted unused {name}");
        }
        luau_analyze::check("std_reachability", &luau);
        let script =
            format!("local m = (function()\n{luau}\nend)()\nprint(m.summarize({{1, 2000}}))");
        assert_eq!(support::run_lune(&script).trim(), "2,000+1=2001");
    }
    assert_eq!(
        assert_ok(cli("run", root, &["summarize", "[1,2000]", "--release"])).trim(),
        "2,000+1=2001"
    );
}

#[test]
fn bundled_test_paths_are_independent_of_the_process_directory() {
    let manifest = format!("{MANIFEST}seq={{std='arrays'}}\n");
    let project = temp_project(&manifest, "test \"root\" { assert true }");
    let other = tempfile::tempdir().unwrap();
    // An unrelated local tree at the virtual path must never be reported.
    support::write_package(&other.path().join("std/arrays"), "unrelated", "unrelated");
    let before = report(project.path(), &[]);
    let after: Value = serde_json::from_str(&assert_ok(cli_in(
        other.path(),
        &[
            "test",
            project.path().to_str().unwrap(),
            "--json=v1",
            "--fail-empty",
        ],
    )))
    .unwrap();
    assert_eq!(before["tests"], after["result"]["tests"]);
    assert_eq!(before["tests"][0]["file"], "std:arrays/src/lib.pr");
    assert_eq!(
        before["tests"].as_array().unwrap().last().unwrap()["file"],
        "src/lib.pr"
    );
}

#[cfg(unix)]
#[test]
fn local_colon_path_and_std_have_distinct_lock_and_test_locations() {
    let manifest = format!("{MANIFEST}seq={{std='arrays'}}\nlocal={{path='std:arrays'}}\n");
    let project = temp_project(&manifest, "test \"root\" { assert true }");
    let root = project.path();
    support::write_package(
        &root.join("std:arrays"),
        "[crate]\nname='local'\nversion='1.0.0'\n",
        "test \"local\" { assert true }",
    );
    let tests = report(root, &[]);
    let lock: toml::Value =
        toml::from_str(&fs::read_to_string(root.join("pristine.lock")).unwrap()).unwrap();
    let packages = lock["packages"].as_table().unwrap();
    assert_eq!(packages.len(), 3);
    assert_eq!(packages["std:arrays"]["name"].as_str(), Some("arrays"));
    assert_eq!(packages["./std:arrays"]["name"].as_str(), Some("local"));
    assert_eq!(tests["tests"][0]["file"], "./std:arrays/src/lib.pr");
    assert_eq!(tests["tests"][1]["file"], "std:arrays/src/lib.pr");
    assert_ok(cli("resolve", root, &["--offline"]));
}

#[test]
fn standard_modules_embed_or_split_without_stealing_authored_slots() {
    // Both the root and a dependency share names with transitive std
    // packages. The dependency's initializer runs before the public probe.
    let project = temp_project(
        "[crate]\nname='text'\nversion='1.0.0'\nrealm='server'\n[dependencies]\nlocal_math={path='logic'}\nclock={std='time'}\n",
        r#"
use local_math::average;
use clock::parse_date;
pub fn probe() -> bool {
    parse_date("1970-01-02") == Some(86400) && average() == Some(3.0)
}
"#,
    );
    let dir = project.path();
    support::write_package(
        &dir.join("logic"),
        "[crate]\nname='math'\nversion='1.0.0'\nrealm='server'\n[dependencies]\nstats={std='stats'}\nclock={std='time'}\n",
        r#"
use stats::median;
use clock::parse_date;
pub fn average() -> Option<number> { median([2.0,4.0]) }
fn init(app: AppScope) {
    assert parse_date("1970-01-01") == Some(0)
    assert average() == Some(3.0)
}
"#,
    );
    let place = |names: &[&str]| {
        let mut service = serde_json::json!({
            "Bootstrap": {"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}}
        });
        for name in names {
            service[name.replace('/', "_")] = serde_json::json!({"$className":"ModuleScript",
                "$properties":{"Source":format!("-- pristine:module {name}")}});
        }
        let rojo = serde_json::json!({"name":"Example","tree":{"$className":"DataModel","ServerScriptService":service}});
        fs::write(dir.join("app.project.json"), rojo.to_string()).unwrap();
    };
    assert_ok(cli_in(dir, &["resolve", "."]));
    assert_ok(cli_in(dir, &["resolve", ".", "--offline"]));
    assert_eq!(report(dir, &[])["failed"], 0);
    for names in [
        &["text", "math"][..],
        &["text", "math", "std/text", "std/math"],
        &["text", "math", "std/time", "stats"],
    ] {
        place(names);
        for (level, is_release) in [("0", false), ("2", true)] {
            let mut args = vec![
                "build",
                ".",
                "--rojo",
                "app.project.json",
                "-o",
                "out.rbxlx",
                "--optimize",
                level,
            ];
            if is_release {
                args.push("--release");
            }
            assert_ok(cli_in(dir, &args));
            let out = dir.join("out.rbxlx");
            assert_eq!(luau_analyze::check_rbxlx("std_auto", &out), names.len() + 1);
            let code = luau_analyze::rbxlx_sources(&out).join("\n");
            assert_eq!(
                code.matches("_parse_date(").count(),
                3,
                "one body, two callers"
            );
            execute_server(dir, "text", level);
        }
    }
    for (names, expected) in [
        (&["text", "std/math"][..], "missing module slot for math"),
        (&["math", "std/text"], "missing module slot for text"),
        (
            &["math", "text", "stats", "std/stats"],
            "duplicate standard module",
        ),
        (&["math", "text", "std/missing"], "outside this graph"),
    ] {
        place(names);
        let result = cli_in(dir, &["check", ".", "--rojo", "app.project.json"]);
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains(expected),
            "{error}"
        );
    }
}

#[test]
fn grouping_builds_each_bucket_once_and_distinct_uses_a_private_index() {
    let source = r#"
use buckets::{group_by, distinct_by};
fn key(n:int) -> string { int_text(n) }
pub fn probe(n:int) -> bool {
    var values: Array<int> = []
    for i in range(0,n) { values = values.push(i) }
    let one = group_by(values, |v| "same")
    one.get("same") == Some(values) && distinct_by(values, key) == values
}
test "large populations" { assert probe(4096) }
"#;
    let project = temp_project(
        &format!("{MANIFEST}buckets={{std='collections'}}\n"),
        source,
    );
    let code = assert_ok(cli("emit", project.path(), &["--release", "--no-mangle"]));
    assert!(code.contains("table.insert(v_group,"));
    assert!(code.contains("map_set_local(v_seen,"));
    assert!(!code.contains("array_ops.push(v_group,"));
    for flags in [vec![], vec!["--release"]] {
        assert_eq!(report(project.path(), &flags)["failed"], 0);
    }
}

#[test]
fn application_charges_transitive_initializers_but_only_reachable_ordinary_functions() {
    let manifest = "[crate]\nname='app'\nversion='1.0.0'\nrealm='server'\ncapabilities=['writes']\n[dependencies]\nmiddle={path='middle'}\n";
    let project = temp_project(manifest, "pub fn play() {}");
    let dir = project.path();
    support::write_package(&dir.join("middle"),
        "[crate]\nname='middle'\nversion='1.0.0'\nrealm='server'\n[dependencies]\nstorage={path='../storage'}\n",
        "pub fn unused() {}");
    let storage = dir.join("storage");
    let dependency = "[crate]\nname='storage'\nversion='1.0.0'\nrealm='server'\ncapabilities=['datastore','writes','yields']\n";
    let function =
        r#"fn save() uses io(datastore), yields { let r = Engine.datastoreSet("gear","1","x") }"#;
    support::write_package(&storage, dependency, function);
    assert_ok(cli_in(dir, &["check", "."]));
    let init = "fn init(app: AppScope) uses writes { let r = game.bind_to_close(|| { save() }) }";
    fs::write(storage.join("src/lib.pr"), format!("{function}\n{init}")).unwrap();
    let out = cli_in(dir, &["check", "."]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && err.contains("lacks capability") && err.contains("storage"),
        "{err}"
    );
    fs::write(
        dir.join("pristine.toml"),
        manifest.replace("'writes'", "'writes','datastore','yields'"),
    )
    .unwrap();
    assert_ok(cli_in(dir, &["check", "."]));
}

#[test]
fn nested_bundles_enforce_realm_capabilities_lock_and_optional_placement() {
    let source = r#"use rank::submit_best;
pub fn play(n: int) -> Result<int,string> uses io(datastore), yields {
    submit_best("score", 10, n, false)
}"#;
    let manifest = "[crate]\nname='app'\nversion='1.0.0'\nrealm='server'\ncapabilities=['datastore','yields']\n[dependencies]\nrank={std='roblox/leaderboard'}\n";
    for (bad, why) in [
        (
            manifest.replace("server", "client"),
            "invalid realm dependency",
        ),
        (
            manifest.replace("server", "shared"),
            "invalid realm dependency",
        ),
        (
            manifest.replace("'datastore',", ""),
            "lacks capability 'datastore'",
        ),
        (
            manifest.replace("roblox/", "roblox/../roblox/"),
            "unknown standard package",
        ),
    ] {
        let project = temp_project(&bad, source);
        let out = cli("check", project.path(), &[]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(why), "{err}");
    }
    let project = temp_project(manifest, source);
    let dir = project.path();
    assert_ok(cli_in(dir, &["resolve", "."]));
    let lock = fs::read_to_string(dir.join("pristine.lock")).unwrap();
    assert!(lock.contains("rank = \"std:roblox/leaderboard\""));
    assert_ok(cli_in(dir, &["resolve", ".", "--offline"]));
    let tests = report(dir, &[]);
    assert!(tests["tests"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["file"] == "std:roblox/leaderboard/src/lib.pr"));
    for separate in [false, true] {
        let mut service = serde_json::json!({
            "Bootstrap": {"$className":"Script","$properties":{"Source":"-- pristine:bootstrap"}},
            "App": {"$className":"ModuleScript","$properties":{"Source":"-- pristine:module app"}}
        });
        if separate {
            service["Rank"] = serde_json::json!({"$className":"ModuleScript",
                "$properties":{"Source":"-- pristine:module std/roblox/leaderboard"}});
        }
        let rojo = serde_json::json!({"name":"Example","tree":{"$className":"DataModel","ServerScriptService":service}});
        fs::write(dir.join("app.project.json"), rojo.to_string()).unwrap();
        assert_ok(cli_in(
            dir,
            &[
                "build",
                ".",
                "--rojo",
                "app.project.json",
                "-o",
                "out.rbxlx",
                "--release",
            ],
        ));
        let code = fs::read_to_string(dir.join("out.rbxlx")).unwrap();
        assert!(code.contains("GetOrderedDataStore") && code.contains("GetSortedAsync"));
        for hook in [
            "__provide(",
            "testServiceHost",
            "mockServices",
            "simulated lost reply",
        ] {
            assert!(!code.contains(hook), "{hook}");
        }
    }
}
