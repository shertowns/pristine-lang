# Running the pure compiler

From the repository root, build the CLI and check the sample debit module. Install the pinned Lune runtime for the Luau commands.

```sh
cargo build --locked -p pristine
tools/setup-lune.sh
sample=crates/pristine/tests/fixtures/debit.pr
target/debug/pristine check "$sample"
target/debug/pristine run "$sample" debit 10 10
target/debug/pristine test "$sample" --backend lune
target/debug/pristine emit "$sample" -o debit.luau
```

The example call prints `0`. The two inline assertions cover exact balance and a price one unit over. The emitted module exports `debit` and omits the inline tests. Its public functions expect inputs of the declared source types.

| Command | Behavior |
| --- | --- |
| `resolve PROJECT [--offline]` | Resolve the path and git package graph rooted at the directory containing `pristine.toml`. Offline replay uses the existing lock and cached checkouts. |
| `check INPUT [--json]` | Parse and type-check the module and its tests. The first diagnostic goes to stderr with a stable code and a half-open UTF-8 byte span. Lines and columns start at one. |
| `emit INPUT [--copy-report] [-o OUTPUT] [--optimize 0\|1\|2]` | Write a typed Luau module to stdout or the specified path. Only public functions appear in the export table. |
| `run INPUT FUNCTION [ARG ...] [--backend reference\|lune]` | Invoke a named function with arguments parsed according to its declared parameter types. Print its result using source constructor names. |
| `test INPUT [--backend reference\|lune]` | Run the inline tests. A failed assertion or integer overflow exits unsuccessfully. |

The default execution backend is `reference`. With `--backend lune`, both execution commands accept `--optimize 0`, `1` or `2` for testing. Ordinary emission omits optimization and native directives. The CLI uses `PRISTINE_LUNE` when set, then the checkout's `tools/.bin/lune`, then `lune` on PATH.

## Package projects

An absolute local Git origin keeps its locked revision when the project moves. Relative origins move with the project. The resolver upgrades format-1 locks in place, including offline when the lock matches the cached graph. If you already moved a format-1 lock and the resolver cannot identify its absolute origin, migrate it from the original directory or pin the intended commit with `rev`.

Pass the project directory as `INPUT` to resolve its `pristine.toml` and compile `src/lib.pr` from every package in the graph. Passing a source file selects standalone compilation. For example, a project can declare a local package under the alias `math`:

```toml
[crate]
name = "shop"
version = "0.1.0"

[dependencies]
math = { path = "../arithmetic" }
```

With `pub fn debit(balance: int, price: int) -> int` defined in the dependency's `src/lib.pr`, the root's `src/lib.pr` can contain:

```pristine
use math::debit;
pub fn checkout(balance: int) -> int { debit(balance, 2) }
```

Run `pristine run . checkout 5` from the project directory to print `3`. Each import binds one public function under its declared name. Its alias comes from the importing package's own manifest. Quote aliases that are not source identifiers, as in `use "math-utils"::debit;`. Dependencies may import their own dependencies. Function and import names must be distinct within each module.

Project `check` checks all resolved source modules and their inline tests. Project `test` runs each module's tests once. Project `emit` writes one standalone pure Luau module whose exports are the root's public functions. Project `run` accepts those same entry points.

## Source subset

A module contains `fn` or `pub fn` declarations and inline `test "name" { ... }` blocks. Function signatures accept scalars, local records and enums, and nested `Option<T>` and `Result<T, E>` types. Their final expression supplies the result. A function may call a later declaration. Recursive calls require future termination-checking support.

Blocks support immutable `let` bindings, mutable `var` bindings, assignment, optional type annotations and `assert` statements. Semicolons after statements are optional. Both arms of an `if ... { ... } else { ... }` expression return the same type. A binding is visible after its initializer, in its block and nested blocks.

Boolean operators include `!`, short-circuit `&&` and `||`. Parentheses group expressions and `//` starts a line comment.

A `string` is a sequence of Unicode scalar values encoded as UTF-8. Both backends preserve the exact text, including NUL. Equality (`==` and `!=`) compares the bytes without Unicode normalization. Exported Luau functions validate incoming `string` values as UTF-8 to match the reference interpreter’s Rust `String`.

Write literals in double quotes. Use `\"`, `\\`, `\n`, `\r`, `\t` and `\0` for a quote, backslash, newline, carriage return, tab and NUL. Other Unicode characters can appear directly. Pass a literal as one shell argument, for example `pristine run strings.pr echo '"雪\nline"'`. The CLI prints the decoded text followed by a newline. String terms in verified contracts currently yield `Unknown`.

### Effects on named functions

An omitted `uses` clause declares pure invocation. A call to a function declared `uses reads, io(datastore)` requires both effects in the caller, including through generic instantiation and package imports. A handled bracket call consumes the callee's `fails` effect. Contracts are checked as pure expressions.

Use `in no_yield` or `in frame` after the effects to publish a stronger context guarantee. An ordinary effectful signature defaults to `serial`. Pure signatures and signatures with only `fails` default to `frame`. Both restricted contexts exclude `yields` and `awaits`. A frame function can call other frame functions. The current source subset rejects recursion and has no loop syntax.

Set `capabilities = ["reads", "datastore"]` under `[crate]` to bound the authority of each function and inline test. Imported calls charge the callee's transitive authority. For example, a pure wrapper that handles a failable call still requires the manifest capability `fails` when invoked. Importing the wrapper alone incurs no charge. An omitted capability list permits `fails` for compatibility with existing projects. Standalone source files have no manifest bound.

These declarations currently describe named source functions. An `io` annotation does not bind a native service. Callable values, event registration and trait dispatch remain Stage 2 work.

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

Stage 1 keys include `string`, `int`, `u32`, `i32`, `bool`, payload-free enums, and tuples or records of key components. Tuple types and literals use parentheses and at least two comma-separated components. Projections start at zero (`k.0`, `k.1`). Lookup follows tuple order and record declaration order. Record and enum types retain their nominal identity. The Luau backend copies the nested tables along the updated key path and shares untouched branches.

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

Unary minus follows the operand type. Each literal must fit its inferred type before arithmetic starts. Two typed operands must agree for arithmetic, equality and ordering. Calls and returns also require matching types. For example, an `int` binding cannot be passed to a `number` parameter, while the literal `2` can.

A divisor must be a nonzero literal or an immutable binding guarded by a comparison with zero, as in `ratio`. The checker also follows the opposite branch of `b == 0` and short-circuit conditions such as `b != 0 && a / b > 1`. An unguarded divisor is a compile error (`E0207`). Runtime division checks the denominator and the finiteness of the quotient.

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

## Compiler tests

```sh
cargo test --locked -p pristine
cargo test --locked -p pristine -- --ignored
```

Install the pinned Lune runtime before running the full suite. The default tests run the numeric and seeded differential suites. The second command adds CLI, package and export tests, including 86 scalar programs on seven input pairs at each optimization level. For CLI tests on a machine without Lune, run `cargo test --locked -p pristine --test cli`. The [debit evaluation](../evaluation/debit/README.md) has a separate behavioral oracle.
