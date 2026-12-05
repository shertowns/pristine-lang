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


## Documentation guides

- [Language reference](language-reference.md) — syntax, control flow (`else if`, statement `if`, `let _ =`), records & spreads, effects, atoms, deques, maps, numerics, units, refinements, and failure contexts.
- [Concurrency, resources, and channels](concurrency-and-resources.md) — structured `sync`/`race`, `Scope` and `TaskScope` cleanup, affine resources, channels, and oneshots.
- [Roblox integration, remotes, and native UI](roblox-integration.md) — Rojo place builds, live sync (`emit-tree`), typed remotes and durable `serve` bindings, camera overrides, `std/client` & `Engine` dump-driven properties, and `std/ui`.
- [Luau host interop, ABI, configs, and decoders](host-interop.md) — initialized Luau libraries, `pristine host-abi`, mutable configs and factories, and host decoders.
- [Verification, release check reports, and guarantees](verification-and-guarantees.md) — Z3 contract proofs, release integer/float check elision reports, `pristine guarantees`, and the proof-result cache.

## Find a working example

| Task | Start here from the repository root |
| --- | --- |
| Check or build a Roblox place | Set `content=examples/content-contracts`. Run `pristine check "$content" --rojo "$content/content.project.json"` to check placement. Use `pristine build "$content" --rojo "$content/content.project.json" -o map.rbxlx` to write the linked place. [Rojo setup and realm bootstrap](roblox-integration.md#building-a-local-roblox-place) |
| Build server steering and client corrections together | The [dive steering example](../examples/dive-steering/README.md) traverses a pose trail, casts the hull against the world, and replies to one authenticated player. |
| Keep damage contributions in hit order | The [damage ledger](../examples/damage-ledger.pr) merges adjacent hits, consumes the oldest entries when an enemy heals, and handles overflow while computing a payout. Run `cargo test --locked --test damage_ledger` to exercise two Player instances with the same UserId. |
| Confirm a marketplace grant or recover a promo claim | Run `cargo test --locked --offline --test payments`. [Developer-product receipts](../examples/marketplace-receipts/README.md) · [Two-key promo recovery](../examples/promo-redemption/README.md) |
| Declare map content | See how `scene lobby`, `asset pin` and `config radius` provide typed accessors. Looking up the scene requires `reads` and returns an option. [Source](../examples/content-contracts/src/lib.pr) · [Manifest and placement details](../examples/content-contracts/README.md) |
| Update one durable key and review its schema | `pristine check examples/durable-purchase` validates the release baseline and migration fixtures. `pristine store-lock examples/durable-purchase` prints a candidate schema lock to stdout for review. [Durable purchase and release workflow](../examples/durable-purchase/README.md) |
| Send and serve a typed request | Start with the shared request schema and client send, then bind the server authorizer and commit or durable transition. [Typed transport](roblox-integration.md#shared-remote-requests) · [Server bindings](roblox-integration.md#serving-a-remote-in-a-checked-place) |
| Record optional gameplay analytics | The server game emits after a confirmed purchase, outside the retryable update. The adapter tests exercise retry and offline recording. [Optional package](../std/analytics/src/lib.pr) · [Runnable tests](../crates/pristine/tests/adapters.rs) |
| Receive task messages | `pristine run "$fixtures/tasks/receiver_loop.pr" cycle` prints `121`. Follow the receiver through its loop and cleanup. [Source](../crates/pristine/tests/fixtures/tasks/receiver_loop.pr) · [Channels and oneshots](concurrency-and-resources.md#channels-and-oneshots) |
| Run a property with a reproducible seed | `pristine test "$fixtures/properties/pass.pr" --seed 42` runs an inline test and a property over generated values. [Property fixture](../crates/pristine/tests/fixtures/properties/pass.pr) |
| Inspect exported guarantees | `pristine guarantees "$fixtures/contracts/debit.pr"` lists the ordinary export's clauses as advisory. Use `guarantee-diff` to compare snapshots or projects. [Report fields and comparison commands](verification-and-guarantees.md#public-guarantee-summaries-and-version-comparisons) |
| Check a Luau or roblox-ts binding for drift | `pristine host-abi "$fixtures/host_abi/hold.pr"` lists the module exports, field keys and runtime brands. [Snapshot workflow](host-interop.md#checking-the-public-luau-abi) |
| Export writable UI and particle defaults | Emit [defaults.pr](../examples/native-ui-defaults/defaults.pr) and run its Lune property check. [Mutable configs and native defaults](host-interop.md#exporting-mutable-luau-config-tables) |
| Migrate legacy binary-key inventories | Emit [migration.pr](../examples/legacy-inventory/migration.pr) or run `cargo test --locked --test legacy_inventory`. [Legacy inventory example](../examples/legacy-inventory/README.md) |
| Bind per-session ability callbacks | Run `cargo test --locked --test ability_context` to build and test session-scoped host closures. [AbilityContext example](../examples/ability-context/README.md) |
| Build a reactive native client HUD | Run `cargo test --locked --test ui` or build [examples/native-ui](../examples/native-ui/README.md) with `std/ui`, inline handlers, in-place `UIStroke` updates, and `mount_state`. [Native client UI](roblox-integration.md#native-client-ui) |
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

Pass a project directory to compile its `pristine.toml` and the `src/lib.pr` (plus any submodules declared with `mod name;`, resolving `name.pr` or `name/mod.pr`) of each resolved package. Passing a single `.pr` file selects standalone compilation. A project import such as `use math::answer;` names a public declaration through the dependency alias in the importing package's manifest.

The placement fixture has a client root and a local dependency declared as `math = { path = "math" }`. The dependency's `answer()` returns `41`. The root's `start()` calls it and adds one. Try it without building a place.

```sh
project=crates/pristine/tests/fixtures/placement
pristine check "$project"
pristine run "$project" start
```

The call prints `42`. Project `test` runs each package's inline tests once. Project `emit` exposes the root's public functions. A quoted alias such as `use "math-utils"::debit;` permits dependency names containing a hyphen. [Root manifest](../crates/pristine/tests/fixtures/placement/pristine.toml) · [Dependency source](../crates/pristine/tests/fixtures/placement/math/src/lib.pr)

Path and Git dependencies are recorded in `pristine.lock`. An absolute local Git origin keeps its locked revision when the project moves. Relative origins move with the project. Offline resolution requires the matching lock and cached Git checkouts. For a relocated format-1 lock whose origin cannot be identified, migrate it from the original directory or pin the commit with `rev`.


## Compiler tests

Run source tests with the same seed on both execution backends. These commands exercise one inline assertion block and one property over generated inputs.

```sh
pristine test "$fixtures/properties/pass.pr" --seed 42
pristine test "$fixtures/properties/pass.pr" --seed 42 --backend lune
```

Each invocation prints `2 tests passed`. The default seed is `1`. Each backend shrinks a failure by replacing one parameter or record field at a time and keeping the change only when it reproduces the same failure. The reported input is minimal among these single-field substitutions from the generated candidates. The printed replay command includes the seed. Emitted release modules omit the property runner.

Generators cover unit, booleans, strings, the numeric types (including units and refinements), and transparent records of supported values. Each numeric leaf includes admissible boundary values. The runner visits the candidates for each leaf and then tries 32 seeded combinations when there are leaves. A property body is pure. Collections, enums, resources and callables have no generator in 0.1.0. [Source fixture](../crates/pristine/tests/fixtures/properties/pass.pr) · [Generation and shrinking tests](../crates/pristine/tests/properties.rs)

To test the compiler itself, follow the [acceptance test commands](acceptance-tests.md). They list the external tools and include the opt-in backend tests.

