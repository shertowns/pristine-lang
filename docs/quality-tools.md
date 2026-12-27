# Linting and fuzzing Pristine

Build the CLI from this checkout with `cargo build --locked --release -p pristine`. The commands below assume `target/release` is on your path. Linting and reference properties work without Lune. Install Lune to compare the generated Luau.

Both tools respect existing Git pins and leave `pristine.lock` untouched. Local and bundled dependencies need no package cache. Git dependencies may populate the usual checkout cache. Use `pristine resolve PROJECT` to record a new dependency graph.

## Inspect code size and complexity

```sh
pristine lint examples/daily-rewards
pristine lint examples/expense-report --include-tests --metrics-only --json=v1
pristine lint examples/daily-rewards --max-cc 8 --max-loc 40
```

The third command deliberately fails. The reward proposal has a cyclomatic complexity of 10. Run `pristine lint PATH --metrics-only` for an inventory before choosing limits for an existing project.

The compiler checks the file or project first. Measurements cover the root source and its declared submodules. Dependency packages, unlinked files and synthesized accessors are excluded. Generic functions appear once under their source names, even if they have no callers.

| Code | Option | Default | Measured quantity |
| --- | --- | ---: | --- |
| `L0001` | `--max-file-loc` | 500 | Lines of code in one source file |
| `L0002` | `--max-loc` | 60 | Lines of code from the start of the declaration through the body |
| `L0003` | `--max-cc` | 10 | Cyclomatic complexity of a routine |
| `L0004` | `--max-nesting` | 4 | Maximum depth of nested branch and loop bodies |
| `L0005` | `--max-params` | 6 | Declared value parameters, including `inout` |

Limits are inclusive. Exceeding any limit returns a nonzero exit. `--metrics-only` disables the limits and cannot be combined with explicit limits. The defaults are starting points for review. They do not establish correctness or a runtime performance budget.

- **LOC** counts physical lines with code, including braces and signatures. Blank and comment-only lines are reported separately. A trailing comment does not hide code. File totals always include the source of tests. Use `--include-tests` to apply routine checks to tests and properties too.
- **CC** starts at one. Each `if`, `if let`, loop, short-circuit `&&`, `||`, `??` and propagating `try` adds one. A `match` with N arms adds N−1. Decisions in inline closures count in their enclosing routine. Contracts and assertions add no implicit decisions. Boolean operators in an assertion still count.
- **Nesting** starts at zero. Each enclosing conditional, match arm or loop body adds one. An `else if` chain counts each decision at the same depth. An explicit `else { if … }` adds a level. Boolean operators and ordinary block expressions do not add nesting.

In a [v1 report](cli-v1.md), read `result.summary` and `result.files[].functions[]`. Each routine has its name, kind, name span, start and end lines, LOC, CC, nesting and parameter count. Diagnostics contain `facts.metric`, `facts.actual` and `facts.limit`. Whole-file findings have a null span.

## Explore a sequence of actions

Use [model exploration](models.md) for a stateful protocol. `pristine explore examples/treasure-haul --require-exhaustive` checks the complete chest recovery model. `pristine fuzz examples/treasure-haul --model "chest recovery" --seed 13 --runs 10` samples sequences and shrinks failures. Add `--confirm-lune` to replay a failure in emitted Luau.

## Fuzz your properties

```sh
pristine fuzz examples/daily-rewards --seed 42 --runs 20
pristine fuzz examples/expense-report --backend both --release --runs 10 --json=v1
pristine fuzz std/csv --filter quoted --seed 10 --runs 5
```

Declare a pure property in the root package. To check decimal parsing across the signed integer range, import `parse_int` from the bundled `text` package.

```toml
[crate]
name = "decimals"
version = "0.1.0"
realm = "shared"

[dependencies]
text = { std = "text" }
```

```pristine
use text::parse_int;

property "exact decimal round trip" (n: int) {
    assert parse_int(int_text(n)) == Some(n)
}
```

Each run uses one consecutive unsigned 64-bit seed. The default is ten runs starting at 1. Each seed exercises boundary values, generated interior values and mixed inputs using the same generators as `pristine test`. Supported parameters are `()`, `bool`, `int`, `i32`, `u32`, finite or refined `number`, `string` and non-resource records made from these types. Use the property body to construct collections or domain values from scalar inputs.

Only root properties run. Ordinary tests and dependencies still undergo checking. `--filter` matches a substring of the property name. An empty selection fails. The default backend is `reference`. Use `--backend lune` for Luau or `--backend both` to run the reference checks and then Luau for each seed. `--release` selects Lune when the backend is omitted. `--optimize 0|1|2` sets its optimization level.

A failing seed stops the campaign. The property runner shrinks each input or record field within that seed’s generated values while preserving the failure. A smaller counterexample may exist outside that set. Inspect `result.stopped_seed`, `result.stopped_backend` and `result.tests[].inputs`. Test indices in this mode count only property declarations in graph order. The counters `completed` and `trials_per_backend` count fully successful seeds and exclude shrink attempts. For a deliberate failure, try

```sh
pristine fuzz crates/pristine/tests/fixtures/properties/seeded.pr --seed 42 --runs 1 --json=v1
```

The minimized value of `n` is `2646645908401725`. Execute `result.replay.argv` as an argument vector in the same working directory. Failure replays select the stopped seed and one run. The replay fingerprint covers the checked project, settings and replay range. Editing a source or dependency invalidates the replay. Use the original compiler and tool versions.

## Compare the compiler backends

```sh
pristine fuzz --seed 20261204 --runs 1
pristine fuzz --seed 20261204 --runs 500 --json=v1
pristine fuzz --seed 20261204 --case 138
```

Omit the path to generate well-typed programs and compare their results or runtime error codes with the interpreter. The default is one run at seed 20261204. Each full seed generates 216 programs with 18 inputs each and checks development and release Luau at optimization levels 0, 1 and 2. That gives 23,328 comparisons. The generator covers a bounded subset of the language. New cases are appended so old case numbers and seeds remain replayable.

| Case indices | Behaviors |
| --- | --- |
| 0–167 | Arithmetic boundaries, conditional expressions, mutation order, short-circuiting, generic layouts, snapshots, maps and canonical JSON |
| 168–191 | Division and modulo with writeback, signed and unsigned wrapping and shifts, refined binary64 values, loop exits and error propagation, nested generic collections and large modules that trigger table dispatch |
| 192–197 | Spatial precomputation alongside mutable reads, calls, array and record constructors |
| 198–203 | Fallback chains with early returns inside a function, callback or loop |
| 204–209 | Sort comparators referencing parameters, locals and captured values at different expression depths |
| 210–215 | Array and map snapshots taken before a later operand changes the same builder, including missing entries and stored `None` |

`--case` selects one zero-based program index for each seed. A mismatch (`F0002`) includes the generated source, arguments, expected and actual results, profile and optimization level in the diagnostic facts. A generated program that fails to compile, emit or produce a supported reference outcome reports `F0001`. A missing runner, truncated batch or inconsistent comparison count fails the run. The replay command selects a single program when the failing case is known.

Both modes and `lint` accept `--json` as shorthand for `--json=v1`. Require exit zero, `outcome == "ok"` and `result.completed == result.runs` in automation. All seeds are decimal strings in the report to preserve 64-bit precision.

## Source size and generated Luau

The compiler tracks both recursive syntax and left-associated chains. Exceeding its 256-level nesting budget reports `E0002`. A block, expression, branch or type can consume a level. Independent statements and sibling array elements share the same budget. Name intermediate results or extract helpers when the diagnostic points into a large expression.

The checker budgets for Luau's 200 locals per function. It counts visible parameters, bindings, owners and channel endpoints. It also reserves space for loop state, branch temporaries, `inout` guards and three scratch slots. An exhausted budget reports `E0302`. The same code covers more than 64 nested array levels in an expanded type, including inferred arrays and arrays separated by aliases, tuples or callable signatures. A named record or enum has its own type definition. The checker also limits nested anonymous callbacks to 64. Prefer flat storage with indices for deeply nested data.

The [Luau implementation limits](https://luau.org/compatibility/#implementation-limits) also cover captured variables and temporary registers. The emitter counts the three scalar slots of a split vector argument and separates large expressions into functions. These conservative checks cannot guarantee a particular bytecode layout. Compile and run the emitted artifact at the intended optimization level.

JSON codecs share one schema descriptor per type across named fields. The decoder accepts values through depth 64, counting the root at zero. Each object field or array entry adds one level, including ignored fields and overwritten keys. This limit applies to the actual input. An empty array at depth 64 is valid even when its declared item type contains additional fields.

Pristine splits long operands into typed functions called at the original evaluation sites. The [emitter](../crates/pristine/src/emit/outline.rs) counts both nested argument slots and the inputs a wide expression can capture. Helpers can receive pattern variables or read-only locals as parameters. A helper that writes a variable stays within that variable's scope.

[Compiler limit tests](../crates/pristine/tests/compiler_limits.rs) check large call trees, nested matches and closures, vector arithmetic, array builders, tuple unpacking, conditional side effects and intermediate overflow against the interpreter and all six Luau profiles. [Release qualification](production-readiness.md#reproduce-the-local-checks) also compiles every example script with the standalone Luau compiler at all three optimization levels. Recursive compiler passes and reference evaluation use [stacker](https://docs.rs/stacker/latest/stacker/fn.maybe_grow.html) to grow the native stack as needed. Source builds require a C toolchain for that dependency.

## Test Roblox services in isolation

An ordinary test can put its entire body in one `provide` block. Setup and teardown belong to the test, including when an assertion fails. The application still calls `Engine` normally. Run the same case with `pristine test PROJECT` and `pristine test PROJECT --release`. The latter runs emitted Luau under Lune. Neither command contacts Roblox.

```toml
[crate]
name = "equipment"
version = "0.1.0"
realm = "server"
capabilities = ["reads", "writes", "yields", "datastore"]
```

```pristine
test "a committed write can lose its reply" {
    provide { Clock.fixed(1000), DataStore.simulated() } {
        DataStore.lose_next_reply()
        let result = Engine.datastoreSet("gear", "42", "flippers")
        assert result == Err("simulated lost reply")
        Clock.advance(1.0)
        assert Engine.serverTime() == 1001.0
        assert Engine.datastoreGetFresh("gear", "42") == Ok(Some("flippers"))
        assert DataStore.writes() == 1
    }
}
```

Each provided test starts with fresh stores, players, pass ownership and a clock at zero unless specified. The provider list enables the corresponding typed controls. Declaring a provider requires `reads` for time or players, `datastore` for storage and `marketplace` for purchases. Only a server crate can select players, storage or purchases. Normal realm and capability checks apply. Properties remain pure.

- `Clock.fixed(seconds)` accepts a nonnegative literal. `Clock.advance(delta)` moves the monotonic and synchronized clocks forward. Advancing it does not fire task timers. In a provided world, `sleep` alone leaves the fixed clock unchanged.
- `DataStore.simulated()` supports `fail_next_read()`, `fail_next_write()`, `lose_next_reply()` and `writes()`. Each call queues one fault of its kind. Call twice to fail an initial request and its retry. The first two inject errors before access. Losing a reply affects the next committed mutation. A cancelled transform consumes no lost reply. `conflict_next_update(raw)` replaces the stored value between two attempts of the next non-cancelled transform. `stale_next_read(raw)` affects only the next cacheable read. Inspect user associations with `associated(store,key,user_id)`.
- Client-only `Input.simulated()` requires `reads`. Use `press(name)`, `release(name)`, `move(name,x,y)`, `blur()` and `focus()` to exercise [logical input actions](roblox-input.md). Dispatch requires `writes`.
- `Players.simulated()` provides an already connected `simulate(user_id)` or an initially loading `loading(user_id)`. Use `connect(player)`, `respawn(player)`, `despawn(player)` and `leave(player)` to drive scoped presence, character and player events. A replacement character removes the previous character first. Rejoining creates a fresh Player identity.
- `Marketplace.simulated()` supports `set_pass(user_id, pass_id, owned)`, `prompts()` and `deliver(user_id, product_id, purchase_id, currency_spent)`. Delivery invokes the scoped receipt handler and returns its confirmation decision. It returns false for a missing or disposed handler, malformed fields or a callback failure. A prompt grants nothing.

See the [executable fixture](../crates/pristine/tests/fixtures/providers.pr) for player, character and marketplace examples. The provider surface is only available in the test body. There is no runtime switch to select mocks in a linked place.

Use `pristine run` and `pristine test` for headless service simulations. A standalone `pristine emit` module, including `--release`, has no DataStore, marketplace, messaging or HTTP service. Such calls fail explicitly, so a save cannot succeed only in a local table. The module still exposes development hooks for the task host, UI and analytics. Link the game with `pristine build --rojo` to run against Roblox services.

## Reproduce timer interleavings

In headless tests and runs, `onClient` and `onServer` own local connections. Outgoing `send` and `sendTo` validate the wire limits and fail with `R0025` on encoding errors. There is no remote peer in a single realm. Use the [linked runner](linked-runner.md) to check message delivery, player identity and rate limits.

Headless `run` and `test` use virtual timers in both the interpreter and emitted Luau. Ready work runs in FIFO batches. A zero sleep yields to the next batch. When the ready queue empties, time advances to the earliest outstanding deadline. Equal deadlines wake in registration order. Cancellation removes a pending wake. Real execution time and the fixed service clock do not affect these deadlines. In headless tests, `Engine.waitForChild` checks the current tree. A present child returns immediately. A missing child resumes once on the next host turn with `None`, without waiting for wall time or modeling external arrivals. A stalled program with no runnable work or outstanding timers reports `R0007`. A game built for Roblox keeps native task scheduling and engine-owned yields.

Each headless test starts with `Engine.clock()` and `Engine.serverTime()` at zero or the clock configured by its embedding host. Elapsed time in one test never carries into the next, even after an error. Two concurrent one-second sleeps advance the clock one second. A fixed clock only changes when you call `Clock.advance`. Leaving a `provide` block restores the outer clock. Reading a clock that overflows reports `R0001`.

When a child task or a `race` arm fails, the Luau runner reports the original fault and its source location. If cleanup also fails, inspect the attached failures in the diagnostic.

### Find a lost award

Run the five [ordering tests](../crates/pristine/tests/fixtures/tasks/ordering.pr) in their default order, then vary the schedule. The third test intentionally lets a late load overwrite an award. The fourth waits for loading to finish.

```sh
file=crates/pristine/tests/fixtures/tasks/ordering.pr
pristine test "$file"
pristine test "$file" --schedule-seed 1 --schedule-runs 8 --json=v1
pristine test "$file" --test-indices 2 --schedule 0,0,1 --release
pristine test "$file" --test-indices 0,1,3,4 --schedule-seed 1 --schedule-runs 96
```

The middle two commands should fail at the balance assertion. In the reduced schedule, two zeroes run the first batch in order. The one then picks the award before the load. Use `result.replay.argv` from the report to check the source, compiler, settings and runner before replay. A manually typed prefix has no such guard.

Each decision chooses a zero-based offset into the remaining turns of a ready batch. A single remaining turn needs no decision. Earlier callbacks cannot move new work into the batch. A prefix ends with ordinary FIFO execution. Use `--schedule '[]'` for an entirely FIFO trace. An unavailable or unused choice is an error. Scheduled tests allow 4,096 decisions each. Hitting the limit with choices left reports an incomplete run.

A campaign tries 1 to 1,000 consecutive unsigned 64-bit schedule seeds and stops on the first unsuccessful suite. Each test starts its own decision stream. Use `--seed` separately for property inputs. The reducer takes up to 64 attempts to isolate the first failing test and simplify the trace while keeping its fault, mapped source location and property inputs. It keeps a whole-suite replay if an earlier test supplied necessary state. A sample covers only the observed ready batches. Roblox networking, native task timing and engine races still need separate tests.

## Rerun affected tests

```sh
pristine test examples/treasure-haul --affected --fail-empty
pristine test examples/treasure-haul --affected --fail-empty
pristine test examples/treasure-haul --affected --release --json=v1
```

With an empty cache the first command runs all eligible tests. The second still checks the project and reports the tests it could skip. The third starts a separate baseline for optimized Luau. Run the ordinary suite without `--affected` before release.

- A test or property depends on its body and the resolved bodies it reaches, including generic instances, function values and cleanup. An indirect invocation or an unknown call edge depends on the entire source graph. Unprovided tests using engine services or signals can share state, so they rerun as a group. Tests with `provide` get fresh service state. Engine entropy requires a fresh run.
- A change outside a recognized body invalidates the whole baseline. This includes constants, signatures, types, derived schemas, remotes, provider declarations, `mod` layout and even comments between declarations. Changes to package manifests, the resolved lockfile, assets, implicit initializers, resource cleanup, bundled code or compiler and runner binaries also invalidate it. Filter, root setting, property seed, backend and optimization settings have separate baselines.
- The cache stores hashes and test indices under the user's cache directory at `pristine/affected-v1`. Set `PRISTINE_TEST_CACHE` to a trusted local directory or `off`. Only complete passing runs publish an atomic replacement. Missing, damaged or unreadable cache entries force a full eligible run. The checksum detects corruption. Keep these files private and discard them if their origin is uncertain.
- `--fail-empty` fails when the filter and root setting match no tests. If the matching tests are unchanged, skipping all of them succeeds. Use `result.replay.argv` to rerun an exact selection without depending on the cache. Use scheduling flags or explicit test indices separately from `--affected`.
