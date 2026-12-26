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

#[test]
fn binary_operands_keep_their_values_across_writeback() {
    support::run_both_backends(
        "operand_writeback",
        r#"
        record Wallet { balance: int, spent: int }
        fn debit(amount: inout int, price: int) -> int {
            amount = amount - price
            amount
        }
        fn pay(wallet: inout Wallet, price: int) -> Result<int, string> {
            if price > wallet.balance { return Err("denied") }
            var remaining = wallet.balance
            let charged = remaining - debit(inout remaining, price)
            wallet.balance = remaining
            wallet.spent = wallet.spent + charged
            Ok(charged)
        }
        test "publish both the debit and the charge" {
            let account = atom(Wallet { balance: 10, spent: 0 })
            assert account.transact(pay, 3) == Ok(3)
            assert account.get() == Wallet { balance: 7, spent: 3 }
            assert account.transact(pay, 8) == Err("denied")
            assert account.get() == Wallet { balance: 7, spent: 3 }
        }
        test "call, nested block and field writes" {
            var n = 10
            assert n != debit(inout n, 3)
            assert n + debit(inout n, 2) == 12
            assert n * debit(inout n, 1) == 20
            assert n > (if n == 4 { debit(inout n, 1) } else { 0 })
            assert n == 3
            var wallet = Wallet { balance: 10, spent: 0 }
            assert wallet.balance - debit(inout wallet.balance, 3) == 3
            assert wallet.balance == 7
            var x = 1
            assert x + { x = 9007199254740991; 1 } == 2
            assert x == 9007199254740991
            assert x != { x = 2; 2 }
            assert x == 2
        }
        test "short circuit still skips the right operand" {
            var n = 5
            assert n == 5 || debit(inout n, 1) == 4
            assert !(n == 0 && debit(inout n, 1) == 4)
            assert n == 5
        }
        "#,
    );
}

#[test]
fn json_text_is_identical_for_enum_payloads_and_numbers() {
    support::run_both_backends(
        "canonical_json",
        r#"
        enum Change { Idle, Credit(z: int, a: string, rate: number) }
        test "canonical keys preserve each payload slot" {
            let event = Change.Credit(1, "two", 0.1)
            let canonical = "{\"fields\":{\"a\":\"two\",\"rate\":0.1,\"z\":1},\"tag\":\"Credit\"}"
            let legacy = "{\"tag\":\"Credit\",\"fields\":{\"z\":1,\"a\":\"two\",\"rate\":0.10000000000000001}}"
            assert json_encode(event) == canonical
            assert json_encode(Change.Idle) == "{\"tag\":\"Idle\"}"
            for text in [canonical, legacy] {
                assert match json_decode<Change>(text) { Ok(c) => c == event, Err(_) => false }
            }
        }
        test "decimal, exponent and zero formatting" {
            assert json_encode([0.1, 0.0, -0.0, 1.0, -1.5]) == "[0.1,0.0,0.0,1.0,-1.5]"
            assert json_encode([1e-5, -1.23e-6, 1e-7, 1e15, -1.25e16, 1e21, 5e-324]) ==
                "[0.00001,-1.23e-6,1e-7,1000000000000000.0,-1.25e+16,1e+21,5e-324]"
        }
        "#,
    );
}

#[test]
fn json_number_text_matches_the_reference_across_binary64_exponents() {
    use pristine::{EmitOptions, EmitTarget};
    use std::fmt::Write;

    let module = compile("pub fn encode(n: number) -> string { json_encode(n) }").unwrap();
    // Construct the exact bits in Luau so a literal parser cannot mask rounding errors.
    let mut cases = String::new();
    let mut bits = 1u64;
    for exponent in 0..2047u64 {
        bits = bits.wrapping_mul(6364136223846793005).wrapping_add(1);
        let sample = (bits & 0x800f_ffff_ffff_ffff) | (exponent << 52);
        let value = f64::from_bits(sample);
        let expected = serde_json::to_string(&value).unwrap();
        writeln!(
            cases,
            "check({}, {}, {expected:?})",
            sample as u32,
            sample >> 32
        )
        .unwrap();
    }
    for opts in [EmitOptions::dev(Some(0)), EmitOptions::release()] {
        let code = module.emit_with_options(EmitTarget::Module, opts).unwrap();
        let script = format!(
            r#"local m = (function()
{code}
end)()
local buf = buffer.create(8)
local function check(lo, hi, expected)
    buffer.writeu32(buf, 0, lo)
    buffer.writeu32(buf, 4, hi)
    local actual = m.encode(buffer.readf64(buf, 0))
    assert(actual == expected, expected .. " vs " .. actual)
end
{cases}
print("complete")"#
        );
        let output = support::run_lune_opt(&script, opts.optimize.unwrap());
        assert_eq!(output.trim(), "complete");
    }
}
