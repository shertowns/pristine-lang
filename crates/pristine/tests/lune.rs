use pristine::{compile, EmitTarget, Value};
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run_script(source: &str) {
    let dir = std::env::temp_dir().join(format!(
        "pristine-test-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir(&dir).unwrap();
    let script = dir.join("suite.luau");
    fs::write(&script, source).unwrap();
    let exe = std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"));
    let result = Command::new(exe).arg("run").arg(script).output();
    fs::remove_dir_all(dir).unwrap();
    let output = result.expect("install the pinned runner with tools/setup-lune.sh");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
struct Generator(u64);
impl Generator {
    fn choose(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) % n
    }
    fn integer(&mut self, depth: u8) -> String {
        if depth == 0 {
            return ["x", "y", "0", "1", "-2", "9007199254740991"][self.choose(6) as usize].into();
        }
        match self.choose(6) {
            0 => format!("(- {})", self.integer(depth - 1)),
            1 => format!(
                "if {} {{ {} }} else {{ {} }}",
                self.boolean(depth - 1),
                self.integer(depth - 1),
                self.integer(depth - 1)
            ),
            2 => format!("helper({})", self.integer(depth - 1)),
            n => format!(
                "({} {} {})",
                self.integer(depth - 1),
                ["+", "-", "*"][(n - 3) as usize],
                self.integer(depth - 1)
            ),
        }
    }
    fn boolean(&mut self, depth: u8) -> String {
        if depth > 0 && self.choose(2) == 0 {
            return format!(
                "({} || {})",
                self.boolean(depth - 1),
                self.boolean(depth - 1)
            );
        }
        format!("({} <= {})", self.integer(depth), self.integer(depth))
    }
}
#[test]
#[ignore = "requires pinned Lune; run cargo test --test lune -- --ignored"]
fn differential_scalar_programs_and_boundaries() {
    let mut g = Generator(20261204);
    let mut programs = vec![
        "x + y".into(),
        "x - y".into(),
        "x * y".into(),
        "if x >= y {let z = x - y z} else {-1}".into(),
        "if true || x * y > 0 {42} else {x + y}".into(),
        "if false && x * y > 0 {x - y} else {-1}".into(),
    ];
    programs.extend((0..80).map(|_| g.integer(3)));
    let inputs = [
        (0, 0),
        (7, 7),
        (-10, 1),
        (9007199254740991, 2),
        (-9007199254740991, -2),
        (3, 3002399751580331),
        (3, -3002399751580331),
    ];
    for level in 0..=2 {
        let mut suite = format!("--!optimize {level}\n");
        for (i, body) in programs.iter().enumerate() {
            let src =
                format!("pub fn f(x:int,y:int)->int {{ {body} }} fn helper(a:int)->int {{a-1}}");
            let m = compile(&src).unwrap();
            let module = m.emit(EmitTarget::Module, Some(level)).unwrap();
            assert!(module.starts_with(&format!("--!optimize {level}\n")));
            writeln!(suite, "do\nlocal m = (function()\n{module}end)()").unwrap();
            for (x, y) in inputs {
                match m.run("f", &[Value::Int(x), Value::Int(y)]) {
                    Ok(v) => writeln!(
                        suite,
                        "assert(m.f({x},{y}) == {v}, 'program {i}, inputs {x}, {y}')"
                    )
                    .unwrap(),
                    Err(d) => {
                        assert_eq!(d.code, "R0001");
                        writeln!(suite,"do local ok, err = pcall(m.f,{x},{y})\nassert(not ok and string.find(tostring(err), 'R0001', 1, true), 'expected overflow in {i}') end").unwrap();
                    }
                }
            }
            suite.push_str("end\n");
        }
        assert!(!suite.contains("]==]"));
        run_script(&format!("local luau = require('@lune/luau')\nluau.load(luau.compile([==[{suite}]==], {{optimizationLevel = {level}}}))()"));
    }
}

#[test]
#[ignore = "requires pinned Lune"]
fn fighter_inline_tests() {
    let m = compile(include_str!("fixtures/fighter.pr")).unwrap();
    for level in 0..=2 {
        let script = m.emit(EmitTarget::Tests, Some(level)).unwrap();
        run_script(&format!("local luau = require('@lune/luau')\nluau.load(luau.compile([==[{script}]==], {{optimizationLevel = {level}}}))()"));
    }
}

#[test]
#[ignore = "requires pinned Lune"]
fn option_and_result_representations() {
    let m = compile(include_str!("fixtures/options.pr")).unwrap();
    for level in 0..=2 {
        let suite = m.emit(EmitTarget::Tests, Some(level)).unwrap();
        let module = m.emit(EmitTarget::Module, Some(level)).unwrap();
        let script = format!(
            "{suite}\nlocal api = (function()\n{module}end)()\n{}",
            r#"
assert(api.identity(false) == false and api.identity(nil) == nil)
assert(not pcall(api.identity, 0))
assert(api.read(nil) == 0 and not pcall(api.read, {}))
assert(not pcall(api.accepts, {tag="Ok", p_0=0}))
assert(not pcall(api.accepts, api.source(true)))
assert(table.isfrozen(api.nested(true)) and table.isfrozen(api.mapped(false)))
"#
        );
        run_script(&format!("local luau = require('@lune/luau')\nluau.load(luau.compile([==[{script}]==], {{optimizationLevel = {level}}}))()"));
    }
}

#[test]
#[ignore = "requires pinned Lune"]
fn composite_maps_and_option_extraction() {
    let m = compile(include_str!("fixtures/maps.pr")).unwrap();
    for level in 0..=2 {
        let suite = m.emit(EmitTarget::Tests, Some(level)).unwrap();
        run_script(&format!("local luau = require('@lune/luau')\nluau.load(luau.compile([==[{suite}]==], {{optimizationLevel = {level}}}))()"));
    }
}

#[test]
#[ignore = "requires pinned Lune"]
fn incremental_maps_copy_once_per_builder_and_export_frozen_roots() {
    let m = compile(include_str!("fixtures/maps.pr")).unwrap();
    let module = m.emit(EmitTarget::Module, None).unwrap();
    let host = r#"
local clones = 0
local clone = table.clone
local table = table.clone(table)
table.clone = function(value)
    clones += 1
    return clone(value)
end
local api = (function()
"#;
    let checks = r#"
end)()
local before = clones
local counts = api.aggregate_legacy()
assert(clones - before <= 2, "building two local maps copied a growing root")
assert(table.isfrozen(counts) and counts["1"] == 1111)
local raw = string.char(255, 0, 128)
local copy = api.copy_bytes(raw)
assert(table.isfrozen(copy) and copy[raw] == 7)
"#;
    run_script(&format!("{host}{module}{checks}"));
}

#[test]
#[ignore = "requires pinned Lune"]
fn utf8_string_values_and_public_guards() {
    let m = compile(include_str!("fixtures/strings.pr")).unwrap();
    for level in 0..=2 {
        let suite = m.emit(EmitTarget::Tests, Some(level)).unwrap();
        let module = m.emit(EmitTarget::Module, Some(level)).unwrap();
        let checks = r#"
assert(api.special() == "雪\"\\\n\r\t\0007")
assert(api.stack_key("PotOfGold", -1 / math.huge) == "PotOfGold|0")
assert(not pcall(api.stack_key, "PotOfGold", 1.5))
assert(not pcall(api.stack_key, "PotOfGold", 9007199254740992))
for _, invalid in {false, 0, "\255", "a\000\255", "\192\128", "\237\160\128", "\244\144\128\128"} do
    assert(not pcall(api.echo, invalid))
    assert(not pcall(api.array, {invalid}))
end
"#;
        run_script(&format!("local luau = require('@lune/luau')\nluau.load(luau.compile([==[{suite}\nlocal api = (function()\n{module}end)()\n{checks}]==], {{optimizationLevel = {level}}}))()"));
    }
}
