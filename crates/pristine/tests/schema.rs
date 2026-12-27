mod support;
use pristine::compile;
use support::run_both_backends;

#[test]
fn generate_typed_save_and_delta_adapters() {
    run_both_backends("schema", include_str!("fixtures/schema.pr"));
}

#[test]
fn generated_adapters_are_hygienic_and_check_types_and_version() {
    run_both_backends(
        "hygiene",
        r#"
record X { value: int, changes: bool, raw: string }
pub derive X as x version 1
pub fn json_decode_strict(raw: string) -> bool { false }
pub fn json_encode(x: X) -> string { "wrong" }
test "private codec names" {
    let a = X { value: 1, changes: false, raw:"test" }
    let b = X { value: 2, changes: false, raw:"ok" }
    assert x_encode(a) != Ok("wrong")
    match x_diff(a,b) { Ok(d) => { assert x_patch(a,d) == Ok(b) }, Err(_) => { assert false } }
}
"#,
    );
    for declaration in [
        "derive Missing as x version 1",
        "record X { n:int } derive X as x version 0",
        "record X { n:int } derive X as x version 4294967296",
        "record X { n: Player } derive X as x version 2",
        "enum X { Idle } derive X as x version 1",
        "record X { n:int } derive X as x version 1 fn x_version() -> int { 2 }",
        "record X { n:int } derive X as x version 1 fn y() { let b = x_encode(2) }",
    ] {
        assert!(compile(declaration).is_err(), "{declaration}");
    }
}

#[test]
fn strict_schema_byte_and_value_limits_are_inclusive() {
    run_both_backends(
        "budgets",
        r#"
test "encoded byte and value budgets" {
    let items = Array.repeat(0, 16383)
    assert json_decode_strict<Array<int>>(json_encode(items)) == Ok(items)
    assert json_decode_strict<Array<int>>(json_encode(items.push(0))) == Err("invalid schema document")
    let text = str_join(Array.repeat("abcdefgh",32767), "")
    let exact = concat(text,"123456")
    assert byte_len(json_encode(exact)) == 262144
    assert json_decode_strict<string>(json_encode(exact)) == Ok(exact)
    assert json_decode_strict<string>(concat(json_encode(exact)," ")) == Err("invalid schema document")
}
"#,
    );
}

#[test]
fn pure_adapters_bound_both_expanded_canonical_data_and_nested_patch_fields() {
    run_both_backends(
        "generated_budgets",
        r#"
record Sample { xs: Array<number> }
pub derive Sample as sample version 1
pub fn validate(raw: string) -> Result<string,string> { sample_restore(sample_version(),raw) }
pub fn round_trip(x: Sample) -> Result<Sample,string> { sample_decode(try sample_encode(x)) }
pub fn update(a: Sample, b: Sample) -> Result<Sample,string> { sample_patch(a,try sample_diff(a,b)) }
test "short exponent notation expands past byte budget" {
    let raw = concat(concat("{\"xs\":[",str_join(Array.repeat("1e15",16380),",")),"]}")
    assert byte_len(raw) < 262144
    assert validate(raw) == Err("invalid schema document")
}
test "a string inside a patch does not hide an oversized field" {
    let x = Sample { xs:[] }
    let y = Sample { xs:Array.repeat(0.0,16385) }
    assert sample_diff(x,y) == Err("invalid schema document")
    assert round_trip(x) == Ok(x)
    assert update(x,x) == Ok(x)
}
"#,
    );
}
