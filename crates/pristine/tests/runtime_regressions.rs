mod support;

use pristine::{compile, Value};

#[test]
fn stalled_receivers_report_the_wait_and_unwind_resources() {
    let source = r#"
        resource Lease { async close {} }

        fn wait() uses writes, yields {
            let lease = Lease.new()
            let (tx, rx) = channel<int>()
            let head = rx.receive()
            let rest = rx.finish()
            close(lease)
        }
        fn join_workers() uses writes, yields {
            let workers = TaskScope.new()
            spawn(workers) { wait() }
            spawn(workers) { wait() }
            join(workers)
        }
        fn consume() uses writes, yields {
            let (tx, rx) = channel<int>()
            for value in rx { assert false }
        }

        test "before" { assert true }
        test "blocked" { wait() }
        test "after" { assert false }
    "#;
    let module = compile(source).unwrap();
    for (name, site) in [
        ("wait", "rx.receive()"),
        ("join_workers", "rx.receive()"),
        ("consume", "rx"),
    ] {
        let diagnostic = module.run(name, &[]).unwrap_err();
        assert_eq!(diagnostic.code, "R0007", "{name}: {diagnostic:?}");
        let span = diagnostic.span;
        assert_eq!(&source[span.start..span.end], site);
    }
    let counts = module.resource_counts()["__release_Lease"];
    assert_eq!((counts.acquired, counts.released), (3, 3));

    let outcomes = module.run_tests_filtered(1, None);
    assert_eq!(outcomes.len(), 3);
    assert!(outcomes[0].passed);
    assert_eq!(outcomes[1].error.as_ref().unwrap().code, "R0007");
    assert_eq!(outcomes[2].error.as_ref().unwrap().code, "R0002");
}

#[test]
fn long_left_associated_sum_checks_and_evaluates_on_the_default_stack() {
    let source = format!("fn sum(n: int) -> int {{ n{} }}", " + n".repeat(79));
    let module = compile(&source).unwrap();
    assert_eq!(
        module.run("sum", &[Value::Int(3)]).unwrap(),
        Value::Int(240)
    );
}

#[test]
fn json_round_trips_adjacent_and_subnormal_numbers() {
    let n: f64 = 0.20007544457494542;
    let values = [
        n.next_down(),
        n,
        n.next_up(),
        f64::from_bits(1),
        -f64::from_bits(1),
        f64::MIN_POSITIVE.next_down(),
        f64::MIN_POSITIVE,
        f64::MAX,
    ];
    let literals = values
        .iter()
        .map(|v| format!("{v:e}"))
        .collect::<Vec<_>>()
        .join(", ");
    let source = format!(
        r#"
            test "exact JSON numbers" {{
                for n in [{literals}] {{
                    assert n != 0.0
                    assert match json_decode<number>(json_encode(n)) {{
                        Ok(v) => v == n,
                        Err(_) => false,
                    }}
                }}
            }}
        "#
    );
    support::run_both_backends("json_numbers", &source);
}

#[test]
fn json_sorts_record_keys_and_decodes_either_order() {
    support::run_both_backends(
        "json_record_keys",
        r#"
            record Pair { z: int, a: string }

            test "record key order" {
                let p = Pair { z: 2, a: "first" }
                let encoded = json_encode(p)
                assert encoded == "{\"a\":\"first\",\"z\":2}"
                for text in [encoded, "{\"z\":2,\"a\":\"first\"}"] {
                    assert match json_decode<Pair>(text) {
                        Ok(v) => v == p,
                        Err(_) => false,
                    }
                }
            }
        "#,
    );
}
