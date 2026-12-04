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
| `emit INPUT [-o OUTPUT] [--optimize 0\|1\|2]` | Write a typed Luau module to stdout or the specified path. Only public functions appear in the export table. |
| `run INPUT FUNCTION [ARG ...] [--backend reference\|lune]` | Invoke a named function with arguments parsed according to its declared parameter types. Print its scalar result. |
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

A module contains `fn` or `pub fn` declarations and inline `test "name" { ... }` blocks. Functions declare each parameter and their return type as `int`, `number`, `i32`, `u32` or `bool`. Their final expression supplies the result. A function may call a later declaration. Recursive calls require future termination-checking support.

Blocks support immutable `let` bindings, optional type annotations and `assert` statements. Semicolons after statements are optional. Both arms of an `if ... { ... } else { ... }` expression return the same type. A binding is visible after its initializer, in its block and nested blocks.

Boolean operators include `!`, short-circuit `&&` and `||`. Parentheses group expressions and `//` starts a line comment.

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

A divisor must be a nonzero literal or an immutable binding guarded by a comparison with zero, as in `ratio`. The checker also follows the opposite branch of `b == 0` and short-circuit conditions such as `b != 0 && a / b > 1`. An unguarded divisor is a compile error (`E0207`). Runtime division checks the denominator and the finiteness of the quotient. Bracketed failable operations, including `div_floor[a, b]`, `mod[a, b]` and checked conversions, are outside this source subset.

CLI integer arguments accept decimal and `0x` hexadecimal. For `number` parameters use finite decimal input, optionally with an exponent. Exported Luau functions validate parameter types and ranges on entry.

## Compiler tests

```sh
cargo test --locked -p pristine
cargo test --locked -p pristine -- --ignored
```

Install the pinned Lune runtime before running the full suite. The default tests run the numeric and seeded differential suites. The second command adds CLI, package and export tests, including 86 scalar programs on seven input pairs at each optimization level. For CLI tests on a machine without Lune, run `cargo test --locked -p pristine --test cli`. The [debit evaluation](../evaluation/debit/README.md) has a separate behavioral oracle.
