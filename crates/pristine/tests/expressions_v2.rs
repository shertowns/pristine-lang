mod support;

use pristine::{compile, EmitOptions, EmitTarget, Module};
use support::luau_analyze;

fn check_profiles(name: &str, source: &str) -> Module {
    let module = compile(source).unwrap();
    for opts in [EmitOptions::dev(None), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Module, opts).unwrap();
        luau_analyze::check_clean(name, &code);
        luau_analyze::check_v2(name, &code, false);
    }
    module
}

#[test]
fn invariant_fields_accept_optional_values_and_enum_arms() {
    check_profiles(
        "fields",
        r#"
enum Choice { Marker(value:()), Label(value:string), Flag(value:bool), Count(value:Option<int>) }
record Entry { name:string, choice:Choice, weight:Option<int> }
pub fn empty() -> Entry { Entry { name:"", choice:Choice.Count(None), weight:None } }
pub fn filled(n:int) -> Entry { Entry { name:"a", choice:Choice.Label("b"), weight:Some(n) } }
pub fn pair(n:int) -> (Choice,Option<int>) { (Choice.Flag(false),Some(n)) }
pub fn missing() -> (Choice,Option<int>) { (Choice.Marker(()),None) }
pub fn nested() -> Option<Option<int>> { Some(None) }
"#,
    );
}

#[test]
fn guards_do_not_narrow_record_or_tuple_fields() {
    check_profiles(
        "refinements",
        r#"
record Item { name:string }
pub fn entry(name:string) -> Option<(string,int)> {
    if name == "" { return None }
    Some((name,1))
}
pub fn make(name:string) -> Option<Item> {
    if name == "" { return None }
    Some(Item { name })
}
pub fn save(item:inout Item, name:string) {
    if name == "" { return }
    item = Item { name }
}
"#,
    );
}

#[test]
fn captured_inout_setter_keeps_one_signature() {
    check_profiles(
        "inout_setter",
        r#"
fn valid(n:int) -> Result<int,string> { if n < 0 { return Err("negative") } Ok(n) }
pub fn add(values:inout Map<int,int>, key:int) -> Result<bool,string> {
    let n = try valid(key)
    if n == 0 { return Ok(false) }
    values.set(n,n)
    Ok(true)
}
"#,
    );
}

#[test]
fn dynamic_booleans_short_circuit_and_updates_evaluate_once() {
    let source = r#"
record Item { first:int, second:int }
record Toggle { enabled:bool }
fn bump(n:inout int) -> int { n = n+1; n }
fn blank(n:inout int) -> Item { Item { first:0, second:bump(inout n) } }
pub fn update(n:inout int) -> Item { Item { ..blank(inout n), first:bump(inout n) } }
pub fn enabled(toggle:atom<Toggle>, n:int) -> bool uses reads {
    toggle.get().enabled && n > 0 && n < 10
}
pub fn ready(flag:atom<bool>, n:inout int) -> bool uses reads {
    flag.get() && bump(inout n) > 0 && n < 10
}
pub fn fallback(flag:atom<bool>, n:inout int) -> bool uses reads {
    (flag.get() || bump(inout n) > 0) && n < 10
}
test "evaluate each operand at its source position" {
    let on = atom(true)
    let off = atom(false)
    var n = 0
    assert !ready(off,inout n)
    assert fallback(on,inout n)
    assert n == 0
    assert ready(on,inout n)
    assert fallback(off,inout n)
    assert n == 2
    let updated = update(inout n)
    assert updated.first == 3 && updated.second == 4 && n == 4
}
"#;
    let module = check_profiles("evaluation", source);
    module.run_tests().unwrap();
    for opts in [EmitOptions::dev(None), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Tests, opts).unwrap();
        support::run_lune_opt(&code, opts.optimize.unwrap_or(0));
    }
}

#[test]
fn linked_calls_supply_one_clone_argument_and_boolean_operands() {
    // Linked modules dispatch through a shared function table, so calls
    // have dynamic result packs even when the source has one return value.
    let project = support::temp_project(
        "[crate]\nname='sample'\nversion='0.1.0'\nrealm='client'\ncapabilities=['reads','writes','roblox']\n",
        r#"
record Item { n:int, other:int }
fn blank() -> Item { Item { n:0, other:2 } }
pub fn replace(n:int) -> Item { Item { ..blank(), n } }
pub fn changed(n:int) -> int { (Item { ..blank(), n }).other }
fn solid(part:Roblox.Part) -> bool uses reads,io(roblox) { part.CanCollide }
pub fn ready(part:Roblox.Part, root:Roblox.Instance, flag:bool) -> bool uses reads,writes,io(roblox) {
    part.Anchored && part.IsDescendantOf(root) && solid(part) && flag && part.Transparency < 1.0
}
"#,
    );
    let root = project.path();
    std::fs::write(
        root.join("default.project.json"),
        r#"{"name":"Sample","tree":{"$className":"DataModel","ReplicatedFirst":{
            "Boot":{"$className":"LocalScript","$properties":{"Source":"-- pristine:bootstrap"}},
            "Main":{"$className":"ModuleScript","$properties":{"Source":"-- pristine:module sample"}}
        }}}"#,
    )
    .unwrap();
    for release in [false, true] {
        let mut args = vec![
            "build",
            ".",
            "--rojo",
            "default.project.json",
            "-o",
            "sample.rbxlx",
        ];
        if release {
            args.push("--release");
        }
        support::assert_ok(support::cli_in(root, &args));
        let code = luau_analyze::rbxlx_sources(&root.join("sample.rbxlx"))
            .into_iter()
            .find(|s| s.contains("[\"ready\"]"))
            .unwrap();
        luau_analyze::check_roblox("linked", &code);
        luau_analyze::check_v2("linked", &code, true);
    }
}
