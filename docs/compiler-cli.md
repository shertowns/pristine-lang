# Pristine language and CLI guide

For a first standalone program using the release binary, see the [quickstart](../README.md#try-it). To follow the examples below from the repository root, build the CLI and put it on this shell’s path. Check a module, run one call, then run its inline assertions on the reference interpreter.

```sh
cargo build --locked -p pristine
export PATH="$PWD/target/debug:$PATH"
fixtures=crates/pristine/tests/fixtures
pristine check "$fixtures/debit.pr"
pristine run "$fixtures/debit.pr" debit 10 10
pristine test "$fixtures/debit.pr"
```

The call prints `0` for an exact-balance purchase. Both tests pass, including the case where the price exceeds the balance by one. To prove the rule across the declared input range, use the [debit fixture with contracts](../crates/pristine/tests/fixtures/contracts/debit.pr). With Z3 installed, this command reports `V0000` for the postcondition under the two preconditions.

```sh
pristine verify "$fixtures/contracts/debit.pr"
```

## Find a working example

| Task | Start here from the repository root |
| --- | --- |
| Check or build a Roblox place | Set `content=examples/content-contracts`. Run `pristine check "$content" --rojo "$content/content.project.json"` to check placement. Use `pristine build "$content" --rojo "$content/content.project.json" -o map.rbxlx` to write the linked place. [Rojo setup and realm bootstrap](#building-a-local-roblox-place) |
| Build server steering and client corrections together | The [dive steering example](../examples/dive-steering/README.md) traverses a pose trail, casts the hull against the world, and replies to one authenticated player. |
| Keep damage contributions in hit order | The [damage ledger](../examples/damage-ledger.pr) merges adjacent hits, consumes the oldest entries when an enemy heals, and handles overflow while computing a payout. Run `cargo test --locked --test damage_ledger` to exercise two Player instances with the same UserId. |
| Confirm a marketplace grant or recover a promo claim | Run `cargo test --locked --offline --test payments`. [Developer-product receipts](../examples/marketplace-receipts/README.md) · [Two-key promo recovery](../examples/promo-redemption/README.md) |
| Declare map content | See how `scene lobby`, `asset pin` and `config radius` provide typed accessors. Looking up the scene requires `reads` and returns an option. [Source](../examples/content-contracts/src/lib.pr) · [Manifest and placement details](../examples/content-contracts/README.md) |
| Update one durable key and review its schema | `pristine check examples/durable-purchase` validates the release baseline and migration fixtures. `pristine store-lock examples/durable-purchase` prints a candidate schema lock to stdout for review. [Durable purchase and release workflow](../examples/durable-purchase/README.md) |
| Send and serve a typed request | Start with the shared request schema and client send, then bind the server authorizer and commit or durable transition. [Typed transport](#shared-remote-requests) · [Server bindings](#serving-a-remote-in-a-checked-place) |
| Record optional gameplay analytics | The server game emits after a confirmed purchase, outside the retryable update. The adapter tests exercise retry and offline recording. [Optional package](../std/analytics/src/lib.pr) · [Runnable tests](../crates/pristine/tests/adapters.rs) |
| Receive task messages | `pristine run "$fixtures/tasks/receiver_loop.pr" cycle` prints `121`. Follow the receiver through its loop and cleanup. [Source](../crates/pristine/tests/fixtures/tasks/receiver_loop.pr) · [Channels and oneshots](#channels-and-oneshots) |
| Run a property with a reproducible seed | `pristine test "$fixtures/properties/pass.pr" --seed 42` runs an inline test and a property over generated values. [Property fixture](../crates/pristine/tests/fixtures/properties/pass.pr) |
| Inspect exported guarantees | `pristine guarantees "$fixtures/contracts/debit.pr"` lists the ordinary export's clauses as advisory. Use `guarantee-diff` to compare snapshots or projects. [Report fields and comparison commands](#public-guarantee-summaries-and-version-comparisons) |
| Check a Luau or roblox-ts binding for drift | `pristine host-abi "$fixtures/host_abi/hold.pr"` lists the module exports, field keys and runtime brands. [Snapshot workflow](#checking-the-public-luau-abi) |
| Export writable UI and particle defaults | Emit [defaults.pr](../examples/native-ui-defaults/defaults.pr) and run its Lune property check. [Mutable configs and native defaults](#exporting-mutable-luau-config-tables) |
| Migrate legacy binary-key inventories | Emit [migration.pr](../examples/legacy-inventory/migration.pr) or run `cargo test --locked --test legacy_inventory`. [Legacy inventory example](../examples/legacy-inventory/README.md) |
| Bind per-session ability callbacks | Run `cargo test --locked --test ability_context` to build and test session-scoped host closures. [AbilityContext example](../examples/ability-context/README.md) |
| Build a reactive native client HUD | Run `cargo test --locked --test ui` or build [examples/native-ui](../examples/native-ui/README.md) with `std/ui`, inline handlers, in-place `UIStroke` updates, and `mount_state`. [Native client UI](#native-client-ui) |
| Mount keyed UI or profile a function | Build the [keyed UI project](../examples/keyed-ui/src/lib.pr) with `pristine build examples/keyed-ui --rojo examples/keyed-ui/scores.project.json -o scores.rbxlx`. Run the [profiling example](../examples/profile/scoreboard.pr) with `pristine test examples/profile/scoreboard.pr`. |

## Module commands and runtimes

The reference interpreter runs source calls and tests locally. Lune runs emitted Luau. A Rojo build links modules and the realm bootstrap into a place for Roblox. The checkout's setup scripts pin [Lune 0.11.2](../tools/setup-lune.sh) for Luau execution and [luau-analyze 0.720](../tools/setup-luau-analyze.sh) for integration tests that check generated code.

| Command | Behavior |
| --- | --- |
| `resolve PROJECT [--offline]` | Resolve the path and git package graph rooted at the directory containing `pristine.toml`. Offline replay uses the existing lock and cached checkouts. |
| `check INPUT [--json]` | Parse and type-check the module and its tests. The first diagnostic goes to stderr with a stable code and a half-open UTF-8 byte span. Lines and columns start at one. |
| `emit INPUT [--copy-report] [-o OUTPUT] [--optimize 0\|1\|2]` | Write a typed Luau module to stdout or the specified path. Public source functions appear in the export table alongside any runtime hooks required by the module. |
| `run INPUT FUNCTION [ARG ...] [--backend reference\|lune]` | Invoke a named function with arguments parsed according to its declared parameter types. Print its result using source constructor names. |
| `test INPUT [--seed U64] [--backend reference\|lune]` | Run inline tests and properties. A failed assertion or integer overflow exits unsuccessfully. |

The default execution backend is `reference`. With `--backend lune`, both execution commands accept `--optimize 0`, `1` or `2` for testing. Ordinary emission omits optimization and native directives. A downloaded CLI uses `lune` on `PATH` unless you set `PRISTINE_LUNE` to an executable. A binary run from the checkout’s `target/debug` or `target/release` also looks for the pinned `tools/.bin/lune` before searching `PATH`.

Run `pristine test examples/profile/scoreboard.pr` on either backend to exercise a named MicroProfiler scope. A linked build calls Roblox's marker hooks when available. Standalone Luau modules expose `module["$profileCalls"](label)` and the ordered `module["$profileEvents"]` trace for host tests. Each event is a pair containing `"begin"` or `"end"` and the label. The Rust reference module exposes `profile_calls(label)` and `take_profile_events()`.

## Package projects

Pass a project directory to compile its `pristine.toml` and the `src/lib.pr` of each resolved package. Passing a single `.pr` file selects standalone compilation. A project import such as `use math::answer;` names a public declaration through the dependency alias in the importing package's manifest.

The placement fixture has a client root and a local dependency declared as `math = { path = "math" }`. The dependency's `answer()` returns `41`. The root's `start()` calls it and adds one. Try it without building a place.

```sh
project=crates/pristine/tests/fixtures/placement
pristine check "$project"
pristine run "$project" start
```

The call prints `42`. Project `test` runs each package's inline tests once. Project `emit` exposes the root's public functions. A quoted alias such as `use "math-utils"::debit;` permits dependency names containing a hyphen. [Root manifest](../crates/pristine/tests/fixtures/placement/pristine.toml) · [Dependency source](../crates/pristine/tests/fixtures/placement/math/src/lib.pr)

Path and Git dependencies are recorded in `pristine.lock`. An absolute local Git origin keeps its locked revision when the project moves. Relative origins move with the project. Offline resolution requires the matching lock and cached Git checkouts. For a relocated format-1 lock whose origin cannot be identified, migrate it from the original directory or pin the commit with `rev`.

## Source subset

A module contains `fn` or `pub fn` declarations and inline `test "name" { ... }` blocks. Function signatures accept scalars, local records and enums, and nested `Option<T>` and `Result<T, E>` types. Their final expression supplies the result. A function may call a later declaration. The checker rejects recursive calls.

Blocks support immutable `let` bindings, mutable `var` bindings, assignment, optional type annotations and `assert` statements. Semicolons after statements are optional. Both arms of an `if ... { ... } else { ... }` expression return the same type. A binding is visible after its initializer, in its block and nested blocks.

Use `for sample in report.samples { ... }` to visit an `Array<T>` in order. The loop evaluates its source once. At the Luau boundary, array parameters capture mutable native tables through all statically declared nested array levels. This also preserves a packed record when the host later mutates its original input. Rebinding the array in the body leaves the current traversal intact. `for i in range(first, end) { ... }` evaluates both exact integer bounds on entry, visits `first` through `end - 1`, and performs zero iterations when `first >= end`. Both forms support local accumulators, `break`, and `continue`. They add no suspension or authority of their own. The [array fixture](../crates/pristine/tests/fixtures/arrays/iteration.pr) shows nested loops and a consuming prefix.

In a plain array or range loop, a statement such as `if weight <= 0 { continue }` emits a native Luau jump. A weighted scan can skip zero weights and break at a threshold without creating a callback per item. Loops with exits inside a value-producing expression or across a resource cleanup callback retain guarded control flow.

The shared [random package](../std/random/src/lib.pr) exposes a versioned MINSTD stream. Create a stream with `seed_v1(seed)`, inspect its persisted word with `state_v1`, save a copy before speculative work, and pass the active stream by `inout` to `next_v1`, `unit_v1`, `index_v1`, `bool_v1`, `chance_v1`, `range_int_v1`, `range_number_v1`, `weighted_index_v1`, or `fork_v1` (or derive a keyed sub-stream purely with `derive_v1`). A persisted seed and version replay the same draws in the reference interpreter and Luau.

For a fresh gameplay seed, a package with the `entropy` capability can call `Engine.gameplaySeed() -> int uses io(entropy)`. A linked realm samples `Random.new():NextInteger(1, 2147483646)` on demand. This source is intended for non-cryptographic gameplay. Passing the chosen seed to `seed_v1` makes subsequent draws deterministic. In a reference-host test, `Module::queue_model_gameplay_seed` injects observations in FIFO order. An empty queue reports a missing host seed. [Roblox Random API](https://create.roblox.com/docs/reference/engine/datatypes/Random) · [Tested source and host setup](../crates/pristine/tests/gameplay_seed.rs)

```pristine
use random::seed_v1;
use random::next_v1;

pub fn draw() -> int uses io(entropy) {
    var stream = seed_v1(Engine.gameplaySeed())
    next_v1(inout stream)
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
Linked builds run root-reviewed native code. Both realms can call a [host-supplied library](#using-an-initialized-luau-library). Clients also have the reviewed engine catalog and `native net(Endpoint)` for scalar request forwarding.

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

## Shared remote requests

A shared crate declares the request and its limits. A client crate imports the remote, declares the `remotes` capability in its manifest, and sends a request from a function with the `io(remotes)` effect.

In the shared schema package, declare the wire fields in order.

```pristine
remote BuyItem {
    request: { item: u32, request_id: int }
    limits: { depth: 1, elements: 2, bytes: 12, rate: 5 per 10 s }
}

```

In the client package, declare the shared package as the `schema` dependency, then import the endpoint.

```pristine
use schema::BuyItem;
pub fn buy(item: u32, id: int) uses io(remotes) {
    BuyItem.send(BuyItem.Request { item, request_id: id })
}
```

For a linked place, install a `RemoteEvent` at `ReplicatedStorage.Remotes.BuyItem` and make it available before the first send. The generated client adapter resolves it on first use. For a standalone emitted client module, the trusted host calls `api["$remotes"].BuyItem.installSender(event)` before invoking game code. The adapter also supplies `sender(event)`, which returns a typed send function.

For a server root with the `remotes` capability, `api["$remotes"].BuyItem.receiver(event, clock, accept)` returns the event connection. Supply a monotonic clock in seconds. The adapter takes the player from the engine callback and calls `accept(player.UserId, request, player)` after rate admission and full validation. The third argument is the originating engine Player instance, so a reply can remain bound to that session after a reconnect. Each connection tracks a sliding window per user ID. An in-budget buffer with malformed contents consumes one admission. Oversized buffers, non-buffers and calls with extra arguments are dropped before admission. The host owns the connection and disconnects it when finished.

All roots can call `encode(request)` and `decode(buffer)` on the generated endpoint for local computation. Both raise an error on invalid input. The reference module provides `encode_remote`, `decode_remote` and `take_remote_frames` for deterministic hosts. The request layout uses declaration order, little-endian i32/u32, binary64 for finite numbers and exact integers, one byte for a boolean, and a u32 length before each UTF-8 string or dense array. The decoder enforces numeric refinements. The root record has depth one. Every record field and array slot consumes one element, including a slot containing another aggregate. String lengths count bytes. The decoder checks the complete frame before constructing records, arrays or strings.

### Targeted messages and owned subscriptions

A server sends to the original `Player` handle with `Correction.sendTo(player, request)`. `Trail.onServer(handle)` invokes a named `fn handle(player: Player, request: Trail.Request)` after validating the frame and admitting its sender. A client subscribes with `Correction.onClient(handle)` or a capturing `|request| { ... }`. Both return an affine `Connection` that can be explicitly disposed or transferred to a scope.

```pristine
// Client startup can retain the subscription on its app scope.
fn track(app: AppScope, latest: atom<Option<Correction.Request>>) uses writes, io(remotes) {
    let c = Correction.onClient(|r| { latest.set(Some(r)) })
    app.own(c)
}
```

Sending requires `io(remotes)`. Registering also requires `writes` and the handler's latent authority. The callback must be nonyielding. The receiving server can address two successive sessions of the same UserId independently. For standalone hosts, `api["$remotes"].Correction.installEvent(event)` supplies the simulated event. On the reference host, `deliver_remote` admits and dispatches a frame and `take_targeted_remote_frames` returns the endpoint, exact recipient instance, and frame.

Wire schemas also support `Option<T>`, `Result<T,E>`, declared enums, and maps keyed by `bool`, `string`, `int`, `i32` or `u32`. Options and results use a one-byte discriminant. Enums use a little-endian u32 variant index followed by the declared payload fields. Unit is a zero byte. Every selected payload field consumes one element. Maps carry a u32 count and charge two elements per entry. Keys must be in strictly ascending order (false before true, numeric order, or UTF-8 byte order). Both decoders reject unknown tags, duplicate or out-of-order keys, truncation, and exceeded budgets during preflight. Reordering an enum's variants changes its wire format.

The shared replication library tracks a generation and revision per owner stream. Register the client listener, start a generation with `restart(inout cursor)`, and send that generation in the refresh request. Inspect cursor state with `generation`, `revision`, and `is_waiting`, or request a same-generation refresh with `mark_stale(inout cursor)`. The server echoes the generation in the snapshot and every patch targeted to that requester. `snapshot` and `patch` return a decision. Apply data only when `should_apply` holds, request another snapshot when `needs_snapshot` holds, and ignore stale or duplicate packets when `is_ignored` holds. A packet from an earlier generation or a duplicate patch leaves the current state intact. The linked steering example uses the transport directly. [Cursor package](../std/replication/src/lib.pr) · [Client and restart schedule](../crates/pristine/tests/fixtures/remotes/replication-client.pr) · [Two-realm example](../examples/dive-steering)

### Serving a remote in a checked place

Import the shared endpoint before declaring its binding in the server root. For an atom, declare the `remotes` and `writes` capabilities.

```pristine
use schema::BuyItem;
serve BuyItem { state: open_shop, authorize: authorize, commit: commit }
```

The root calls `open_shop() -> atom<Shop>` once per state initializer and shares that atom across bindings naming it. The receiver calls `authorize(sender: int, req: BuyItem.Request, shop: Shop) -> Result<Purchase,Deny>` inside the transaction. An `Ok` passes its server-local nominal grant directly to `commit(p: Purchase, shop: inout Shop)`. Both callbacks must be private, pure, nonyielding source functions. Only the binding may invoke them. Source code may use the grant type within these two functions. Other signatures and expressions reject it, including through records, containers and function values. For example, a helper can compute affordability from a balance or calculate a price from the item. A helper taking the grant itself is rejected. The checker also recursively excludes the grant from the published state and denial. A successful commit publishes once and replies on the same event with `("Ok", true)`. Denial replies with `("Err", denial)`. A panic discards the draft. [Atom source fixture](../crates/pristine/tests/fixtures/serve/atom.pr)

An atom binding can carry `requires` and `ensures` clauses immediately after its closing brace. Clauses refer to `state` (the transaction draft), `sender` (the authenticated user ID), `req`, and, in postconditions, `result` and `old(state.field)`. The compiler builds a private transition from the bound callbacks and passes that function to the atom runtime. Preconditions describe the inputs covered by the proof. Other requests still reach the authorizer.

Run `pristine verify PROJECT` to prove the declared clauses. The purchase fixture covers success, the exact debit and inventory map updates, and insertion of the sender-scoped receipt. `pristine guarantees PROJECT` identifies the linked schema, callbacks, clause helpers and evidence. `guarantee-diff` compares that evidence across versions. A plain binding reports its transition as unestablished. Sender identity and the atom runtime’s rollback and publication behavior are trusted runtime guarantees.

For durable storage, declare `remotes`, `datastore`, and `yields`, configure the project’s `[store]` schema, and name its pure transition in the binding.

```pristine
use schema::BuyItem;
serve BuyItem { store: accounts, key: sender.user_id, transition: purchase }
```

Here `accounts` names the Roblox DataStore. The adapter formats the authenticated user ID as a decimal key and submits the update to the server app scope. The compiler checks that the schema selects `purchase` and that its second argument is the imported request type. Each store attempt runs the transition against that attempt’s decoded account. The transition implements receipt lookup, payload conflict detection, authorization and commit. The example records the outcome with the debit and inventory change. Only `Confirmed` sends `("Confirmed", outcome)` to the originating player session. A client can retry an ambiguous update with the same request ID. [Durable source fixture](../crates/pristine/tests/fixtures/serve/durable.pr)

Both `check PROJECT --rojo FILE` and `build PROJECT --rojo FILE -o PLACE.rbxlx` require one `RemoteEvent` named for each endpoint used by a serve binding or a source transport operation in the `ReplicatedStorage.Remotes` folder. The generated bootstrap owns and disconnects each listener. The client calls `BuyItem.send(request)`. Only the pinned server adapter receives the engine player and accesses the Store handle.

## Compiler tests

Run source tests with the same seed on both execution backends. These commands exercise one inline assertion block and one property over generated inputs.

```sh
pristine test "$fixtures/properties/pass.pr" --seed 42
pristine test "$fixtures/properties/pass.pr" --seed 42 --backend lune
```

Each invocation prints `2 tests passed`. The default seed is `1`. Each backend shrinks a failure by replacing one parameter or record field at a time and keeping the change only when it reproduces the same failure. The reported input is minimal among these single-field substitutions from the generated candidates. The printed replay command includes the seed. Emitted release modules omit the property runner.

Generators cover unit, booleans, strings, the numeric types (including units and refinements), and transparent records of supported values. Each numeric leaf includes admissible boundary values. The runner visits the candidates for each leaf and then tries 32 seeded combinations when there are leaves. A property body is pure. Collections, enums, resources and callables have no generator in 0.1.0. [Source fixture](../crates/pristine/tests/fixtures/properties/pass.pr) · [Generation and shrinking tests](../crates/pristine/tests/properties.rs)

To test the compiler itself, follow the [acceptance test commands](acceptance-tests.md). They list the external tools and include the opt-in backend tests.

## Building a local Roblox place

When a project runtime check reports a source location, the generated Luau identifies it by realm, root package name, dependency aliases, and source file. For example, `shared/save_inventory_rules/protocol/src/lib.pr:20:46 at byte 1091` identifies an expression in the root's `protocol` dependency. Lines and character columns start at one. UTF-8 byte offsets start at zero. Moving the same package graph to another checkout preserves these strings in both standalone project output and linked ModuleScripts. Compiler diagnostics on the build machine still identify the physical file.

`pristine check PROJECT --rojo FILE.project.json` compiles the package graph, runs Rojo locally, and checks the physical link. `pristine build PROJECT --rojo FILE.project.json -o PLACE.rbxlx` performs the same link and atomically publishes the resulting XML place. Both accept paths relative to the working directory. Install Rojo 7 on PATH or set `PRISTINE_ROJO` to its executable. The integration fixture uses Rojo 7.7 and the project's Lune runner.

For a development server place, add `--dev-blocked-wait-ms 250` to the build command. If a registered shutdown handler is still awaiting an app task after 250 milliseconds, the server warns once for that await. The warning identifies the handler and task, includes both stacks, and explains that root close is waiting for the handler. Inspect the task stack for the wake source, such as a lease watch. The timer only observes the wait. Ordinary builds omit the timer and warning code.

Run `cargo test --offline --test placement blocked_shutdown_wait_uses_development_clock` to exercise the generated place with a virtual clock. The fixture checks a fast wake, a healthy lease across the threshold, and the eventual ownership-loss wake followed by handler completion and root cleanup. It also runs the same waits in a production build.

Set `[crate].realm` to `server`, `client`, `shared`, or `plugin`. Omission defaults to `shared`. Every dependency must be shared or match its importer's realm, including plugin dependencies. A place build accepts a single realm root or a server and client root together. Each root has its own dependency graph and runtime.

To link both realms into one place, use `pristine build SERVER --client CLIENT --rojo layout.project.json -o game.rbxlx`. The matching `check` command omits the output flag. Mark the boot scripts `-- pristine:bootstrap server` and `-- pristine:bootstrap client`. Mark each package copy `-- pristine:module server/PACKAGE` or `-- pristine:module client/PACKAGE`, including a separate copy for each realm that imports a shared dependency. Same-named remotes in the two graphs must agree on the ordered wire fields, payload types, and limits. Both link against the same resolved place, and the destination is replaced after both pass. The [dive steering example](../examples/dive-steering/README.md) runs one server and two client sessions from that output.

For a single realm, use normal Rojo mapping to place a source file containing exactly `-- pristine:module PACKAGE_NAME` for each crate, and one containing exactly `-- pristine:bootstrap` for the startup script. An inline Rojo `$properties.Source` works too. Names refer to declared crate names. The linker replaces these markers in Rojo's resolved place. Each package gets a separate ModuleScript containing its checked functions, with direct dependency loads targeting the resolved service and child names. The bootstrap requires the root module. A graph with a [host-supplied library](#using-an-initialized-luau-library) starts when the game calls `$bindHost`. Other graphs start on first load. Each package installs its functions after its dependencies and calls its optional `fn init(app: AppScope)` once. The root then calls its existing optional `pub fn start()` with no arguments and discards the result. Both entries must be non-generic and cannot fail or await. An initializer takes its handle by value and returns unit. The root creates one realm coordinator and shares the task runtime with every dependency.

Trusted Luau adapters can require the generated root ModuleScript and read `module["$realm"]`. Its copyable `app` exposes `spawn(work)`, `detach(work)` and `own(dispose)`. Work follows the task ABI below. Rejection returns `{tag = "Err", work = work}` with the original captures. Pass a disposer closure to transfer a resource to the root. On the server, `realm.bindToClose(handler)` registers a yieldable callback and returns `{tag = "Ok"}`. Once shutdown begins, registration returns `{tag = "Err", handler = handler}`. The server bootstrap registers one native callback, waits for all handlers, closes the root, and reports task and cleanup failures. The client keeps its root for the realm lifetime and rejects shutdown registration.

The place target supports these source forms. The ordinary source checker verifies their types, effects and crate realm. Runtime execution of realm operations requires the linked place.

- Pass or copy an `AppScope` by value, including into a task or shutdown closure. `app.own(local_owner)` transfers a lexical scope or resource's cleanup to the root. Root cleanup cannot await. Only the bootstrap can drain the root.
- Submit work with an immediate exhaustive `match spawn(app) { ... } { Ok(finished) => { ... }, Err(work) => dispose(work) }`. `detach(app)` has the same admission contract. Submission requires `writes`. A successful arm may copy the completion into the shutdown closure. The rejection arm must dispose the returned work immediately.
- A server crate can call `game.bind_to_close(|| { ... })` with `writes`. The source result is `Result<(), ()>` with `Err` indicating that registration has sealed. The handler may yield or await. Its calls charge latent authority to the registering function and must fit the crate capability manifest.
- `finished.await()` produces an exhaustive match with `Done(value)`, `Cancelled`, and `Panicked(panic)`. A task returning a concrete, copyable `T` produces `Completion<T>`. A statement-only body produces `Completion<()>`. Resource owners, including owners nested in records or options, cannot be task results. Copies observe the same settled outcome on every await. Observing `Panicked` leaves the failure for the owner’s join or close. Helpers, including generic callable helpers, declare `uses awaits`. Calls from a spawned task are rejected. The panic payload is opaque in source.

An immediate app admission match in the endpoint's declaring block can move a receiver or a oneshot sender into the task. For example, `match detach(app) { run_sessions(rx) } { Ok(_) => (), Err(work) => dispose(work) }` transfers `rx` at work construction. Its separate copyable sender remains available to setup and callbacks. The task must consume the captured endpoint on its normal path. Rejection, cancellation before entry and panic all release any remaining captured handles through the same work disposer. Both submission forms enforce the same restrictions through a copied AppScope. Receivers of close-only payloads, mutable places and captured TaskScope owners are rejected. Dropping an unsent oneshot sender is synchronous regardless of its payload type. Sending a resource still requires its cleanup effects. The reference interpreter has no realm host. Realm operations require a linked place. Inline event handlers are supported in callback position.

For a local `TaskScope`, `let handle = tasks.spawner()` borrows the open owner long enough to obtain a copyable handle. A helper can take or return `Spawner`, or `Spawner<reads, writes>` for a scope with that cleanup bound. The bound travels with every copy and must match the helper signature. As with owned tasks, the checker charges submitted work and its cleanup at the submission site. Both the reference interpreter and emitted Luau accept an immediate admission match using `spawn(handle) { ... }` or `detach(handle) { ... }`. The successful arm receives a completion for the work body’s result. The `Err(work)` arm must call `dispose(work)` immediately. A handle remains usable after the owner leaves its block and returns rejected work once join or close starts.

A task can capture a copied spawner for a provably distinct local scope. Immutable direct copies retain the scope identity across owner moves. For helper parameters, returned handles and handles inside aggregates, the checker conservatively rejects a capture that could refer to the submission target. The check follows imported record and enum fields. Spawner submissions support the same endpoint moves as app submissions, including a oneshot sender or a receiver with synchronously disposable payloads. Scope owners and close-only receivers cannot be captured.

The supported module locations are folder hierarchies under ReplicatedFirst, ReplicatedStorage, ServerScriptService and ServerStorage. Server source must be in one of the latter two. A server bootstrap runs in ServerScriptService. A client bootstrap may be a LocalScript in ReplicatedFirst or a supported starter container (StarterGui, StarterPack, StarterPlayerScripts, StarterCharacterScripts), or a Script with Client RunContext in ReplicatedFirst or ReplicatedStorage. Sandboxed paths, ambiguous child names and unsupported ancestry produce build errors. The `build` command writes the linked scripts into its place artifact. [Custom placement fixture](../crates/pristine/tests/fixtures/placement/custom.project.json) · [Rojo project format](https://rojo.space/docs/v7/project-format/) · [Roblox script types and locations](https://create.roblox.com/docs/scripting/locations)

### Live sync into an existing Studio place

`pristine emit-tree` writes linked Luau directly into the script files mapped by your Rojo project. Keep the project's existing service mounts, `servePlaceIds`, and `$ignoreUnknownInstances` settings for Studio-authored content. The command uses Rojo locally to validate the mounted tree. A declared remote or scene path must be present in that tree for the linker to check it. Studio-only objects outside those contracts can stay in the open place.

1. Mount one dedicated `.lua` or `.luau` file per bootstrap and package copy. Either an explicit `$path` or a directory mount works. Put only the slot comment in each new file. For a server and client built together, a server boot file contains `-- pristine:bootstrap server` and its root module contains `-- pristine:module server/PACKAGE`. Use `client` for the other realm. Give each realm its own file for shared dependencies. For a single realm use `-- pristine:bootstrap` and `-- pristine:module PACKAGE`.
2. Run the two commands below from the game repository. Substitute your server and client Pristine package directories, or omit `--client CLIENT_PROJECT` for a single realm.

   ```sh
   pristine emit-tree SERVER_PROJECT --client CLIENT_PROJECT --rojo default.project.json
   rojo serve default.project.json
   ```

3. Connect the Rojo Studio plugin to that server in the already-open place. After editing Pristine, rerun `emit-tree` while Rojo serves. It skips unchanged files and preserves their timestamps. Restart the Studio play session to exercise newly required modules or a changed bootstrap.

Edit the `.pr` inputs. Generated Luau has a slot identifier and checksum. The next emission rejects hand edits to a generated file. To regenerate it deliberately, replace its contents with its original slot comment and rerun. Each target must map to a distinct physical source file. Inline `$properties.Source` markers work for place builds. Live sync needs file-backed slots with the file controlling `Source`.

The command resolves and checks both realms before writing, then asks Rojo to read back the generated sources. Each file replacement is atomic. Rojo can observe individual updates during a multi-file rebuild. If the process is interrupted, rerun the command before playtesting. The [file-backed client layout](../crates/pristine/tests/fixtures/placement/custom.project.json) shows how to mount the scripts. The [two-realm regression](../crates/pristine/tests/emit_tree.rs) runs the steering harness from the same files that Rojo serves.

### Using an initialized Luau library

A server or client game script can pass an existing library instance to a linked Pristine package. Its root `native-review.json` pins the package's Pristine interface and Luau adapters. Add a `host_library` entry to that package's review, naming the instance, its realm and the capability each native operation requires. For ProfileStore the entry is `{"name":"ProfileStore","realm":"server","capability":"datastore"}`. Every native function in that adapter must declare `io(datastore)`. A client UI adapter can instead declare the `writes` capability. The checker propagates the declared effects and authority to callers. [Complete server review](../examples/profile-store-interop/native-review.json)

Use `pristine build` or `pristine emit-tree` with the game's Rojo layout. When a realm contains an injected adapter, requiring the generated root returns a binder. The game script that already initializes its libraries calls it once. A successful bind runs dependency initializers, the root initializer and then `start`, and returns the ordinary exported functions.

```luau
local root = game:GetService("ServerStorage"):WaitForChild("Profiles")
local profiles = require(root)["$bindHost"]({ProfileStore = existingStore})
local session = profiles.open_profile("Player_42")
profiles.close_profile(session)
```

Supply a plain table with exactly the reviewed names. Each value may be a library table with methods and a metatable. The binder snapshots the name-to-object mapping and keeps each object's identity. Invalid inputs can be corrected before startup. Once initialization begins, the binder rejects further calls. A startup panic drains app-owned work and resources before propagating the failure.

The adapter receives the supplied object as the first argument of each native operation. Its module factory has no access to that object at load time. Application code calls typed functions. A callback parameter can accept a zero-argument, nonyielding Pristine function returning `bool` or unit. The native operation must cover its effects and latent authority. The acquisition bridge can pair a borrowed opaque handle with an affine resource delivered through a oneshot. The adapter supplies the resource's release operation and receives a cancellation predicate valid across a yielding library call. The ProfileStore example passes that predicate into `StartSessionAsync` and disconnects its listener on release or external session loss. [Checked interface](../examples/profile-store-interop/src/lib.pr) · [Reviewed adapter](../examples/profile-store-interop/adapter.luau)

The game owns library loading, version selection and the behavior of the supplied object. Pin the external package in the game's lockfile. Pristine checks the adapter interface and pins its implementation. `pristine guarantees` identifies this trust boundary. For UI migration, the game can supply a small table containing its existing reactive state and the library operations the adapter needs. [Linked Charm example](../crates/pristine/tests/fixtures/host_libraries/game.client.luau)

A reviewed server adapter can also acquire host closures for one session. The ability example snapshots two numeric callbacks behind a sealed handle, revokes both when the lease closes, and detects attempted yields during synchronous reentry. [AbilityContext integration](../examples/ability-context/README.md)

#### Returning one observation from a native call

Use a record result when several host reads belong to one nonyielding call.

```pristine
record Observation { hp: number, floor: number }
native fn observe() -> Observation uses writes;

pub fn margin() -> number uses writes {
    let sample = observe()
    sample.hp - sample.floor
}
```

In a linked adapter, return an ordinary Luau table such as `{ hp = 12.5, floor = 3 }`. Pristine calls the adapter once, reads the required source-named fields, and copies them into a frozen typed record before the caller resumes. Extra keys are ignored. A missing field, a metatable, or an invalid value such as an infinite `hp` raises `invalid native result`. The reviewed adapter is responsible for taking both readings without yielding. The example uses the injected library’s `writes` capability.

Result fields can be booleans, strings, bytes, finite numeric types, or nested plain records. The record schema must be nonrecursive. For standalone modules, declare `pub decoder decodeObservation: Observation;` and call it from the host with the sampled table. It returns a typed snapshot on success or `nil` for malformed data. [Linked observation test](../crates/pristine/tests/fixtures/adapters/observation.pr) · [Host decoder syntax](#decoding-ordinary-luau-data)

### Source-owned tasks

A function with an omitted return type returns unit. A local owner created by
`let tasks = TaskScope.new()` or `var tasks = TaskScope.new()` requires
`uses yields`. Submit work with `spawn(tasks) { ... }` and consume the owner
with `join(tasks)` or `close(tasks)` in its declaring block. Join waits for
completion. Close requests cancellation and waits for cleanup. An exceptional
exit closes each still-owned scope before propagating. Task bodies support
bound completions such as `let done = detach(tasks) { read_setting() }`, discarded completions, immutable task captures and immediate task-body
`defer { ... }` blocks. Task and cleanup calls use the enclosing function's
effect allowance, with `awaits` excluded.

`sleep(seconds)` takes a nonnegative, finite duration in seconds and requires
`yields`. The duration can be a `number` (including fractional seconds) or an
`int`. For a quarter-second sleep, write `sleep(0.25)`. Passing a `number<s>` to this API is a type error.
Zero seconds still suspends until a later scheduler turn. A negative duration panics with `R0002`. The reference scheduler advances its virtual clock
to the earliest deadline when its ready queue empties. Executable Lune and
linked place targets use the platform timer. A standalone module that calls
`sleep` uses `Tasks.host(enqueue, observe, timer)` with an optional observer. The timer receives the duration and a wake callback and returns a
synchronous disconnect function. Cancellation disconnects the timer and queues
one resumption for cleanup.

A structured group requires `uses yields`. For example, `let first = race { a() } { b() }` binds one result, and `let (x, y) = sync { a() } { b() }` binds both in source order. Two or more arms are supported. A value-position `sync` can also produce a copyable tuple. For an owned result, bind the owner in the group's declaring block and consume it there. Arms can return a local resource, scope, owned record, or optional token. A `branch { ... }` has a unit body and belongs to the enclosing function or task activation, including when started inside a conditional.

A group waits for every arm's cleanup. A race picks the earliest source arm completing in a tied scheduler step. The scheduler retains produced results until delivery and releases abandoned owners, including the selected winner if cleanup or cancellation prevents delivery. Joined arms may share scalar mutable bindings for reading or give one arm exclusive access. Background branches require immutable value captures or explicit ownership transfer. Compound mutable places and arbitrary affine result containers require further lowering.

A standalone generated Luau module containing scopes exports
`module["$setTaskHost"](Tasks.host(enqueue))`. The caller installs the host
before invoking a task-using export. Load the ABI in `crates/pristine/src/tasks.luau`
once per scheduler and share the host across modules. The enqueue function
must queue callbacks in FIFO order for a later turn, including callbacks
queued from inside a task. Call task-using exports from a yieldable coroutine.
Lune executable targets install a host with `@lune/task.defer`. A linked
Roblox place initializes one host in its root ModuleScript using `task.defer`
and passes it through the realm's module state.

The Rust reference backend schedules child entry and drain resumptions on one
FIFO queue across nested scopes and function calls. A nested block can submit
to an enclosing owner. A close skips children that have yet to enter. A child
already waiting at a join checks cancellation after the joined scope drains.
Task defers run in reverse registration order before the task releases its
still-open owners. Reference diagnostics expose the first panic after draining.
Luau also retains attached cleanup panics and tracebacks.

### Source resources and cleanup

Inside a block, `resource { deinit { ... } }` registers an anonymous synchronous
resource with that block's owners. Its destructor can read live local places
and call helpers within the enclosing read/write effect allowance. It cannot
yield, acquire resources, or escape the block. When registered directly in a
task body, it runs after task defers, in reverse order with the other owners.
The inout cleanup fixture uses this destructor on panic and a task-body
`defer` on cancellation. Named fieldless token destructors have no lexical
access to their constructor's caller.

Declare a fieldless token before its use. A synchronous finalizer may read or
write. An async finalizer carries its cleanup effects, including an implicit
`yields`. Its declared authority must cover the helpers it calls.

```pristine
resource Token { deinit { assert true } }
resource Lease { async close uses io(datastore) { assert true } }

fn finish(tasks: TaskScope<io(datastore)>) uses yields, io(datastore) {
    join(tasks)
}

fn run() uses yields, io(datastore) {
    let tasks = TaskScope<io(datastore)>.new()
    let fresh = Lease.new()
    let lease = move fresh
    tasks.own(lease)
    finish(tasks)
}
```

A named `resource` can store a `Completion<T>` for its destructor. Declare
each field before the destructor, followed by a comma. Pass the fields to
`.new(...)` in declaration order. The constructor evaluates each argument
once, and the destructor reads the captured value by its field name.

```pristine
resource ShutdownWait {
    finished: Completion<()>,
    async close uses awaits {
        assert match finished.await() { Done(_) => true, Cancelled => false, Panicked(_) => false }
    }
}
```

Inside a registered `game.bind_to_close` handler,
`let waiter = ShutdownWait.new(finished)` followed by `close(waiter)`
waits for the task outcome. Transferring `waiter` to `app.own` raises
`E0232` because root cleanup runs after the handlers settle. Constructing
this resource in a spawned task raises `E0222` because unwinding could
invoke the awaiting destructor.

A token moves through `let other = move owner`, `scope.own(owner)`, or a
direct call to a concrete, unit-returning helper with one by-value owner
parameter. Use `dispose` for a synchronous token or ordinary `Scope`, and
`close` for an async token. A TaskScope accepts either `join` or `close`.
The checker charges the cleanup bound on acquisition and on entry to the
receiving helper, including when a scope has zero tasks. A token retains its
destructor’s declared context guarantee. For example, a frame function cannot
acquire a token with a serial-only destructor because a panic may release it.
A plain TaskScope
allows `yields`. An ordinary Scope allows `reads, writes` and accepts
synchronous resources whose cleanup is valid in no_yield context. Both kinds
of scope release their resources in reverse
order of transfer. An unconsumed local, a second move, or a copy
is a compile error. Transfer the owner in its declaring block.

Finalizers run on panic, cancellation and `try` propagation. If cleanup
panics, later releases still run. Reference diagnostics retain later panics
in `attached`, available in JSON and through the Rust API. Generated Luau
retains the panic tree and traceback. `Module::resource_counts()` exposes
acquisitions and finalizer attempts by generated symbol in the reference
backend. A Luau host can observe the same events with the optional second
argument to `Tasks.host(enqueue, observe)`. It receives the symbol and
either `"acquired"` or `"released"`.

General resource fields, returning tokens from functions, and moving an
outer owner in alternative branches require further lowering. The checker
preserves ownership through nested types and rejects unsupported moves.
A synchronous finalizer rejects registration through a direct helper as
well as indirect calls whose registration behavior is unknown.

The resource fixture includes a Rojo place whose owner and cleanup helper
compile into separate ModuleScripts. Run its reference, strict Luau and
optimized split-module checks with `cargo test -p pristine --test resources`.

### Channels and oneshots

`let (tx, rx) = channel<T>()` creates a copyable sender and a single receiver.
`oneshot<T>()` creates a sender that must be sent or disposed exactly once.
Send, receive, finish, and abandonment require `writes`. A send runs
synchronously, including when a waiting reader wakes. A callback declared
`uses writes in no_yield` can send. A receive also requires `yields`, checks
cancellation, and shares its 64-ready-receive budget with the task's helper
calls and other receivers. A suspended receive takes its item after resumption.

A successful `tx.send(value)` returns `Ok(())`. A sealed receiver returns
`Err(value)` with ownership intact. `rx.finish()` consumes the receiver.
For a channel, bind its result and use `for item in drained { ... }` to consume
the counted queue in FIFO order. A oneshot finish or a receive returns
`Option<T>`, preserving the difference between abandonment and a sent `None`.

Direct helpers accept `Sender<T>`, `Receiver<T>`, `OneshotSender<T>`, and
`OneshotReceiver<T>`. The checker tracks consuming operations in the owner's
declaring block. For a leaf resource token or `Option<Token>`, match send and
receive results, consume the drained queue, and close or dispose every token.
The owner's cleanup effects apply to exceptional exits as well. A scope or
receiver nested in a payload is rejected. Copyable senders can cross callback and helper boundaries. Transfers of
arbitrary resource-bearing records still require further ownership support.

`let next = move rx` transfers an endpoint's cleanup obligation. Dropping
the old binding leaves the moved handle usable. A copied ordinary sender can
outlive its receiver and return a rejected payload. In the Luau task ABI,
`host.captureWork(handles, function(ctx, moved) ... end)` moves the listed
handles before submission and passes their replacement handles to the task.
The same `work.drop()` releases remaining captures on rejection, pre-entry
cancellation, or task exit. Receiver cleanup releases queued tokens. After a
receive or finish, the recipient owns the transferred payloads independently.

## Release integer check report

Run `pristine check-report FILE_OR_PROJECT` to list integer and binary64 arithmetic
checks emitted for a module. Add `--json` for an array of decisions. Each
row gives the function, source file, half-open byte span, operation, and
`retained` or `elided` status. An elided integer row includes the input and result
intervals and the spans of the entry type check, branch comparisons or checked
preconditions that justify the direct Luau operation. For example, in
`tests/fixtures/contracts/increment.pr` under the compiler crate, the true arm
of `x < 9007199254740991` admits a largest input of 9007199254740990 and
emits `(v_x + 1)`. The advisory-only increment retains its overflow check.

The analysis handles addition and subtraction of integer literals from a
by-value integer parameter with an emitted entry type guard. It follows
simple comparisons in either arm of an `if`. Verified entry preconditions
can contribute a bound when the function enforces them in release. An
advisory clause, cast, mutable place or alias supplies no evidence. Analysis
stops at intervening statements and does not carry branch facts through a
join. The reference interpreter continues to evaluate checked arithmetic.

Library users can call `Module::emit_with_check_report(target, optimize)` to
receive the generated source and its `Vec<release_checks::CheckSite>` in
one pass. In-memory compilation leaves the optional file path empty.

### Bounded binary64 arithmetic in Luau

The [easing example](../examples/easing.pr) includes two versions of linear interpolation. `lerp` accepts finite endpoints of either sign. Subtracting them can overflow. `lerpUI` checks endpoints in `[-16384, 16384]` and alpha in `[-2, 2]` at entry. Its difference is within `[-32768, 32768]`, and the scaled difference is within `[-65536, 65536]`. The emitter uses ordinary Luau subtraction, multiplication and addition for that function. Alpha can still overshoot. `smoothstep` accepts any finite input and obtains its tighter operand bounds from the body of `clamp01`.

The pass follows immutable scalar locals, comparison branches and direct calls to eligible pure scalar helpers. It takes entry bounds from emitted guards and computes inclusive binary64 endpoints for each operation in source order. Division requires a denominator interval entirely above or below zero. Unknown or overflowing operations keep their runtime checks. A successful runtime check itself establishes finiteness for the next operation. Mutable places, advisory clauses and native function declarations supply no bounds. The JSON report records `float_proof.left_range`, `right_range` and `result_range` for each binary64 check removed. The reference interpreter continues to check the arithmetic directly.

Use `pow[tail, 3.0] ?? 0.0` for a clamped cubic that should round like Luau's `math.pow`. Two multiplications can round differently. The checked power also accepts fractional exponents, for example `pow[level, 1.5]` when `level` is a `number`. Non-finite results take the failure path.

To time a million helper calls on the local Lune installation, run the commands below from the repository root. The [driver](../evaluation/easing/bench.luau) alternates stock Luau and generated code for six pairs and checks their accumulated results. The second run selects the bounded UI entry points. Frame timing requires measuring the calling game.

```sh
pristine check-report examples/easing.pr
pristine emit examples/easing.pr --optimize 2 -o target/easing.luau
tools/.bin/lune run evaluation/easing/bench.luau
tools/.bin/lune run evaluation/easing/bench.luau ../../target/easing bounded
```

### Binary64 contract verification

`pristine verify FILE --json` checks finite `number` inputs, measured numbers and interval aliases with Z3's IEEE-754 binary64 theory. Addition, subtraction, multiplication and division round to nearest with ties to even. Every reached arithmetic result must remain finite. Comparisons follow IEEE rules for signed zero. Direct interval constructors in `if let` and `??` select the success or fallback path using their inclusive representable endpoints.

A refutation includes the input model and the failing source span. The verifier decodes the solver's 64-bit input patterns and replays them in the reference interpreter. For example, the smallest positive subnormal, `5e-324`, multiplied by `0.5` rounds to zero. [Numeric fixtures](../crates/pristine/tests/fixtures/contracts/binary64)

Pure functions can accept plain records with scalar leaves and return records, nominal enum constructors and tuples. The verifier follows immutable bindings, record updates, projections and conditional returns. A computed number used in a refined constructor field must satisfy the field interval on every path reaching that constructor. An explicit interval cast in a failure context can instead take its fallback path. For finite operand intervals, the verifier can bound a binary64 product by its rounded corner products. A refutation must still replay in the reference interpreter. In the fighting example, full armor yields zero damage, and the diagnostic points to `Hit.Damage(taken)` with `f.hp` and `f.armor` in the input model. Returning `Hit.Blocked` for zero damage proves the control. [Fighting fixtures](../crates/pristine/tests/fixtures/contracts/aggregate)

Source `sin(x)` uses Rust's binary64 sine during replay and `math.sin` in emitted Luau. Its solver model is a deterministic function bounded by −1 and 1. If a candidate counterexample fails replay, the verifier excludes that input and abstract-output combination and tries up to two further models. A restricted search can produce a replayed refutation or an inconclusive outcome. For `sin(0.0) == 0.0`, it reports `unknown`. A package with `verify = true` rejects unknowns, timeouts and refutations. Signed native implementations remain a separate trust boundary and receive no numeric proof from their signature.

## Public guarantee summaries and version comparisons

`pristine guarantees FILE_OR_PROJECT` lists the root crate’s exported functions, their declared signatures, invocation effects, context, effective authority, preconditions and normal-return obligations. Use `--json` to save a versioned snapshot. The examples below work from the repository root.

```sh
versions=crates/pristine/tests/fixtures/contracts/versions
pristine guarantees "$versions/old" --json > old-public.json
pristine guarantee-diff old-public.json "$versions/new"
pristine guarantee-diff "$versions/old" "$versions/new" --json
```

Each side of `guarantee-diff OLD NEW` accepts a source file, project directory or saved `.json` snapshot. Project inputs use normal package resolution and compilation, including native review and mandatory verification. A successful comparison exits zero even when it reports an incompatibility. Consumers can inspect `compatibility` by function name. Invalid inputs and unknown snapshot formats fail the command.

Each clause carries its normalized source text, evidence and half-open byte span. Project files use logical paths through dependency aliases. For example, `ledger/src/lib.pr` identifies the package reached through the root’s `ledger` dependency. Positions appear in snapshots and are ignored by the diff. The JSON also includes resolved parameter and return types, including referenced record fields and refinement bounds. Checked-entry preconditions apply at function entry. Verified postconditions use the proof accepted during package compilation. A conditional proof names the callee and the exact clauses its wrapper checks on normal return from a direct verified call. Compiling that dependency as the root can therefore show advisory declarations for its ordinary export. An unverified declaration by itself supplies no execution evidence. The compiler currently emits no development-only assertion for ordinary advisory `requires` or `ensures` clauses.

Snapshots include the source definitions of helpers reached from public clauses, including through other helpers. Changing one of those definitions makes compatibility unestablished. Generic signatures also record whether the type argument must be a valid dense array element. Adding this restriction to a previously unconstrained parameter is incompatible because callers using `Option<T>` cease to compile. To compare two releases using these fields, generate each snapshot from its release sources with the updated compiler.

The summary also lists elided release integer checks with their entry, guard or checked-precondition premises. The separate `trusted_native` section names reviewed native bindings in the resolved graph and records each reviewed Luau module’s path and pinned SHA-256, together with a fingerprint of the linked native code. This inventory does not imply that each export calls every listed binding.

For changed linear `int` and `bool` clauses, the diff checks two implications using Z3. Every previously admitted input must satisfy the new preconditions. For those inputs, every typed normal return satisfying the new postconditions must satisfy the old ones. Arithmetic uses the language’s checked integer range and short-circuit evaluation. A reported witness is replayed against the clauses. A postcondition witness includes a hypothetical result permitted by the new contract. Termination and the actual result of a particular implementation are separate questions.

In the fixture, `restrict` rejects the formerly admitted input zero, `weaken` allows a return unequal to its input, and `equivalent` changes the integer lower bound from `result >= 0` to `result > -1`. The diff proves the last change compatible. Nonlinear products of variables, floating-point, mutable record contracts, opaque calls, changed callable interfaces, and solver timeouts can yield `unestablished`. A changed evidence source is reported even when the declaration is identical. The comparisons cover function contracts, not package-wide binary compatibility, native behavior, or Stage 4 publication counts.

### Proof-result cache

`pristine verify` and every command that compiles a package with `verify = true` reuse successful source-declaration proofs. Cached evidence assumes a trusted local build cache. By default the CLI uses `pristine/proofs` under an absolute `XDG_CACHE_HOME`, or under the user cache directory (`~/Library/Caches` on macOS, `~/.cache` on other Unix systems, `LOCALAPPDATA` on Windows). If no absolute user cache directory is available, verification runs cold. Set `PRISTINE_PROOF_CACHE` to a trusted local directory to isolate a run. An empty directory starts cold. Set it to `off` to bypass both reads and writes, or set `PRISTINE_PROOF_CACHE_TRACE=1` to print each lookup's hit or miss on stderr. Trace output shares stderr with failure diagnostics, including JSON diagnostics.

The key covers the target declaration, exact source bytes of packages processed so far, resolved package configuration and import paths, active checked-entry and checked-return boundaries, the compiler executable (including the verifier and embedded numeric/runtime model), and the Z3 executable, version and settings. `PRISTINE_Z3_TIMEOUT_MS` sets the positive per-query timeout in milliseconds (default 3000). Z3 also has a five-second process deadline. Changing either the timeout or compiler build selects a new key. Formatting and unrelated source edits can cause misses.

Only complete proved entries are reused. The compiler constructs diagnostics and conditional normal-return assumptions from the current module and still installs release checks. Cache I/O failures fall back to ordinary verification. Modules containing reviewed native implementations, named-predicate library queries, and effect checking run without proof-result reuse. For cold CI verification, run `PRISTINE_PROOF_CACHE=off pristine check PROJECT` on a verified package or `PRISTINE_PROOF_CACHE=off pristine verify INPUT` for declared contracts. Effect checks run afresh in both modes. Remote proof files remain deferred.

### Marketplace receipts and multi-key promos

A server store project can add `"marketplace_receipts": {"datastore":"wallets","request":"receipt"}` to its schema descriptor. The linked place installs the engine callback and returns a marketplace grant decision after confirming the product and purchase ID in the same update as the wallet. The project requires the `marketplace`, `datastore` and `yields` capabilities. [Checked receipt example](../examples/marketplace-receipts/README.md)

The promo example coordinates a limited-stock campaign key with a player key. A persisted reservation list lets a fresh server find incomplete grants and resume idempotently after an uncertain commit or a lost compensation reply. [Recovery protocol and schedules](../examples/promo-redemption/README.md)

### Client camera overrides

`Engine.cameraOverride(scope, priority, |dt| pose)` registers a render callback that returns a checked `CFrame`. The client function needs `reads` and `writes`. Its callback runs in the frame context and can read a published atom snapshot with `.get()`. The scope may be an ordinary `Scope` or the realm's `AppScope`.

The newest live override controls the camera. On each render, the adapter samples `Workspace.CurrentCamera`, saves that instance's original `CameraType` and `CFrame`, sets the mode to `Scriptable`, and applies the supplied pose. It restores a displaced camera and waits through frames where the current camera is absent. Disposal unbinds that session. Removing the active override resumes the preceding live pose or restores the saved camera state. Camera subject, zoom, avatar and input policy stay under game control. [Executable provider](../crates/pristine/tests/fixtures/spatial/camera.pr)

### Native camera subjects and authored client objects

A client package can import typed handles and operations from `std/client`. Add `client = { path = "../../std/client" }` under `[dependencies]`, adjust the path to your checkout, and declare the `reads` and `writes` capabilities.

```pristine
use client::BasePart;
use client::partSubject;
use client::followCameraSubject;

pub fn follow(hull: BasePart) -> Connection uses reads,writes {
    followCameraSubject(partSubject(hull))
}
pub fn stop(following: Connection) uses writes { dispose(following) }
```

The connection switches the current camera to Roblox's native `Custom` behavior and follows the hull. A camera replacement restores the displaced camera's saved subject and type, then captures the replacement's baseline. Disposing the last follow restores that baseline. A saved subject that has left the tree falls back to the local character's current Humanoid when available. Lexical scopes and the client app can own the connection.

In an existing LocalScript, pass a checked engine handle to the generated module. `pristine emit CLIENT_PROJECT -o Dive.luau` produces a standalone ModuleScript. A linked Rojo client uses the same source API.

```luau
local dive = require(script.Parent.Dive)
local hull = assert(dive["$clientHandle"]("BasePart", hullInstance))
local following = dive.follow(hull)
-- On exit:
dive.stop(following)
```

Each standalone module owns its handle registry. Import the raw instance through the module receiving it. In a linked client realm, packages share the registry. `child(node,name)` returns an optional unique, reviewed child, and `childPath`, `findGui`, `findButton`, `findTextLabel`, `findTextButton`, and `findPart` traverse multi-segment paths. Use `asPart`, `asHumanoid`, `asGui`, `asButton`, `asTextLabel`, or `asTextButton` for class checks.

Safe public Roblox properties on sealed client handles (`ClientNode`, `BasePart`, `Humanoid`, `Camera`, `GuiObject`, `GuiButton`, `TextLabel`, `TextButton`) are driven directly from the official Studio API dump catalog ([properties.txt](../crates/pristine/bindings/properties.txt)): read with `h.<Prop>` (`uses reads in no_yield`, e.g., `h.Health`, `h.MaxHealth`, `cam.FieldOfView`, `part.Material`, `label.Text`) and write writable properties with `h.set<Prop>(value)` (`uses writes in no_yield`, e.g., `h.setWalkSpeed(24.0)`, `cam.setFieldOfView(90.0)`, `part.setAnchored(true)`, `label.setText("Ready")`). The compiler rejects read-only, deprecated, hidden, and capability-restricted properties at compile time, and the runtime verifies handle brand, `Workspace` / local `PlayerGui` ancestry, finite numbers, valid UTF-8, and datatype/enum conversions. Authored GUI operations check that the target still belongs to the local PlayerGui. `onChildrenChanged`, `onCameraChanged`, `onActivated`, `onMouseEnter`, `onMouseLeave`, `onMouseButton1Down`, `onMouseButton1Up`, `onInputBegan`, and `onInputEnded` return disposable connections. Input callbacks receive the input type name, key code name and processed flag.

The compiler checks every `native client fn` against its built-in catalog and executes the embedded implementation in Roblox client Luau. Project authors can add ordinary Pristine wrappers. Extending the set of native events or lifecycle functions requires a compiler change, while online compiler builds automatically refresh the enum and property catalogs from the newest official Studio API dump ([build.rs](../crates/pristine/build.rs)). [Client catalog](../std/client/src/lib.pr) · [Cross-package example](../crates/pristine/tests/fixtures/client_adapter/consumer.pr) · [Roblox camera reference](https://create.roblox.com/docs/reference/engine/classes/Camera#CameraSubject)

### Native client UI

Client packages can build styled, reactive Roblox interfaces directly with `std/ui`, without a third-party UI framework or raw `Instance` access. `std/ui` is pure (`capabilities = []`) and provides widget constructors (`box`, `row`, `column`, `scroll`, `text`, `button`, `spacer`), pure layout/color/font helpers (`rgb`, `udim`, `udim2`, `px`, `fill`, `radius`, `anchor`, `center`, `font`), and `rim` for named inner `UIStroke` borders.

```pristine
use ui::builder;
use ui::button;
use ui::px;
use ui::radius;
use ui::rgb;
use ui::rim;

record BtnState { hovered: bool, pressed: bool, clicks: int }

fn render(state: atom<BtnState>, s: BtnState) -> UiView in no_yield authority(reads, writes) {
    let transparency = if s.pressed { 0.52 } else { if s.hovered { 0.0 } else { 0.35 } }
    rim(
        button("Tap")
            .name("ActionButton")
            .size(px(120, 36))
            .background(rgb(52, 92, 180), 0.1)
            .corner(radius(8))
            .text_color(rgb(255, 255, 255))
            .on_hover(|over| { state.update(|c| BtnState { hovered: over, pressed: c.pressed, clicks: c.clicks }) })
            .on_press(|down| { state.update(|c| BtnState { hovered: c.hovered, pressed: down, clicks: c.clicks }) })
            .on_click(|| { state.update(|c| BtnState { hovered: c.hovered, pressed: c.pressed, clicks: c.clicks + 1 }) }),
        "RimStroke",
        rgb(255, 255, 255),
        if s.pressed { 1.5 } else { 2.0 },
        transparency
    )
}

pub fn mount_button(state: atom<BtnState>) -> Connection uses reads, writes {
    let surface = builder().surface_named("Controls").display_order(10).reset_on_spawn(false)
    surface.mount_state(state, |s| render(state, s))
}
```

Views support layout and appearance chaining (`name`, `child`, `keyed_rows`, `padding`, `padding_xy`, `padding_edges`, `gap`, `size`, `position`, `anchor`, `visible`, `z_index`, `clips`, `background`, `corner`, `stroke`, `stroke_name`, `text_color`, `text_size`, `font`, `text_align`, `text_wrapped`, `text_transparency`) and non-yielding event handlers (`on_input`, `on_click`, `on_hover`, `on_press`) using either named functions or inline closures (`|| { ... }` and `|flag| { ... }`) that capture immutable bindings such as `atom<T>` handles.

A `UiSurface` owns the live `ScreenGui` mount and supports manual updates (`surface.mount()` + `surface.update(view)`) or synchronous atom-driven reconciliation (`surface.mount_state(atom, |snapshot| view)`), plus `display_order`, `reset_on_spawn`, and `is_mounted`. Reconciliation preserves node identity across updates, updates `UIStroke` properties in place without recreating instances, disconnects removed handlers automatically, and releases every instance, signal connection, and atom watcher when the returned affine `Connection` is disposed. [Standard UI library](../std/ui/src/lib.pr) · [Interactive native HUD example](../examples/native-ui/README.md) · [Keyed scoreboard example](../examples/keyed-ui/README.md) · [UI integration tests](../crates/pristine/tests/ui.rs)

### Checking the public Luau ABI

`pristine host-abi FILE_OR_PROJECT` prints a versioned JSON description of the root module’s authored public functions, constants, configs, factories and decoders. Use it when maintaining a Luau wrapper or a roblox-ts declaration. For example, compare the first manifest with the wrapper, check it into your project, and run the second command in CI.

```sh
module=crates/pristine/tests/fixtures/host_abi/hold.pr
pristine host-abi "$module" > hold.abi.json
pristine host-abi "$module" --check hold.abi.json
```

`--check` exits zero on a match. It exits nonzero and names the changed exports or definitions on drift, including additions. Whitespace and JSON object-key order are ignored. Project type names use the realm, root package and dependency route. Standalone files use their basename. Moving a checkout preserves its manifest.

Look up a name in `exports`, then follow each `ref` into `definitions`. For `held(hold: Hold) -> Array<Find>`, the row definition is at `definitions[exports.held.result.item.ref]`. Each field gives its Pristine `name`, actual Luau `key` and `type`. The definition’s suffix identifies which boundary produced it.

| Boundary | What the host sees |
| --- | --- |
| Ordinary function | A checked `Find` row has frozen fields such as `f_asset` and a runtime brand. An ordinary array result is dense and one-based. Its producer may return a frozen snapshot or an unfrozen table. A read-only array type works for consumers of either. |
| Mutable factory | Each call creates fresh, writable tables with keys such as `asset`. An absent optional field is omitted. Supported Roblox datatypes materialize as native values, preserving shared leaf identity within a single call. |
| Module config | The host reads a writable value directly by name. Its layout and per-materialization native leaf identity follow factory rules. The manifest records `kind: "config"` and `initialization: "module"`. |
| Decoder | The parameter describes the accepted raw shape, with source field names. Invalid input returns `nil`. Successful record and collection results are checked snapshots. |
| Record constant | The exported value is a frozen table with source field names. The manifest tracks its type and layout. |

`brand: "module-instance"` requires the relevant runtime registry. Loading a standalone module twice creates separate registries. A JSON definition identifies a type for tooling and cannot manufacture a branded value. For a linked root that expects injected libraries, `binding` names the required inputs to `$bindHost`. The `exports` inventory covers authored names. The runtime supplies its own reserved `$` helpers.

A function with `returns: "failure-pair"` returns two Luau values, `true, payload` on success or `false, nil` on ordinary failure. An optional result instead uses `nil` for `None`. Nested options can wrap the payload to distinguish `Some(None)` from `None`.

The comparison reads compiler manifests. A handwritten `.d.ts` still needs its initial review, and edits made solely in TypeScript require a TypeScript-side check. A declaration generator can consume the same JSON. [Executable boundary fixture](../crates/pristine/tests/fixtures/host_abi/hold.pr) · [Luau consumer](../crates/pristine/tests/fixtures/host_abi/driver.luau)

### Exporting mutable Luau config tables

`pub config ENGINE_CONFIG = defaults;` runs the producer once when the module constructs its host API. Two scripts requiring the same ModuleScript in the same realm see the same catalog, including edits made by either script. A separately loaded module or realm gets its own catalog. A linked root with injected libraries constructs its API during `$bindHost`.

```pristine
record EngineDefinition { steeringSpeed: number }
record Engines { unequipped: EngineDefinition, assets: Map<string,EngineDefinition> }

fn defaults() -> Engines {
    Engines { unequipped: EngineDefinition { steeringSpeed: 40.0 }, assets: Map() }
}
pub factory newEngineConfig = defaults;
pub config ENGINE_CONFIG = defaults;
```

```luau
local config = require(engineModule).ENGINE_CONFIG
config.assets.TestEngine = {steeringSpeed = 65}
assert(require(engineModule).ENGINE_CONFIG.assets.TestEngine.steeringSpeed == 65)
assert(require(engineModule).newEngineConfig().assets.TestEngine == nil)
config.assets.TestEngine = nil
```

Records use their source field names. Arrays use one-based indices. Maps support string, byte-string, integer and boolean keys. These shapes may nest and must be nonrecursive. Numeric, string and boolean leaves retain their values. `Vector3`, `CFrame` and `Color3` leaves become native datatypes. For example, a producer can set `fallbackSize: Engine.vector(4, 1, 1)` and `fallbackColor: Engine.rgb(112, 128, 121)`. Standalone Lune hosts supply the corresponding constructors in the module environment. [Geometry and color conversions](../crates/pristine/bindings/README.md#converting-geometry-in-a-luau-host)

Both declarations take a pure nongeneric local source function with no parameters. Pristine callers read authored defaults through that function. Only host callers can access the shared writable export. Each call to the optional factory creates fresh tables throughout the result. Public record constants export frozen defaults. Within a single materialization of a factory or module config, reusing the same constructed native value (such as `let c = Engine.rgb(1, 2, 3)` across multiple fields, nested records, optional fields, arrays or maps) converts it once so host `rawequal` and raw table keys match. Separately constructed equal values and separate factory calls produce independent native values, while every record, array and map table stays fresh. [Two-consumer example](../crates/pristine/tests/fixtures/host_config/driver.luau) · [Native leaf identity tests](../crates/pristine/tests/factory_identity.rs)

Factories can also supply native Roblox property values for UI and particles.

| Pristine expression | Luau factory result |
|---|---|
| `Engine.vector2(0.17, 0.11)` | A `Vector2` suitable for `GuiObject.AnchorPoint` |
| `Engine.udim(0.5, 0)`, `Engine.udim2(1, -8, 0, 24)` | A `UDim` for `UICorner.CornerRadius` and a `UDim2` for `GuiObject.Size` |
| `Enum.EasingStyle.Quad`, `Enum.EasingDirection.Out`, `[Enum.KeyCode.W]` | Native enum items of the declared families, including items inside arrays |
| `Enum.Material.ForceField`, `Enum.Material.Neon`, `Enum.Material.SmoothPlastic` | Native `Material` items for `BasePart.Material` |
| `Enum.HighlightDepthMode.Occluded` | A `HighlightDepthMode` item for `Highlight.DepthMode` |
| `Enum.TextXAlignment.Center`, `Enum.TextXAlignment.Left` | Native `TextXAlignment` items for `TextLabel.TextXAlignment` |
| `Enum.ApplyStrokeMode.Border`, `Enum.BorderStrokePosition.Inner` | Native `ApplyStrokeMode` and `BorderStrokePosition` items for `UIStroke` properties |
| `Engine.font(family, Enum.FontWeight.Bold, Enum.FontStyle.Italic)` | A `Font` for `TextLabel.FontFace`, with the supplied family URI, weight, and style |
| `Engine.numberKeypoint(time, value, envelope)`, `Engine.numberSequence(points)` | A `NumberSequenceKeypoint` or a `NumberSequence` suitable for `ParticleEmitter.Size` |

Dimension offsets are signed 32-bit integers. Vector2 components and dimension scales must fit the finite binary32 range. Each of the ten enum families in the table has its own checked type. The [pinned item catalog](../crates/pristine/bindings/enum_items.txt) lists all accepted spellings. Particle curves accept 2–20 keypoints with nondecreasing times, finite values, and nonnegative envelopes. After binary32 rounding the endpoint times must be exactly zero and one.

Run the [factory fixture](../examples/native-ui-defaults/defaults.pr) and its [property-assignment smoke test](../examples/native-ui-defaults/smoke.luau) from the repository root.

```sh
cargo run --locked -p pristine -- emit examples/native-ui-defaults/defaults.pr -o /tmp/ui-defaults.luau
tools/.bin/lune run examples/native-ui-defaults/smoke.luau /tmp/ui-defaults.luau
```

A record field of type `Option<T>` lets a writable row omit a key. For example, one schedule can contain both coin days and token days.

```pristine
record Reward { kind: string, coins: Option<int>, tokens: Option<int> }
fn rewardDays() -> Array<Reward> {
    [
        Reward { kind: "coins", coins: Some(5), tokens: None },
        Reward { kind: "tokens", coins: None, tokens: Some(1) }
    ]
}
pub factory newSchedule = rewardDays;
```

`api.newSchedule()` returns `{{kind="coins", coins=5}, {kind="tokens", tokens=1}}`. Each call creates a fresh array and fresh rows. `None` omits the field, and `Some(value)` materializes its payload, including `false`, zero, and mutable copies of nested tables. The producer chooses which fields go with each `kind`. Optional fields accept one option layer around any supported required field type. Factory roots, array elements, and map values must have a required type.

### Decoding ordinary Luau data

Declare a public host decoder in the root module to import saved data or other ordinary Luau values. The exported function returns a typed snapshot on success and `nil` for malformed input.

```pristine
record DailyRewards { claimedCount: int, lastClaimDay: int }
pub decoder decodeDaily: DailyRewards;
pub decoder decodeNames: Array<string>;
pub decoder decodeInventory: Map<string,int>;
pub const MAX_TREASURE_STACKS: int = 2000
pub decoder decodeLegacyCounts: Map<bytes,int> max_entries MAX_TREASURE_STACKS;
pub fn count(d: DailyRewards) -> int { d.claimedCount }
```

In Luau, `api.count(assert(api.decodeDaily({claimedCount=1, lastClaimDay=20000})))` returns `1`. Record decoding reads required fields by their source names and ignores extra fields. Arrays require exactly the integer keys from 1 through their length. Records, arrays and dictionaries accept ordinary tables without metatables. The decoder copies nested data before freezing it. Decoder schemas must be nonrecursive. Supported leaf types are booleans, UTF-8 strings, byte strings, finite numbers, checked numeric refinements, measured numbers, and exact integers. Application rules such as a seven-day claim limit belong in Pristine, after decoding. [Reward example and rejection cases](../crates/pristine/tests/fixtures/decoders/daily.luau)

Each dictionary accepts up to 2000 entries by default. A top-level map can set its inclusive limit with a decimal literal or an `int`, `i32`, or `u32` constant in the range `0..=4294967295`. A limit of zero accepts only an empty dictionary. To share the cap across packages, export the constant from its defining package, import it with `use config::MAX_TREASURE_STACKS;`, and use the imported name after `max_entries`. The compiler embeds its value in the decoder. Nested maps each use the default limit. The decoder checks the key set and count before copying values. A malformed key or value rejects the whole dictionary.

Use `Map<string,T>` for UTF-8 keys and `Map<bytes,T>` for arbitrary Luau string keys, including legacy identifiers containing invalid UTF-8. Both preserve embedded NULs and compare keys by their exact bytes. For example, `api.decodeInventory({Pearl=3})` returns a frozen Pristine map that can be passed directly to a function expecting `Map<string,int>`.
