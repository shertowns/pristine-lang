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
        ("E0220","enum E { A(x:int) } fn f(m: Map<E,int>)->int {0}"),
        ("E0220","record K { value:number } fn f(m: Map<(K,bool), int>)->int {0}"),
        ("E0210","fn f()->int { var m: Map<int,int> = Map() {m.set(1,2) m[1]} ?? 0 }"),
        ("E0209","fn f(x:Option<bool>)->bool { x[] }"),
        ("E0205","fn f(x:Option<bool>)->bool { x[true] ?? false }"),
        ("E0201","record A { v:int } record B { v:int } fn f()->int { var m:Map<A,int>=Map() m.set(B{v:1},2) 0 }"),
    ] {
        assert_eq!(compile(src).err().unwrap().code,code, "{src}");
    }
}

#[test]
fn scalar_verifier_reports_unknown_for_map_operations() {
    let m =
        compile("fn f()->int { var m:Map<bool,int>=Map() m.set(false,42) m[false] ?? 0 }").unwrap();
    assert!(matches!(
        verify(&m, "f", Contract::default()),
        Outcome::Unknown(_)
    ));
}
