mod support;

use std::{path::Path, process::Command};
use support::luau_analyze;

const PURCHASE: &str = include_str!("fixtures/transactions/purchase.pr");

#[test]
fn cli_purchase_control() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/transactions/purchase.pr");
    for backend in ["reference", "lune"] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pristine"));
        command
            .arg("test")
            .arg(&fixture)
            .args(["--backend", backend]);
        if backend == "lune" {
            command.args(["--optimize", "2"]);
        }
        let stdout = support::assert_ok(
            command
                .env("PRISTINE_LUNE", support::lune_bin())
                .output()
                .unwrap(),
        );
        assert!(stdout.contains("2 tests passed"));
    }
}

#[test]
fn transition_requires_a_pure_nonyielding_checked_signature() {
    for effect in ["reads", "writes", "yields", "io(http)"] {
        let source = format!(
            "fn candidate(n: inout int) -> Result<bool, int> uses {effect} {{ Ok(true) }}
             fn apply(n: atom<int>) -> Result<bool, int> uses writes {{ n.transact(candidate) }}"
        );
        let err = pristine::compile(&source).err().unwrap();
        assert_eq!(err.code, "E0222", "{effect}: {err:?}");
    }
    let latent = "fn read_value() -> int uses fails { 1 }
        fn transition(n: inout int) -> Result<bool, int> { n = read_value[] ?? 0; Ok(true) }
        fn apply(n: atom<int>) -> Result<bool, int> uses writes { n.transact(transition) }";
    let err = pristine::compile(latent).err().unwrap();
    assert_eq!(err.code, "E0222");
    assert!(err.message.contains("authority"), "{err:?}");
    for (params, result, body, args, code) in [
        ("n: int", "Result<bool,int>", "Ok(true)", "", "E0224"),
        ("n: inout int", "bool", "true", "", "E0224"),
        (
            "n: inout int, r: inout int",
            "Result<bool,int>",
            "Ok(true)",
            ", 1",
            "E0224",
        ),
        (
            "n: inout int, r: atom<int>",
            "Result<bool,int>",
            "Ok(true)",
            ", n",
            "E0232",
        ),
        (
            "n: inout int, r: bool",
            "Result<bool,int>",
            "Ok(true)",
            ", 1",
            "E0201",
        ),
    ] {
        let source = format!(
            "fn candidate({params}) -> {result} {{ {body} }}
             fn apply(n: atom<int>) -> Result<bool,int> uses writes {{ n.transact(candidate{args}) }}"
        );
        assert_eq!(
            pristine::compile(&source).err().unwrap().code,
            code,
            "{source}"
        );
    }
}

#[test]
fn strict_emission_and_o2_publications() {
    let module = pristine::compile(PURCHASE).unwrap();
    let emitted = module.emit(pristine::EmitTarget::Module, None).unwrap();
    luau_analyze::check("purchase", &emitted);

    // Observe actual backing-table writes, including an accidental second or early publication.
    let storage = include_str!("../src/atom_state.luau");
    assert_eq!(emitted.matches(storage).count(), 1);
    let observed = emitted.replace(
        storage,
        r#"
local stored = {}
local atom_values = setmetatable({}, {
    __index = stored,
    __newindex = function(_, handle, value)
        observe()
        stored[handle] = value
    end
})
"#,
    );
    let driver = format!(
        r#"
local luau = require('@lune/luau')
local writes = 0
local chunk = luau.compile([==[{observed}]==], {{optimizationLevel = 2}})
local m = luau.load(chunk, {{environment = {{observe = function() writes += 1 end}}}})()
local shop = m.open_shop()
writes = 0
local before = m.snapshot(shop)
assert(m.discarded(shop).tag == "Err" and writes == 0 and m.snapshot(shop) == before)
local ok, err = pcall(m.buy, shop, 2, 10, 5)
assert(not ok and string.find(tostring(err), 'overflow'), tostring(err))
assert(writes == 0 and m.snapshot(shop) == before)
assert(m.buy(shop, 1, 10, 5).tag == "Ok" and writes == 1)
local bought = m.snapshot(shop)
assert(m.buy(shop, 1, 10, 5).tag == "Err" and writes == 1 and m.snapshot(shop) == bought)
assert(m.buy(shop, 2, 11, 5).tag == "Ok" and writes == 2)
"#
    );
    support::run_lune(&driver);
}

#[test]
fn publication_skips_only_frozen_integer_maps() {
    let source = include_str!("fixtures/transactions/snapshots.pr");
    let module = pristine::compile(source).unwrap();
    module.run_tests().unwrap();
    for release in [false, true] {
        let options = if release {
            pristine::EmitOptions::release()
        } else {
            pristine::EmitOptions::dev(None)
        };
        let emitted = module
            .emit_with_options(pristine::EmitTarget::Module, options)
            .unwrap();
        luau_analyze::check("snapshot_maps", &emitted);
        // Observe visits directly so a regression cannot hide behind equivalent output.
        let visit = "local nextChild = immutable_snapshot(child)";
        assert_eq!(emitted.matches(visit).count(), 1);
        let observed = emitted.replace(visit, &format!("visit(value); {visit}"));
        let script = format!(
            r#"
local luau = require("@lune/luau")
local visited = {{}}
local function load()
    local chunk = luau.compile([==[{observed}]==], {{optimizationLevel = level}})
    return luau.load(chunk, {{environment = {{visit = function(v) visited[v] = true end}}}})()
end
local m = load()
local input = {{11, 12}}
local a = m.make(input)
input[1] = 100
local old = m.read(a)
assert(old.f_raw[1] == 11 and old.f_nested[1][1] == 11)
assert(table.isfrozen(old.f_nested[1]) and table.isfrozen(old.f_pairs[1]))
assert(visited[old.f_nested], "maps containing arrays still need traversal")
assert((not visited[old.f_pairs]) == {release})
assert((not visited[old.f_singles]) == {release})
assert(not pcall(m.wrap, table.freeze({{1}})))
assert(not pcall(load().wrap, old.f_singles))
assert(m.count(m.wrap(old.f_singles)) == 1)
m.update(a)
local current = m.read(a)
assert(old.f_pairs[1][1] == 5 and old.f_singles[1] == 4)
assert(current.f_pairs[1][1] == 8 and current.f_pairs[1][2] == 6)
assert(current.f_singles[1] == 7 and current.f_nested[1][1] == 11)
assert(not pcall(function() current.f_pairs[1][2] = 900 end))
print("snapshot checks complete")
"#
        );
        for level in 0..=2 {
            let out = support::run_lune(&format!("local level = {level}\n{script}"));
            assert!(out.contains("snapshot checks complete"));
        }
    }
}

#[test]
fn public_writeback_preserves_each_version_and_freezes_owned_builders_before_the_host_setter() {
    let source = include_str!("fixtures/transactions/writeback.pr");
    let host = include_str!("fixtures/transactions/writeback.luau");
    let module = pristine::compile(source).unwrap();
    module.run_tests().unwrap();
    for options in [
        pristine::EmitOptions::dev(None),
        pristine::EmitOptions::release(),
    ] {
        let emitted = module
            .emit_with_options(pristine::EmitTarget::Module, options)
            .unwrap();
        luau_analyze::check("host-writeback", &emitted);
        let script = format!("local api = (function()\n{emitted}\nend)()\n{host}");
        for level in 0..=2 {
            assert_eq!(support::run_lune_opt(&script, level).trim(), "stable");
        }
    }
}

#[test]
fn string_map_publication_preserves_history_brands_rollback_sizes_and_observer_order() {
    let source = include_str!("fixtures/transactions/publication.pr");
    let host = include_str!("fixtures/transactions/publication.luau");
    let module = pristine::compile(source).unwrap();
    module.run_tests().unwrap();
    let visit = "local nextChild = immutable_snapshot(child)";
    for options in [
        pristine::EmitOptions::dev(None),
        pristine::EmitOptions::release(),
    ] {
        let emitted = module
            .emit_with_options(pristine::EmitTarget::Module, options)
            .unwrap();
        luau_analyze::check("publication", &emitted);
        assert_eq!(emitted.matches(visit).count(), 1);
        let mut observed = emitted.replace(visit, &format!("visit(value); {visit}"));
        let start = observed.rfind("\nreturn {").unwrap();
        observed.insert_str(
            start,
            "\ninstrument(nominal_types, atom_watchers, map_sizes, immutable_snapshot)\n",
        );
        for level in 0..=2 {
            let script = format!(
                "local source = [==[{observed}]==]\nlocal level, fast = {level}, {}\n{host}",
                options.release
            );
            assert_eq!(support::run_lune(&script).trim(), "isolated");
        }
    }
}
