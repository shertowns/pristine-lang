use pristine::verify::{verify, Contract, Outcome};
use pristine::{compile, Value, MAX_INT};

#[test]
fn debit_proves_and_double_charge_replays() {
    let spec = "
        fn eligible(balance:int, price:int)->bool {
            0 <= balance && 1 <= price && price <= balance
        }
        fn exact(balance:int, price:int, result:int)->bool { result == balance - price }
    ";
    let contract = Contract {
        requires: &["eligible"],
        ensures: &["exact"],
    };
    for (body, mutant) in [
        ("balance - price", false),
        ("balance - price - price", true),
    ] {
        let module = compile(&format!(
            "{spec} fn debit(balance:int,price:int)->int {{ {body} }}"
        ))
        .unwrap();
        let outcome = verify(&module, "debit", contract);
        if mutant {
            let Outcome::Refuted {
                args,
                function,
                reason,
                ..
            } = outcome
            else {
                panic!("{outcome:?}")
            };
            assert_eq!(function, "exact");
            assert!(reason.contains("postcondition false"));
            assert_eq!(module.run("eligible", &args).unwrap(), Value::Bool(true));
            let mut observed = args.clone();
            observed.push(module.run("debit", &args).unwrap());
            assert_eq!(module.run("exact", &observed).unwrap(), Value::Bool(false));
        } else {
            assert_eq!(outcome, Outcome::Proved);
        }
    }
}

#[test]
fn branch_and_boolean_guards_protect_only_reached_operations() {
    let m = compile(
        "
        fn safe(x:int)->int { if x < 9007199254740991 { x + 1 } else { x } }
        fn safe_or(x:int)->bool { x == -9007199254740991 || x - 1 < x }
        fn safe_and(x:int)->bool { x < 9007199254740991 && x + 1 > x }
        fn unsafe(x:int)->int { let unused = x + 1 if x < 9007199254740991 { unused } else { x } }
        fn conditional(x:int)->int { if x == -9007199254740991 { x - 1 } else { x } }
    ",
    )
    .unwrap();
    for name in ["safe", "safe_or", "safe_and"] {
        assert_eq!(verify(&m, name, Contract::default()), Outcome::Proved);
    }
    for (name, input) in [("unsafe", MAX_INT), ("conditional", -MAX_INT)] {
        let outcome = verify(&m, name, Contract::default());
        let Outcome::Refuted { args, reason, .. } = outcome else {
            panic!("{outcome:?}")
        };
        assert_eq!(args, [Value::Int(input)]);
        assert!(reason.contains("R0001"));
    }
}

#[test]
fn undefined_predicates_assertions_and_vacuity() {
    let m = compile(
        "
        fn id(x:int)->int { x }
        fn impossible(x:int)->bool { x < -9007199254740991 }
        fn guarded(x:int)->bool { x < 9007199254740991 }
        fn increment(x:int)->bool { x + 1 > x }
        fn bad_post(x:int,result:int)->bool { result + 1 > x }
        fn never()->bool { assert false true }
        fn helper(x:int)->int { id(x) }
    ",
    )
    .unwrap();
    for (pre, post, failed) in [
        (&["increment"][..], &[][..], "increment"),
        (&[][..], &["bad_post"][..], "bad_post"),
    ] {
        let result = verify(
            &m,
            "id",
            Contract {
                requires: pre,
                ensures: post,
            },
        );
        assert!(
            matches!(result,Outcome::Refuted{function,args,..} if function==failed && args==[Value::Int(MAX_INT)])
        );
    }
    assert_eq!(
        verify(
            &m,
            "id",
            Contract {
                requires: &["guarded", "increment"],
                ensures: &["bad_post"]
            }
        ),
        Outcome::Proved
    );
    assert!(
        matches!(verify(&m,"never",Contract::default()),Outcome::Refuted{args,reason,..} if args.is_empty() && reason.contains("R0002"))
    );
    assert!(
        matches!(verify(&m,"id",Contract{requires:&["impossible"], ensures:&[]}),Outcome::Unknown(s) if s.contains("unsatisfiable"))
    );
    assert!(
        matches!(verify(&m,"helper",Contract::default()),Outcome::Unknown(s) if s.contains("unsupported call"))
    );
    assert!(
        matches!(verify(&m,"id",Contract{requires:&["id"], ensures:&[]}),Outcome::Unknown(s) if s.contains("signature"))
    );
}

#[test]
fn bool_results_do_not_hide_unsupported_numeric_semantics() {
    let m = compile(
        "
        fn wrapped()->bool { let x:u32 = 4294967295 x + 1 == 0 }
        fn floating()->bool { 0.5 < 1.5 }
        fn id(x:int)->int { x }
        fn float_post(x:int,result:int)->bool { let y:number = 0.5 y == y }
    ",
    )
    .unwrap();
    assert!(matches!(
        verify(&m, "wrapped", Contract::default()),
        Outcome::Unknown(_)
    ));
    assert_eq!(verify(&m, "floating", Contract::default()), Outcome::Proved);
    assert_eq!(
        verify(
            &m,
            "id",
            Contract {
                requires: &[],
                ensures: &["float_post"]
            }
        ),
        Outcome::Proved
    );
}

#[test]
fn evaluation_debit_contract_catches_exact_balance_mutation() {
    let contract_src = "
        fn domain(b:int, p:int)->bool { b >= 0 && p >= 0 }
        fn debit_result(b:int, p:int, r:int)->bool {
            if b >= p { r == b - p } else { r == -1 }
        }
    ";
    let contract = Contract {
        requires: &["domain"],
        ensures: &["debit_result"],
    };
    let control = "pub fn debit(balance: int, price: int) -> int {\n    if balance >= price { balance - price } else { -1 }\n}\n";
    let mutant = "pub fn debit(balance: int, price: int) -> int {\n    if balance > price { balance - price } else { -1 }\n}\n";
    let check = |src| {
        verify(
            &compile(&format!("{src}{contract_src}")).unwrap(),
            "debit",
            contract,
        )
    };
    assert_eq!(check(control), Outcome::Proved);
    assert!(
        matches!(check(mutant), Outcome::Refuted{args,function,..} if args[0] == args[1] && function == "debit_result")
    );
}

#[test]
fn sine_replay_checks_vacuity_and_genuine_failures() {
    let source = "
        fn impossible(x:number)->bool { sin(0.0) == 1.0 }
        fn identity(x:number)->number { x }
        fn wrong()->bool { assert sin(0.0) > 0.0 true }
        fn unsupported(x:number,result:number)->bool { let u:u32 = 1 u == 1 }
    ";
    let module = compile(source).unwrap();
    let pre = Contract {
        requires: &["impossible"],
        ensures: &[],
    };
    assert!(
        matches!(verify(&module, "identity", pre), Outcome::Unknown(reason)
        if reason.contains("precondition witness"))
    );
    assert!(
        matches!(verify(&module, "wrong", Contract::default()), Outcome::Refuted {reason, ..}
        if reason.contains("R0002"))
    );
    let post = Contract {
        requires: &[],
        ensures: &["unsupported"],
    };
    assert!(
        matches!(verify(&module, "identity", post), Outcome::Unknown(reason)
        if reason.contains("U32"))
    );
}

#[test]
fn rounding_and_path_guarded_overflow() {
    let source = "
        fn rounded(x:number)->number { x + 1.0 }
        fn tie(x:number)->bool { x == 9007199254740992.0 }
        fn grew(x:number,result:number)->bool { result > x }
        fn guard(x:number)->bool { x != 1.7976931348623157e308 || -x < 0.0 }
        fn dead(x:number)->number { if x != x { x * x } else { x } }
    ";
    let module = compile(source).unwrap();
    let contract = Contract {
        requires: &["tie"],
        ensures: &["grew"],
    };
    assert!(
        matches!(verify(&module, "rounded", contract), Outcome::Refuted {args, ..}
        if args == [Value::Number(9007199254740992.0)])
    );
    for name in ["guard", "dead"] {
        assert_eq!(verify(&module, name, Contract::default()), Outcome::Proved);
    }
}
