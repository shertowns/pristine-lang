# Deriving a save and replication schema

Declare the record before `derive`. Choose a prefix for the generated functions and a positive version that fits in `u32`. Export the adapters with `pub derive`. Export a type alias too if another package needs the record type.

```pristine
record Diver { coins: int, gear: Array<string> }
pub type Data = Diver
pub derive Diver as diver version 2

test "apply a typed patch" {
    let a = Diver { coins: 5, gear: ["tank"] }
    let b = Diver { coins: 9, gear: ["tank"] }
    match diver_diff(a,b) {
        Ok(delta) => { assert diver_patch(a,delta) == Ok(b) },
        Err(_) => { assert false },
    }
}
```

| Generated call | Result |
| --- | --- |
| `diver_version()` | The integer `2` |
| `diver_encode(value)` | `Result<string,string>` with the checked JSON payload |
| `diver_decode(raw)` | `Result<Diver,string>` |
| `diver_restore(version,raw)` | Validated JSON at version 2. Other versions return an error. |
| `diver_diff(before,after)` | JSON object with `$v` and a string of encoded JSON for each changed top-level field |
| `diver_patch(before,delta)` | `Result<Diver,string>` after checking the version, field set, field values and resulting document |

A delta replaces each changed field completely. Repeating a delta is safe. The transport must still check ownership, generation and revision before applying one. Use a snapshot if a delta is too large or a revision is missing. Replicate a dedicated view record so clients never see a profile's receipt history or private fields.

## Storage rules

`json_decode_strict<T>(raw)` accepts the same types as `json_decode<T>`. It requires every declared field, including explicit `null` for an absent option, and rejects duplicate or unknown keys at any depth. Integer fields require integer tokens within range. A decimal or exponent cannot silently round to an integer. A document has a maximum of 262,144 UTF-8 bytes, 16,384 JSON values counting the root and all containers, and depth 64 starting at zero. A rejected document returns `Err("invalid schema document")`. The regular decoder keeps its permissive behavior for existing integrations.

The adapters check shape. Validate currency, inventory ownership and other game rules in a pure function. For an older version, decode its own strict schema, transform the typed data, check game invariants and call the current encoder. Reject unrecognized versions. Only initialize a missing key. A corrupt document, a missing field or a failed read must never reset progress.

See the [executable schema fixture](../crates/pristine/tests/fixtures/schema.pr) for nested arrays, maps, optionals, enums and a failed patch.
