mod support;

use std::fs;
use std::path::Path;
use std::process::Output;
use support::{assert_ok as success, luau_analyze};

fn package(dir: &Path, name: &str, dependencies: &str, src: &str) {
    support::write_package(
        dir,
        &format!("[crate]\nname='{name}'\nversion='1.0.0'\n[dependencies]\n{dependencies}"),
        src,
    );
}

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    package(&dir.path().join("leaf"), "arithmetic", "",
        "pub fn value()->int { helper() } fn helper()->int {3} test \"same\" {assert helper() == 3}");
    package(
        &dir.path().join("middle"),
        "middle",
        "math-utils={path='../leaf'}",
        "use \"math-utils\"::value; pub fn sum()->int { value() + helper() } fn helper()->int {4}",
    );
    package(dir.path(), "app", "math={path='middle'}\nshared={path='leaf'}",
        "use math::sum; pub fn result()->int { sum() + helper() } fn helper()->int {5} test \"same\" {assert result() == 12}");
    dir
}

fn cli(dir: &Path, cmd: &str, args: &[&str]) -> Output {
    support::cli(cmd, dir, args)
}

#[test]
fn transitively_linked_packages_and_visibility() {
    let dir = fixture();
    let dir = dir.path();
    success(cli(dir, "check", &[]));
    assert_eq!(success(cli(dir, "run", &["result"])), "12\n");
    assert_eq!(success(cli(dir, "test", &[])), "2 tests passed\n");
    let module = success(cli(dir, "emit", &[]));
    assert!(module.ends_with("return {\n    [\"result\"] = functions.f_result,\n}\n"));
    for entry in ["helper", "sum", "0_helper"] {
        assert!(!cli(dir, "run", &[entry]).status.success());
    }
}

#[test]
fn standalone_modules_skip_unreferenced_dependency_exports_and_keep_their_tests() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    package(
        &root.join("library"),
        "library",
        "",
        r#"
fn hidden(a:int) -> int { if a < 0 { -1 } else { a } }
pub fn unused_export(a:int) -> int { let x = hidden(a); x+5 }
pub fn increment(a:int) -> int { a+1 }
test "dependency" { assert unused_export(4) == 9 }
"#,
    );
    package(
        root,
        "consumer",
        "lib={path='library'}",
        r#"
use lib::increment;
fn apply(f: fn(int) -> int, n:int) -> int { f(n) }
pub fn result() -> int { apply(increment, 41) }
test "application" { assert result() == 42 }
"#,
    );
    for flags in [&[][..], &["--release", "--no-mangle"][..]] {
        let module = success(cli(root, "emit", flags));
        assert!(module.contains("_increment"));
        assert!(!module.contains("_hidden") && !module.contains("_unused_export"));
        let (ok, diagnostics) = luau_analyze::analyze("standalone", &module);
        assert!(ok && diagnostics.is_empty(), "{diagnostics}");
        let code = format!("local app = (function()\n{module}\nend)()\nprint(app.result())");
        assert_eq!(support::run_lune(&code).trim(), "42");
    }
    for flags in [&[][..], &["--release"][..]] {
        assert_eq!(success(cli(root, "test", flags)), "2 tests passed\n");
    }
}

#[test]
fn generated_locations_survive_relocation_and_distinguish_dependency_routes() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let literal = first.path().canonicalize().unwrap().join("src/lib.pr");
    let source = "// é\npub fn value() { let x = \"雪\"; assert false }\nproperty \"sample\" (b: bool) { assert b }";
    let generate = |dir: &Path, route: &str| {
        package(&dir.join("vendor"), "library", "core={path='impl'}", "");
        package(&dir.join("vendor/impl"), "same-core", "", source);
        package(
            dir,
            "root",
            &format!("{route}={{path='vendor'}}"),
            &format!("pub fn literal()->string {{ \"{}\" }}", literal.display()),
        );
        let module = pristine::project::compile_input(dir).ok().unwrap();
        module.emit(pristine::EmitTarget::Tests, None).unwrap()
    };
    let code = generate(first.path(), "left");
    assert_eq!(code, generate(second.path(), "left"));
    assert_eq!(code.matches(literal.to_str().unwrap()).count(), 1);
    for (route, code) in [("left", code), ("right", generate(second.path(), "right"))] {
        let file = format!("shared/root/{route}/core/src/lib.pr");
        let byte = source.find("false").unwrap();
        let col = source[..byte].lines().last().unwrap().chars().count() + 1;
        assert!(code.contains(&format!(
            "assertion failed at {file}:2:{col} at byte {byte}"
        )));
        let name = source.find("\"sample\"").unwrap();
        assert!(code.contains(&format!("at {file}:3:10 at byte {name} seed")));
    }
}

#[test]
fn dependency_diagnostics_use_the_owning_file_and_span() {
    let dir = fixture();
    let file = dir.path().join("middle/src/lib.pr").canonicalize().unwrap();
    for (source, token, code) in [
        ("// é\nuse unknown::helper;", "unknown", "E0401"),
        ("use \"math-utils\"::missing;", "missing", "E0401"),
        ("use \"math-utils\"::helper;", "helper", "E0402"),
        ("pub fn sum()->bool { 123 }", "123", "E0201"),
        ("pub fn sum()->int { value() }", "value", "E0204"),
        (
            "use \"math-utils\"::value; pub fn sum(value:int)->int { value() }",
            "value()",
            "E0205",
        ),
    ] {
        fs::write(&file, source).unwrap();
        let out = cli(dir.path(), "check", &["--json"]);
        assert!(!out.status.success());
        let d: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(d["file"], file.to_str().unwrap());
        assert_eq!(d["code"], code);
        let start = d["span"]["start"].as_u64().unwrap() as usize;
        let end = d["span"]["end"].as_u64().unwrap() as usize;
        let expected = source.rfind(token).unwrap();
        assert_eq!(
            (start, end),
            (expected, expected + token.trim_end_matches("()").len())
        );
    }
}

#[test]
#[ignore = "requires pinned Lune"]
fn large_project_exports_and_calls_at_all_optimization_levels() {
    let dir = fixture();
    let dir = dir.path();
    let path = dir.join("src/lib.pr");
    let mut source = fs::read_to_string(&path).unwrap();
    for i in 0..200 {
        source.push_str(&format!("\npub fn item{i}()->int {{ {i} }}"));
    }
    fs::write(path, source).unwrap();
    for level in ["0", "1", "2"] {
        assert_eq!(
            success(cli(
                dir,
                "run",
                &["result", "--backend", "lune", "--optimize", level]
            )),
            "12\n"
        );
        assert_eq!(
            success(cli(
                dir,
                "test",
                &["--backend", "lune", "--optimize", level]
            )),
            "2 tests passed\n"
        );
        let module = success(cli(dir, "emit", &["--optimize", level]));
        fs::write(dir.join("api.luau"), module).unwrap();
        let driver = format!(
            r#"
local luau = require('@lune/luau')
local fs = require('@lune/fs')
local bytecode = luau.compile(fs.readFile('api.luau'), {{optimizationLevel = {level}}})
local api = luau.load(bytecode)()
local count = 0
for _ in api do count += 1 end
assert(count == 201 and api.result() == 12 and api.helper == nil and api.sum == nil)
for i = 0,199 do assert(api['item' .. i]() == i) end
"#
        );
        fs::write(dir.join("driver.luau"), driver).unwrap();
        support::run_lune_in(dir, "driver.luau", &[]);
    }
}

fn assert_runtime_location(backend: &str) {
    let dir = fixture();
    let file = dir.path().join("leaf/src/lib.pr").canonicalize().unwrap();
    fs::write(&file, "pub fn value()->int { assert false 0 }").unwrap();
    let out = cli(dir.path(), "run", &["result", "--backend", backend]);
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        !out.status.success()
            && stderr.contains(if backend == "lune" {
                "shared/app/math/math-utils/src/lib.pr:1:"
            } else {
                file.to_str().unwrap()
            })
            && stderr.contains("R0002"),
        "{stderr}"
    );
}

#[test]
fn runtime_error_identifies_the_callee_file() {
    assert_runtime_location("reference");
}

#[test]
#[ignore = "requires pinned Lune"]
fn lune_error_identifies_the_callee_file() {
    assert_runtime_location("lune");
}

#[test]
fn same_named_records_belong_to_their_package() {
    let dir = tempfile::tempdir().unwrap();
    package(&dir.path().join("dep"), "dep", "", "record Fighter { hp:int } pub fn hp(f:Fighter)->int { f.hp } pub fn spawn()->Fighter { Fighter { hp:2 } }");
    let prefix="use dep::hp; use dep::spawn; record Fighter { hp:int } pub fn control()->int { hp(spawn()) }";
    package(dir.path(), "app", "dep={path='dep'}", prefix);
    assert_eq!(success(cli(dir.path(), "run", &["control"])), "2\n");
    let source = format!("{prefix} fn wrong()->int {{ hp(Fighter {{ hp:2 }}) }}");
    fs::write(dir.path().join("src/lib.pr"), &source).unwrap();
    let out = cli(dir.path(), "check", &["--json"]);
    let d: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    let start = source.rfind("Fighter").unwrap();
    assert_eq!(d["code"], "E0201");
    assert_eq!(d["span"]["start"], start);
    assert_eq!(d["span"]["end"], start + "Fighter { hp:2 }".len());
}

#[test]
fn public_enum_imports_support_construction_and_matching_across_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    package(
        &root.join("shared"),
        "shared",
        "",
        r#"
pub enum Direction { Up, Out, Step(distance: int) }
pub fn echo(d: Direction) -> Direction { d }
test "dependency" { assert echo(Direction.Up) == Direction.Up }
"#,
    );
    package(
        root,
        "client",
        "shared={path='shared'}",
        r#"
use shared::{Direction, echo};
mod steps;
fn sample() -> Direction { Direction.Up }
pub fn distance(d: Direction) -> int {
    match echo(d) { Up => 1, Out => 0, Step(n) => n }
}
test "consumer" {
    assert distance(sample()) == 1
    assert distance(Direction.Out) == 0
    assert distance(step()) == 42
    assert match echo(step()) { Direction.Up => false, Direction.Out => false, Direction.Step(n) => n == 42 }
}
"#,
    );
    fs::write(
        root.join("src/steps.pr"),
        "use shared::Direction; fn step() -> Direction { Direction.Step(42) }",
    )
    .unwrap();
    for flags in [
        &["--backend", "reference"][..],
        &["--backend", "lune", "--release"][..],
    ] {
        assert_eq!(success(cli(root, "test", flags)), "2 tests passed\n");
    }
    luau_analyze::check("public-enum", &success(cli(root, "emit", &[])));
}

#[test]
fn imported_enum_visibility_is_nominal_and_requires_a_direct_import() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    package(
        &root.join("shared"),
        "shared",
        "",
        r#"
pub enum Direction { Up, Out, Step(distance: int) }
pub type DirectionType = Direction;
enum Secret { Hidden }
pub type Token = Secret;
pub fn token() -> Token { Secret.Hidden }
"#,
    );
    package(
        &root.join("other"),
        "other",
        "",
        "pub enum Direction { Up, Out } pub fn other() -> Direction { Direction.Up }",
    );
    package(
        &root.join("middle"),
        "middle",
        "shared={path='../shared'}",
        "use shared::Direction; pub fn up() -> Direction { Direction.Up }",
    );
    package(
        &root.join("values"),
        "values",
        "",
        "pub fn Direction() -> int { 1 }",
    );
    let deps = "shared={path='shared'}\nother={path='other'}\nmiddle={path='middle'}\nvalues={path='values'}";
    package(root, "client", deps, "");
    for (source, code) in [
        ("use shared::Direction; fn f() -> Direction { Direction.Missing }", "E0204"),
        ("use shared::Direction; fn f() -> Direction { Direction.Step(true) }", "E0201"),
        ("use shared::Direction; fn f() -> Direction { Direction.Step }", "E0205"),
        ("use shared::Direction; fn f(d: Direction) -> int { match d { Up => 1, Out => 0 } }", "E0208"),
        ("use shared::Direction; use other::Direction;", "E0202"),
        ("use shared::Direction; use shared::Direction;", "E0202"),
        ("use shared::Direction; record Direction { x: int }", "E0202"),
        ("use shared::Direction; const Direction: int = 0", "E0202"),
        ("use shared::Direction; fn Direction() {}", "E0202"),
        ("use shared::Direction; use values::Direction;", "E0202"),
        ("use values::Direction; use shared::Direction;", "E0202"),
        ("pub enum Direction { Up } pub fn Direction() {}", "E0202"),
        ("use shared::Direction; use other::other; fn f() -> Direction { other() }", "E0201"),
        ("use shared::Direction; use other::other; fn f() -> int { match other() { Up => 1, Out => 0 } }", "E0201"),
        ("use middle::Direction;", "E0401"),
        ("use middle::up; fn f() -> bool { match up() { Up => true, _ => false } }", "E0201"),
        ("use shared::DirectionType; fn f() -> DirectionType { DirectionType.Up }", "E0204"),
        ("use shared::Token; fn f() -> Token { Token.Hidden }", "E0204"),
        ("use shared::{Token, token}; type Local = Token; fn f() -> Local { Local.Hidden }", "E0204"),
        ("use shared::token; fn f() -> bool { match token() { Hidden => true } }", "E0201"),
    ] {
        fs::write(root.join("src/lib.pr"), source).unwrap();
        let Err(pristine::project::InputError::Source(d)) = pristine::project::compile_input(root) else {
            panic!("expected {code} for {source}");
        };
        assert_eq!(d.code, code, "{source}: {}", d.message);
    }
}

#[test]
fn strict_luau_cross_package_exports() {
    let project = fixture();
    let emitted = success(cli(project.path(), "emit", &[]));
    luau_analyze::check("cross-package", &emitted);
}

#[test]
fn imported_failable_functions_keep_their_effect_and_symbol() {
    let dir = tempfile::tempdir().unwrap();
    package(
        &dir.path().join("math"),
        "quotients",
        "",
        "pub fn divide(a:int,b:int)->int uses fails { div_floor[a,b] }",
    );
    let source = "use math::divide; pub fn run(b:int)->int { divide[10,b] ?? -1 } test \"import\" { assert run(2)==5 && run(0)==-1 }";
    package(dir.path(), "app", "math={path='math'}", source);
    for backend in ["reference", "lune"] {
        success(cli(dir.path(), "test", &["--backend", backend]));
    }
    fs::write(
        dir.path().join("src/lib.pr"),
        source.replace("divide[10,b]", "divide(10,b)"),
    )
    .unwrap();
    let out = cli(dir.path(), "check", &["--json"]);
    assert!(!out.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stderr).unwrap()["code"],
        "E0209"
    );
}

#[test]
fn nested_generic_types_cross_project_calls() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    package(
        &dir.join("child"),
        "child",
        "",
        "pub fn get(v: Option<bool>) -> Result<Option<bool>, int> { Ok(v) }",
    );
    package(dir, "root", "lib={path='child'}", "use lib::get; pub fn run() -> Result<Option<Option<bool>>,int> { let x = try get(Some(false)); Ok(Some(x)) }");
    assert_eq!(
        success(cli(dir, "run", &["run"])),
        "Ok(Some(Some(false)))\n"
    );
}

#[test]
fn imported_inout_writes_back() {
    let dir = tempfile::tempdir().unwrap();
    package(
        &dir.path().join("lib"),
        "math",
        "",
        "pub fn inc(n: inout int)->int { n=n+1; n }",
    );
    package(
        dir.path(),
        "app",
        "math={path='lib'}",
        "use math::inc; pub fn run()->int { var n=1; inc(inout n); n }",
    );
    for backend in ["reference", "lune"] {
        assert_eq!(
            success(cli(dir.path(), "run", &["run", "--backend", backend])),
            "2\n"
        );
    }
}

#[test]
fn linked_maps_preserve_the_dependency_key_type() {
    let dir = tempfile::tempdir().unwrap();
    package(
        &dir.path().join("dep"),
        "dep",
        "",
        r#"
        record Cell { row:int, column:int }
        pub fn key()->Cell { Cell{row:7,column:1} }
        pub fn empty()->Map<Cell,int> { Map.new() }
    "#,
    );
    package(
        dir.path(),
        "app",
        "dep={path='dep'}",
        r#"
        use dep::empty;
        use dep::key;
        record Cell { row:int, column:int }
        pub fn result()->int {
            var m = empty()
            m.set(key(), 42)
            m[key()] ?? 0
        }
    "#,
    );
    for backend in ["reference", "lune"] {
        assert_eq!(
            success(cli(dir.path(), "run", &["result", "--backend", backend])),
            "42\n"
        );
    }
    luau_analyze::check("cross-package-map", &success(cli(dir.path(), "emit", &[])));
    let file = dir.path().join("src/lib.pr");
    let source = fs::read_to_string(&file)
        .unwrap()
        .replace("m.set(key()", "m.set(Cell{row:7,column:1}");
    fs::write(file, source).unwrap();
    assert!(!cli(dir.path(), "check", &[]).status.success());
}
