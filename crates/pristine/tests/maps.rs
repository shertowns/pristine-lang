use pristine::{
    compile,
    verify::{verify, Contract, Outcome},
};

#[test]
fn composite_map_operations() {
    let m = compile(include_str!("fixtures/maps.pr")).unwrap();
    m.run_tests().unwrap();
}

#[test]
fn map_key_and_failure_checks() {
    for (code, src) in [
        ("E0201","fn f(m:Map<(int,int),int>) { for (k,v) in m {} }"),
        ("E0201","fn f(a:Array<string>) { for (k,v) in a {} }"),
        ("E0202","fn f(m:Map<string,int>) { for (x,x) in m {} }"),
        ("E0220","enum E { A(x:int) } fn f(m: Map<E,int>)->int {0}"),
        ("E0220","record K { value:number } fn f(m: Map<(K,bool), int>)->int {0}"),
        ("E0210","fn f()->int { var m: Map<int,int> = Map.new() {m.set(1,2) m[1]} ?? 0 }"),
        ("E0209","fn f(x:Option<bool>)->bool { x[] }"),
        ("E0205","fn f(x:Option<bool>)->bool { x[true] ?? false }"),
        ("E0201","record A { v:int } record B { v:int } fn f()->int { var m:Map<A,int>=Map.new() m.set(B{v:1},2) 0 }"),
    ] {
        assert_eq!(compile(src).err().unwrap().code,code, "{src}");
    }
}

#[test]
fn scalar_verifier_reports_unknown_for_map_operations() {
    let m = compile("fn f()->int { var m:Map<bool,int>=Map.new() m.set(false,42) m[false] ?? 0 }")
        .unwrap();
    assert!(matches!(
        verify(&m, "f", Contract::default()),
        Outcome::Unknown(_)
    ));
}

#[test]
fn iterate_non_utf8_bytes() {
    let mut source = include_str!("fixtures/maps.pr").to_owned();
    source.push_str("pub fn roundtrip(k:bytes)->int { let m = copy_bytes(k) m[k] ?? 0 }");
    let key = pristine::Value::Bytes(vec![0xff, 0, 0x80]);
    let result = compile(&source).unwrap().run("roundtrip", &[key]).unwrap();
    assert_eq!(result, pristine::Value::Int(7));
}
