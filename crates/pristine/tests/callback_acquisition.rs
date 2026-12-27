mod support;
use pristine::compile;
use support::{cli, run_both_backends, temp_project};

const TOKEN: &str = "resource Token { deinit {} }";
const MAKE: &str = "let t=Token.new() dispose(t)";
const CMP: &str = "let _ = [1,2].sort_by(|a,b| { let t=Token.new() dispose(t) a-b })";

fn rejects(source: &str, code: &str) {
    match compile(&format!("{TOKEN}\n{source}")) {
        Err(d) => assert_eq!(d.code, code, "{source} {d:?}"),
        Ok(_) => panic!("accepted {source}"),
    }
}

#[test]
fn invoking_a_comparator_charges_its_acquisitions() {
    for comparator in [
        CMP.to_owned(),
        format!("let c:fn(int,int)->int in frame=|a,b| {{ {MAKE} a-b }} let copy=c let _=[1,2].sort_by(copy)"),
    ] {
        rejects(&format!("resource Bag {{ deinit {{ {comparator} }} }}"),"E0232");
        rejects(&format!("property \"n\"(n:int) {{ {comparator} }}"),"E0250");
        rejects(&format!("test \"n\" {{ let cell=atom(0) cell.update(|n| {{ {comparator} n+1 }}) }}"),"E0222");
        rejects(&format!("fn increment(x:inout int) {{ {comparator} x=x+1 }} test \"n\" {{ let cell=atom(0) cell.update(increment) }}"),"E0224");
        rejects(&format!("fn pay(x:inout int)->Result<bool,string> {{ {comparator} Ok(true) }} test \"n\" {{ let cell=atom(0) let _=cell.transact(pay) }}"),"E0224");
        rejects(&format!("fn root()->int {{ {comparator} 0 }}
fn ops(s:int)->Array<int> {{ [s] }} fn step(s:int,a:int)->int {{s}} fn ok(s:int)->bool {{true}}
model \"m\" {{initial:root,actions:ops,step:step,invariant:ok}}"),"E0253");
    }
    rejects(
        &format!(
            "fn compare(a:int,b:int)->int {{ {MAKE} a-b }}
property \"n\"(n:int) {{ let _=[2,1].sort_by(compare) }}"
        ),
        "E0250",
    );
}

#[test]
fn parallel_workers_must_not_acquire_resources_or_register_callbacks() {
    for op in ["Parallel.map([1],", "Parallel.range(2,"] {
        rejects(
            &format!("fn f()->Array<int> uses yields {{ {op} |n| {{ {MAKE} n }}) }}"),
            "E0224",
        );
        rejects(&format!("fn work(n:int)->int {{ {MAKE} n }} fn f()->Array<int> uses yields {{ {op} work) }}"),"E0224");
    }
}

fn service(source: &str) -> tempfile::TempDir {
    temp_project("[crate]\nname='store'\nversion='1.0.0'\nrealm='server'\ncapabilities=['datastore','yields']",
        &format!("{TOKEN}\n{source}"))
}

#[test]
fn datastore_transforms_require_proven_nonacquiring_callbacks() {
    for call in [
        "Engine.datastoreUpdate(\"s\",\"k\",",
        "Engine.datastoreUpdateUser(\"s\",\"k\",10,",
    ] {
        for callback in ["transform", "cb", "mutable", "unknown"] {
            let dir = service(&format!(
                r#"
fn transform(v:Option<string>)->Option<string> {{ {MAKE} v }}
fn store(unknown:fn(Option<string>)->Option<string> in no_yield) uses io(datastore),yields {{
    let cb:fn(Option<string>)->Option<string> in no_yield=|v|{{ {MAKE} v }}
    var mutable:fn(Option<string>)->Option<string> in no_yield=|v|v
    mutable=cb
    let _={call}{callback})
}}"#
            ));
            let out = cli("check", dir.path(), &[]);
            let message = String::from_utf8_lossy(&out.stderr);
            assert!(
                !out.status.success() && message.contains("may acquire"),
                "{call} {callback}: {message}"
            );
        }
    }
    let dir = service(
        r#"
test "an immutable local retains the proof" {
    provide { DataStore.simulated() } {
        let cb:fn(Option<string>)->Option<string> in no_yield=|v|Some("value")
        let copy=cb
        assert Engine.datastoreUpdate("s","k",copy)==Ok(Some("value"))
    }
}
"#,
    );
    for args in [vec![], vec!["--release"]] {
        support::assert_ok(cli("test", dir.path(), &args));
    }
}

#[test]
fn constructing_a_closure_is_not_an_invocation_and_known_pure_calls_are_allowed() {
    run_both_backends(
        "nonacquiring",
        r#"
resource Token { deinit {} }
fn cmp(a:int,b:int)->int { a-b }
fn safe(x:inout int) {
    let deferred:fn()->int in no_yield=||{ let t=Token.new() dispose(t) 1 }
    let order:fn(int,int)->int in frame=|a,b|a-b
    let f=order
    let _=deferred
    assert [2,1].sort_by(f)==[1,2]
    assert [2,1].sort_by(cmp)==[1,2]
    assert [2,1].sort_by(|a,b| a-b)==[1,2]
    x=x+1
}
test "ordinary comparator" {
    let cell=atom(0)
    cell.update(safe)
    assert cell.get()==1
}
"#,
    );
}

#[test]
fn keyed_rows_charges_the_key_and_view_at_the_point_of_invocation() {
    for pair in [
        "bad_key,view",
        "key,bad_view",
        "|x|bad_key(x),view",
        "key,|x|bad_view(x)",
    ] {
        let dir = temp_project(
            "[crate]\nname='app'\nversion='1.0.0'\nrealm='client'\ncapabilities=[]",
            &format!(
                r#"{TOKEN}
fn key(i:int)->int {{ i }}
fn view(i:int)->UiView {{ UiCore.text(int_text(i)) }}
fn bad_key(i:int)->int {{ {MAKE} key(i) }}
fn bad_view(i:int)->UiView {{ {MAKE} view(i) }}
property "rows"(n:int) {{ let _=UiCore.column().keyed_rows([n],{pair}) }}"#
            ),
        );
        let out = cli("check", dir.path(), &[]);
        let message = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && message.contains("E0250"),
            "{pair}: {message}"
        );
    }
}

#[test]
fn mounting_a_renderer_applies_the_same_rules_to_named_and_inline_callbacks() {
    let manifest =
        "[crate]\nname='app'\nversion='1.0.0'\nrealm='client'\ncapabilities=['reads','writes']";
    for renderer in [
        "render",
        "cb",
        "|x| { let t=Token.new() dispose(t) UiCore.text(int_text(x)) }",
    ] {
        let alias = if renderer == "cb" {
            "let cb:fn(int)->UiView in no_yield=render"
        } else {
            ""
        };
        let dir = temp_project(
            manifest,
            &format!(
                r#"{TOKEN}
fn render(x:int) -> UiView in no_yield {{ {MAKE} UiCore.text(int_text(x)) }}
pub fn bind(s:UiSurface,a:atom<int>)->Connection uses reads,writes {{
    {alias}
    s.mount_state(a,{renderer})
}}"#
            ),
        );
        support::assert_ok(cli("check", dir.path(), &[]));
        for opts in [vec![], vec!["--release"]] {
            let code = support::assert_ok(cli("emit", dir.path(), &opts));
            support::luau_analyze::check_clean("mount_acquisitions", &code);
        }
    }
    for body in ["let t=Token.new()", "let _=s.display_order(x)", "a.set(x)"] {
        let dir = temp_project(
            manifest,
            &format!(
                r#"{TOKEN}
fn bind(s:UiSurface,a:atom<int>)->Connection uses reads,writes {{
    s.mount_state(a,|x| {{ {body} UiCore.text(int_text(x)) }})
}}"#
            ),
        );
        assert!(!cli("check", dir.path(), &[]).status.success(), "{body}");
    }
}
