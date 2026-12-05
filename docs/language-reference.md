# Pristine language reference

Back to the [CLI and guide index](compiler-cli.md).

## Source subset

A module contains `fn` or `pub fn` declarations and inline `test "name" { ... }` blocks. Function signatures accept scalars, local records and enums, and nested `Option<T>` and `Result<T, E>` types. Their final expression supplies the result. A function may call a later declaration. The checker rejects recursive calls.

Blocks support immutable `let` bindings, discard bindings (`let _ = expr`), mutable `var` bindings, assignment, optional type annotations and `assert` statements. Semicolons after statements are optional. Conditional expressions support chained `if ... { ... } else if ... { ... } else { ... }` branches returning the same type; statement-position `if` and `if ... else if ...` chains may omit a trailing `else`. Record literals support both leading and trailing functional update spreads (`State { ..cur, open: false }` and `State { open: false, ..cur }`). Multi-file crates can split source across files with top-level `mod name;` declarations (resolving `name.pr` or `name/mod.pr`). A binding is visible after its initializer, in its block and nested blocks.

Use `for sample in report.samples { ... }` to visit an `Array<T>` in order. The loop evaluates its source once. At the Luau boundary, array parameters capture mutable native tables through all statically declared nested array levels. This also preserves a packed record when the host later mutates its original input. Rebinding the array in the body leaves the current traversal intact. `for i in range(first, end) { ... }` evaluates both exact integer bounds on entry, visits `first` through `end - 1`, and performs zero iterations when `first >= end`. Both forms support local accumulators, `break`, and `continue`. They add no suspension or authority of their own. The [array fixture](../crates/pristine/tests/fixtures/arrays/iteration.pr) shows nested loops and a consuming prefix.

In a plain array or range loop, a statement such as `if weight <= 0 { continue }` emits a native Luau jump. A weighted scan can skip zero weights and break at a threshold without creating a callback per item. Loops with exits inside a value-producing expression or across a resource cleanup callback retain guarded control flow.

The shared [random package](../std/random/src/lib.pr) exposes a deterministic MINSTD stream. Create a stream with `seed(value)`, inspect its persisted word with `state`, save a copy before speculative work, and pass the active stream by `inout` to `next`, `unit`, `index`, `next_bool`, `chance`, `range_int`, `range_number`, `weighted_index`, or `fork` (or derive a keyed sub-stream purely with `derive`). A persisted seed replays the same draws in the reference interpreter and Luau.

For a fresh gameplay seed, a package with the `entropy` capability can call `Engine.gameplaySeed() -> int uses io(entropy)`. A linked realm samples `Random.new():NextInteger(1, 2147483646)` on demand. This source is intended for non-cryptographic gameplay. Passing the chosen seed to `seed` makes subsequent draws deterministic. In a reference-host test, `Module::queue_model_gameplay_seed` injects observations in FIFO order. An empty queue reports a missing host seed. [Roblox Random API](https://create.roblox.com/docs/reference/engine/datatypes/Random) · [Tested source and host setup](../crates/pristine/tests/gameplay_seed.rs)

```pristine
use random::seed;
use random::next;

pub fn draw() -> int uses io(entropy) {
    var stream = seed(Engine.gameplaySeed())
    next(inout stream)
}
```

Boolean operators include `!`, short-circuit `&&` and `||`. Parentheses group expressions and `//` starts a line comment.

A `string` is a sequence of Unicode scalar values encoded as UTF-8. Both backends preserve the exact text, including NUL. Equality (`==` and `!=`) compares the bytes without Unicode normalization. Exported Luau functions validate incoming `string` values as UTF-8 to match the reference interpreter’s Rust `String`.

Write literals in double quotes. Use `\"`, `\\`, `\n`, `\r`, `\t` and `\0` for a quote, backslash, newline, carriage return, tab and NUL. Other Unicode characters can appear directly. Pass a literal as one shell argument, for example `pristine run "$fixtures/strings.pr" echo '"雪\nline"'`. The CLI prints the decoded text followed by a newline. String terms in verified contracts currently yield `Unknown`.

Use `concat(left, right)` to join two strings and `int_text(n)` to render an exact `int` in decimal. For example, `concat(asset, "|0")` produces `"PotOfGold|0"` when `asset` is `"PotOfGold"`. For a variable tier, use `concat(concat(asset, "|"), int_text(tier))`.

| Pure call | Result |
| --- | --- |
| `ascii_upper(text)` | Converts ASCII `a`–`z` to `A`–`Z` and preserves all other characters. |
| `ascii_alnum(text)` | Keeps only ASCII letters and digits, in their original order and case. |
| `byte_len(text)` | Returns the UTF-8 byte count as an `int`. For example, `byte_len("雪")` is `3`. |
| `truncate_bytes(text, limit)` | Returns the longest prefix of complete Unicode scalar values that fits in `limit` bytes. A nonpositive limit gives `""`. |

For a 20-character ASCII promo code, uppercase and filter before truncating. `truncate_bytes(ascii_alnum(ascii_upper(" sum-mer 25! ")), 20)` returns `"SUMMER25"`. [Executable string examples](../crates/pristine/tests/fixtures/strings.pr)

Use `bytes` for opaque binary strings such as historical Luau dictionary keys. A Luau parameter of this type accepts any native string, including invalid UTF-8. `as_bytes(text)` preserves a UTF-8 string’s encoding, `bytes_len(value)` counts the original bytes, and `bytes_concat(a, b)` joins two byte sequences. The reference and Lune CLI use hex with a `0x` prefix for byte arguments and results. For example, appending `as_bytes("|0")` to `0xff00` produces `0xff007c30`. [Inventory migration with binary keys](../examples/legacy-inventory/README.md)

| Pure operation on `bytes` | Behavior |
| --- | --- |
| `a < b`, `a <= b`, `a > b`, `a >= b` | Compare the first differing bytes as unsigned values from 0 to 255. A proper prefix sorts first, so `0x6100` precedes `0x6100ff`. |
| `bytes_contains(haystack, needle)` | Finds a literal, contiguous sequence. The empty needle matches every value, including the empty haystack. Characters such as `.` and `%` match themselves. |
| `ascii_lower(value)` | Maps ASCII `A`–`Z` to `a`–`z`. Every other byte is preserved, including NUL and `0xff`. |
| `bytes_trim(value)` | Removes space, tab, LF, VT, FF (form feed, `0x0c`), and CR from both ends. Interior bytes are preserved. |

For a case-insensitive inventory search, use `bytes_contains(ascii_lower(label), ascii_lower(bytes_trim(query)))`. An all-whitespace query matches every label. For a stable tiebreak between equal labels, compare the original binary keys. [Runnable inventory example](../crates/pristine/tests/fixtures/inventory_bytes.pr)

### Effects and authority

An omitted `uses` clause declares pure invocation. A call to a function declared `uses reads, io(datastore)` requires both effects in the caller, including through generic instantiation and package imports. A handled bracket call consumes the callee's `fails` effect. Contracts are checked as pure expressions.

Use `in no_yield` or `in frame` after the effects to publish a stronger context guarantee. An ordinary effectful signature defaults to `serial`. Pure signatures and signatures with only `fails` default to `frame`. Both restricted contexts exclude `yields` and `awaits`. A frame function can call other frame functions. The checker rejects recursive calls. A receiver loop such as `for event in rx { ... }` may suspend while waiting for a message and requires a yielding context.

Set `capabilities = ["reads", "datastore"]` under `[crate]` to bound the authority of each function and inline test. Imported calls charge the callee's transitive authority. For example, a pure wrapper that handles a failable call still requires the manifest capability `fails` when invoked. Importing the wrapper alone incurs no charge. An omitted capability list permits `fails` for compatibility with existing projects. Standalone source files have no manifest bound.

A callable type can publish a wider authority bound. Invoking `Installer` below may write and requires the caller’s crate to have both `writes` and `datastore`. Returning or copying the installer preserves its bound. Assignments may widen the bound. On a named function, an explicit `authority(...)` checks the computed summary against the published ceiling. Without that clause the compiler computes the authority summary from the body.

```pristine
type Installer = fn() -> int uses writes authority(io(datastore));
fn invoke<F: Installer>(f: F) -> int uses writes { f() }
trait Install { fn install() -> int uses writes authority(io(datastore)); }
fn as_object(f: Installer) -> dyn Install { impl Install { install = f } }
```

A bounded generic call charges its static bound. `as_object(f).install()` dispatches through the checked method slot. This subset supports single-method trait objects backed by concrete by-value functions. Callable parameters at exported Luau entry points accept compiler-issued values with compatible signatures.

A package-private `signal changed: fn(int) uses io(datastore) in no_yield;` declares a synchronous event. `changed.connect(handler)` returns an affine `Connection` and charges the handler's latent authority. Bind the result and consume it with `dispose(c)`, `scope.own(c)`, or `app.own(c)`. Installers can return `Connection` through direct, generic, and trait calls. Return a local connection by name or return the installer call directly. The caller takes over cleanup. A CLI entry or automatically invoked place `start` must consume any connection it acquires.

`changed.emit(value)` invokes live handlers in registration order and charges the event's invocation and authority bounds. New registrations participate in the next emission. Synchronous recursive emission of the same active signal raises `R0005`. For single-argument events, `changed.connect(|value| { ... }, guard)` moves an optional local resource into the registration. The callback can capture immutable copyable bindings. The guard's synchronous cleanup may use `writes`. Disposing the connection prevents queued callbacks from starting. Any entered callback retains its captures until the last invocation exits, including on panic. Native Players registrations use the same delivery rule and accept a scope directly.

### Mutable records and inout

```pristine
record Count { n: int }
fn bump(c: inout Count) -> int { c.n = c.n + 1; c.n }
pub fn example() -> int {
    var count = Count { n: 3 }
    let old = count
    bump(inout count);
    old.n + count.n
}
```

`example()` returns `7`. A loan can target a whole variable or a nested record field. Distinct sibling fields can be loaned in the same call. Reading or writing an overlapping path from another argument is a compile error. A failure context accepts loans of its fresh locals.

The emitted Luau ABI represents an `inout T` argument with `get: () -> T` and `set: (T) -> ()` callbacks for one exclusive place. An exported function reads and validates the incoming value once. Integer zero normalization happens locally. Each assignment takes effect immediately, including when a later assertion panics or the function exits with failure or `Err`. Forwarding a whole parameter reuses the accessor. A host caller must honor the same exclusive access contract.

Fresh mutable record constructors provide unique backing. Taking an aggregate value from a mutable place freezes its reachable record backing. A later write shallow-clones each frozen record on the path it changes and reuses writable records. Run `pristine emit INPUT --copy-report -o output.luau` to see the source sites for conditional path copies, record-update copies and inout accessors on stderr. The report describes generated code. The actual number of path copies depends on which values have been shared at runtime.

### Atoms and value sets

An `atom<T>` is a copyable handle to shared state. Construct one with `atom(value)` or `atom<T>(value)`. An annotation supplies the type for `atom(None)` and `atom(Set.new())`. Construction, `set`, `update`, and `transact` require `writes`. A `get` requires `reads` and returns a snapshot. Handles can cross helper calls and be captured by tasks and Player callbacks.

The following server-package functions track departure by player instance. Their package declares `reads` and `writes`.

```pristine
fn mark(departing: atom<Set<Player>>, p: Player) uses writes in no_yield {
    departing.update(|s| s.insert(p))
}
fn prune(departing: atom<Set<Player>>) uses reads, writes in no_yield {
    let gone = departing.get().filter(|p| !Engine.underPlayers(p))
    departing.update(|s| s.remove_all(gone))
}
```

An update accepts a pure, nonyielding expression `|old| replacement` or a named pure `fn(inout T)`. It publishes once after the transformation returns. A panic discards even assignments made through the transformation's private inout argument. Payloads must be concrete copyable data. The checker rejects owners nested inside records or collections, open type parameters, realm handles, channel endpoints, and erased callables.

`state.transact(transition, request)` accepts a named, concrete source function with signature `fn transition(draft: inout T, request: Q) -> Result<R, E>`. Use `state.transact(transition)` for a function taking only the draft. The checker requires pure invocation, empty latent authority, a nonyielding context, and no resource acquisition. The state and optional by-value request must contain only immutable data, including inside records and collections. The caller evaluates the request before the transaction takes its snapshot. The transition can mutate the private draft and call other pure functions. Returning `Ok` publishes that draft once. Returning `Err` preserves the old state and forwards the error. A panic propagates and leaves earlier snapshots and the atom intact.

The [purchase control](../crates/pristine/tests/fixtures/transactions/purchase.pr) passes the authenticated buyer and request together to a source transition. It keys receipts by buyer and request ID and performs authorization, debit, grant and receipt insertion against one draft.

`Set.new()` creates an empty value set. Set keys include exact integers, strings, bools, borrowed Instance handles, and tuples, records or payload-free enums that implement the map key rules. For example, two separately constructed `(buyer, request_id)` pairs with equal components identify the same receipt. `contains` tests membership. `insert`, `remove`, `remove_all`, and `filter` produce new sets and preserve existing snapshots. A filter predicate may read engine state. Player membership uses instance identity, including when a second Player joins with the same UserId.

### Mutable deques

Create an empty queue with an expected concrete type, for example `let q: Deque<Entry> = Deque.new()`. Copies of the handle refer to the same queue. An item can contain ordinary copyable source data and borrowed `Player` handles, including inside records. Each stored item is a snapshot. Mutating a record returned by `get` or `popFront` updates the local copy. Use `replace` to update the queue.

| Operation | Result | Effect |
| --- | --- | --- |
| `Deque.new()` | Fresh empty queue | `writes` |
| `q.len()` | Element count as `int` | `reads` |
| `q.toArray()` | Fresh one-based `Array<T>` in FIFO order, leaving the queue intact. The item type must be a legal array element. | `reads` |
| `q.append(item)` | `()` | `writes` |
| `q.get(index)` | `Some(item)` for indices 1 through `len()`, otherwise `None` | `reads` |
| `q.replace(index, item)` | `true` on replacement, `false` for an out-of-range index | `writes` |
| `q.popFront()` | First item as `Some(item)`, or `None` when empty | `writes` |

`toArray` takes O(n) time and space. For fixed-size items, `append` takes amortized O(1) time and the other operations take O(1) time in queue length. Snapshotting or copying a variable-size item can take time proportional to the item size. The Luau runtime uses a growing ring buffer and clears removed slots. The Rust reference backend uses `VecDeque`. Exported arguments require the handle created for the same item type and module instance.

For a numeric terrain raster, return `grid.toArray()` from a checked function. The Luau host can take a writable copy with `local cells = table.clone(api.denseField(grid))`. The conversion copies the wrapped buffer in at most two bulk moves, preserves the queue, and avoids a host call per cell.

### Stored options and results

```pristine
fn lookup(flag: bool) -> Result<Option<int>, bool> {
    if flag { Ok(Some(0)) } else { Err(false) }
}
pub fn read(flag: bool) -> Result<int, bool> {
    let found = try lookup(flag)
    Ok(match found { Some(n) => n, None => -1 })
}
```

Prefix `try` extracts an `Ok` payload. An `Err` returns immediately from the enclosing function, which must return a Result with the same error type. Match a Result with both `Ok(value)` and `Err(cause)` arms. A function result, call parameter, record field or local annotation supplies the type for `None`, `Ok` and `Err`. For example, `let x: Option<Option<bool>> = Some(None)` stores a present option containing an absent option.

For a CLI parameter of type `Option<Option<bool>>`, pass `'Some(None)'`, `'Some(Some(false))'` or `None`. Quote parenthesized arguments in the shell.

In emitted modules, `None` is Luau `nil`. `Some(false)` is `false` and `Some(0)` is `0`. A present nested option uses a frozen box. Results carry their tag and payload in frozen tables. Returned boxes and Results can be passed back to functions in the same emitted module.

### Maps and tuples

```pristine
record Cell { row: int, column: int }
pub fn stored() -> bool {
    var m: Map<(Cell, bool), Option<int>> = Map()
    let k = (Cell { row: 1, column: 2 }, false)
    m.set(k, None)
    if let v = m[(Cell { column: 2, row: 1 }, k.1)] { v == None } else { false }
}
```

`Map()` constructs an empty map using its expected type. `m.set(k, v)` inserts or replaces a value on a mutable place. In a failure context the place must be fresh. A map read with `m[k]` succeeds for every present key, including a key storing `None`. A missing key fails. Bind a map before an update to retain its old contents.

Value map keys include `string`, `bytes`, `int`, `u32`, `i32`, `bool`, payload-free enums, and tuples or records of key components. Tuple types and literals use parentheses and at least two comma-separated components. Projections start at zero (`k.0`, `k.1`). Lookup follows tuple order and record declaration order. Record and enum types retain their nominal identity. For composite keys the Luau backend copies the nested tables along the updated key path and shares untouched branches.

Iterate a `Map<string,T>` or `Map<bytes,T>` with a key and value binding. The loop evaluates its source once and visits each entry in that snapshot, including entries storing `None`. Iteration order is unspecified. String keys retain their exact UTF-8 bytes, including embedded NUL. The `bytes` key type also accepts non-UTF-8 identifiers.

```pristine
record LegacyStack { asset: string, count: int }
fn counts_by_asset(legacy: Map<string,LegacyStack>) -> Map<string,int> {
    var counts: Map<string,int> = Map()
    for (old_key, stack) in legacy {
        let asset = stack.asset
        let previous = counts[asset] ?? 0
        counts.set(asset, previous + stack.count)
    }
    counts
}
```

For incremental building, use a local map and bind the lookup key before updating it. Luau reuses the writable table across direct local writes. Publishing the map as a value freezes that snapshot. The next write copies its root once. The Rust evaluator updates a uniquely owned tree in place, with logarithmic insertion cost. Taking a snapshot on every iteration can therefore make either backend copy the growing map repeatedly.

### Numeric expressions

```pristine
pub fn product() -> u32 { 0xffffffff * 0xffffffff }
pub fn ratio(a: int, b: int) -> number {
    if b != 0 { a / b } else { 0.0 }
}
```

`product()` returns `1`. Its return annotation gives the multiplication and both literals type `u32`. Integer literals use decimal or `0x` hexadecimal digits and default to `int`. A parameter, return type, annotated binding or typed operand can supply their numeric type. A decimal point or exponent gives a literal type `number`, as in `0.5` and `1e-3`. Use exponent notation for finite numbers above the exact integer literal range.

| Type | Accepted values | Arithmetic |
| --- | --- | --- |
| `int` | −9,007,199,254,740,991 through 9,007,199,254,740,991 | Checked `+`, `-`, `*`. Division produces `number`. |
| `number` | Finite binary64 values, including signed zero | Checked `+`, `-`, `*`, `/`. Non-finite results raise `R0001`. |
| `u32` | 0 through 4,294,967,295 | `+`, `-` and `*` wrap modulo 2³². |
| `i32` | −2,147,483,648 through 2,147,483,647 | `+`, `-` and `*` wrap as signed two’s-complement values. |

Unary minus follows the operand type. Each literal must fit its inferred type before arithmetic starts. Dimensionless arithmetic requires compatible numeric operands. Calls and returns also require matching types. For example, an `int` binding cannot be passed to a `number` parameter, while the literal `2` can.

**32-bit words.** For two `u32` values or two `i32` values, use `a & b` for AND, `a | b` for OR, `a ^ b` for XOR, and `~a` for the complement. The result has the operand's word type. For exponentiation use `pow[x, y]`. From highest to lowest, precedence is prefix operators, multiplication and division, addition and subtraction, shifts, `&`, `^`, `|`, then comparisons.

Both shifts take an `int` count. For positive counts, `<<` fills with zeros, `u32 >>` fills with zeros, and `i32 >>` extends the sign bit. Negative counts reverse direction. In particular, a negative count on `<<` shifts right **with zeros** for both word types. A count of zero preserves the word. A magnitude of 32 or more shifts out every original bit, giving zero or the extended sign.

`low_u32(counter)` takes the low 32 bits of any exact `int`, including a negative one. `u32_to_int(word)` widens the unsigned result exactly. For example, `u32_to_int(low_u32(-1))` returns `4294967295`. Run the [scanner hash example](../examples/scanner-hash.pr) with `pristine run examples/scanner-hash.pr scannerHash 12345 1 0` to obtain `2378990682`. Its inline tests check both lanes against the game's 32 recorded hashes and exercise counter rollover.

A divisor must be a nonzero literal, have a checked interval excluding zero, or be an immutable binding guarded by a comparison with zero, as in `ratio`. The checker also follows the opposite branch of `b == 0` and short-circuit conditions such as `b != 0 && a / b > 1`. An unguarded divisor is a compile error (`E0207`). Runtime division checks the denominator and the finiteness of the quotient.

Checked numeric functions use bracket calls in a failure context. For example, `format_fixed[parse_number[".125"], 2] ?? "invalid"` produces `"0.12"`.

| Call | Result | Behavior |
| --- | --- | --- |
| `checked_mul[a, b]` | `number` | Multiplies two `number` values with the same binary64 rounding as `*`, including subnormal results and signed zero. Overflow fails. In `checked_mul[base, multiplier] ?? capacity`, only failure selects the fallback. |
| `pow[x, y]` | `number` | Raises `x` to `y`. A non-finite result fails, including overflow and a negative base with a fractional exponent. `pow[0, 0]` returns one. |
| `log10[x]` | `number` | Computes the base-ten logarithm. Zero and negative inputs fail. |
| `parse_number[text]` | `number` | Reads an optionally signed decimal with at least one ASCII digit and an optional signed decimal exponent. Accepts `".5"` and `"2."`. Whitespace, hexadecimal, separators, trailing characters and non-finite results fail. Underflow may yield signed zero. |
| `number_text[x]` | `string` | Emits 17 significant decimal digits in scientific notation with a lowercase `e` and an unpadded exponent. Parsing recovers the binary64 value, including the sign of zero. |
| `format_fixed[x, digits]` | `string` | Emits exactly `digits` fractional digits, rounding the binary64 input to nearest with ties to even. Precision must be an `int` from 0 through 17. Fixed output includes all integer digits, up to 328 characters including sign and fraction. |

### Bounded numbers and units

```pristine
pub type Health = number where 0 <= self && self <= 1000
type TravelTime = number<s>
type Distance = number<studs>
type Speed = number<studs / s>

pub fn read_health(x: number) -> Health uses fails { Health[x] }
pub fn distance(v: Speed, elapsed: TravelTime) -> Distance { v * elapsed }
```

A bounded alias accepts a finite decimal endpoint on each side of `self`.
Use `<` or `<=` independently at each end. Endpoints and comparisons use
binary64. For example, `0 < self` excludes both signed zeros and includes
the smallest positive subnormal. Empty intervals and out-of-range literals
are compile errors. A checked cast evaluates its argument once and fails
through the ordinary failure context. For example, `Health[x] ?? 0` yields
zero for an out-of-range finite input.

Arithmetic on a bounded number yields the base numeric type. Use a cast
to re-establish bounds on a computed value. The compiler checks refined
scalar arguments at public and callable entries, and checks declared
scalar results of reviewed native functions as soon as they return.
Linked builds run root-reviewed native code. Both realms can call a [host-supplied library](host-interop.md#using-an-initialized-luau-library). Clients also have the reviewed engine catalog and `native net(Endpoint)` for scalar request forwarding.

The five base units are `studs`, `s`, `rad`, `px`, and `scale`. Unit
expressions accept products and quotients evaluated left to right, including
reciprocal units such as `number<1 / s>`. Addition,
subtraction, equality, and ordering require equal dimensions. Multiplication
adds exponents and division subtracts them. Complete cancellation produces
`number`. A contextual literal can initialize a measured value, as in
`let d: Distance = 3.5`. A scalar factor such as `2` in `d * 2` is
dimensionless. Public type aliases retain their normalized dimensions across
packages and callable signatures. Luau represents each quantity as a finite
number, so native interfaces specify units through their reviewed signatures.

### Failure contexts

```pristine
fn divide(a: int, b: int) -> int uses fails { div_floor[a, b] }
pub fn share(a: int, b: int) -> int {
    var count = 0
    if let q = divide[a, b] { count = q } else { count = -1 }
    count
}
```

`divide[1, 2]` succeeds with zero. `divide[1, 0]` selects the fallback. A boolean payload of `false` also selects the success arm. A plain boolean `if` introduces no failure context. A function declared `uses fails` propagates a failed bracket call to its caller. The Luau export for such a function returns a success boolean followed by its payload.

`div_floor[a, b]` and `mod[a, b]` use exact floor division and divisor-signed remainder on `int` inputs. Both fail on zero divisors. `floor[x]`, `round[x]` and `trunc[x]` convert a `number` to an `int` and fail outside the exact integer range. Rounding ties go away from zero.

`divide[a, b] ?? 0` evaluates its default only on failure. `option { divide[a, b] }` returns `Some(q)` on success and `None` on failure. An assertion or arithmetic overflow escapes all three handlers.

A stored option also supports failable extraction. For `x: Option<bool>`, `x[] ?? true` returns the payload of `Some(false)` and defaults to `true` for `None`. Extracting `Some(None)` succeeds with `None`.

Within a speculative initializer, the left side of `??`, an `option` block or a `uses fails` body, assignment requires a mutable local introduced within that context. Each nested handler starts a fresh context. The success and fallback branches run in the enclosing context. Copy a mutable divisor into a fresh `let` before using its nonzero guard for ordinary division.


CLI integer arguments accept decimal and `0x` hexadecimal. For `number` parameters use finite decimal input, optionally with an exponent. Exported Luau functions validate parameter types and ranges on entry.

