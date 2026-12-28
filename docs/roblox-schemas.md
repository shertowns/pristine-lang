# Deriving a save and replication schema

Declare the record first. `pub derive` exports functions under the chosen prefix. Versions must fit in a positive `u32`. Export a type alias for use across packages.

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

A delta replaces each changed field. Applying it twice is safe. Check ownership, generation and revision before patching. Send a snapshot for revision gaps or oversized deltas. Replicate a separate view so clients never see receipts or private profile fields.

## Storage rules

`json_decode_strict<T>` requires every field, including `null` for an absent option. It rejects duplicate or unknown keys at any depth. Integers must be in range and written without a decimal point or exponent.

Documents can contain up to 262,144 UTF-8 bytes and 16,384 JSON values including containers. Maximum depth is 64 with the root at zero. Rejection returns `Err("invalid schema document")`. Existing `json_decode<T>` calls stay permissive.

Decode older versions against their own strict schemas. Transform the data, validate game rules such as inventory ownership, then encode the current version. Reject unknown versions. Initialize only a missing key. Failed reads and corrupt records must never reset progress.

See the [executable schema fixture](../crates/pristine/tests/fixtures/schema.pr) for nested arrays, maps, optionals, enums and a failed patch.
