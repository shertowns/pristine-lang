use std::{fs, path::Path, process::Command};

const PURCHASE: &str = include_str!("fixtures/transactions/purchase.pr");

#[test]
fn cli_purchase_control() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let fixture = crate_root.join("tests/fixtures/transactions/purchase.pr");
    for backend in ["reference", "lune"] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pristine"));
        command
            .arg("test")
            .arg(&fixture)
            .args(["--backend", backend]);
        if backend == "lune" {
            command.args(["--optimize", "2"]);
        }
        let run = command
            .env("PRISTINE_LUNE", crate_root.join("../../tools/.bin/lune"))
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{backend}: {}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(String::from_utf8_lossy(&run.stdout).contains("2 tests passed"));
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
    let dir = tempfile::tempdir().unwrap();
    let module = pristine::compile(PURCHASE).unwrap();
    let emitted = module.emit(pristine::EmitTarget::Module, None).unwrap();
    let module_path = dir.path().join("purchase.luau");
    fs::write(&module_path, &emitted).unwrap();
    let tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin");
    let analysis = Command::new(tools.join("luau-analyze"))
        .arg(&module_path)
        .output()
        .unwrap();
    assert!(
        analysis.status.success(),
        "{}",
        String::from_utf8_lossy(&analysis.stdout)
    );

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
    let driver_path = dir.path().join("driver.luau");
    fs::write(&driver_path, driver).unwrap();
    let run = Command::new(tools.join("lune"))
        .arg("run")
        .arg(driver_path)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
}
