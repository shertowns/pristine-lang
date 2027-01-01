# Lint, fuzz and replay tests

Use `pristine` alone for lint, reference properties, simulated services, schedules and `--affected`. Install [r-engine](../CONTRIBUTING.md#tool-setup) for `--release`, generated fuzzing and property comparison. Install Lune only for explicit `--backend lune` compatibility. Run `pristine resolve PROJECT` to record dependency changes. The checks below leave `pristine.lock` untouched. See [model exploration](models.md) for stateful protocols and `--confirm-r-engine`.

## Inspect code size and complexity

```sh
pristine lint examples/daily-rewards
pristine lint examples/expense-report --include-tests --metrics-only --json=v1
pristine lint examples/daily-rewards --max-cc 8 --max-loc 40
```

The third command fails because complexity 10 exceeds 8. Start with `--metrics-only` before setting explicit limits. Checks cover the root package and its submodules. They skip dependencies and synthesized accessors and count each generic once.

| Code | Option | Default (inclusive) | Measured quantity |
| --- | --- | ---: | --- |
| `L0001` | `--max-file-loc` | 500 | Physical code lines including tests. Comments and blank lines count separately. |
| `L0002` | `--max-loc` | 60 | Physical code lines per routine |
| `L0003` | `--max-cc` | 10 | Start at 1. Add 1 per `if`, `if let`, loop, `&&`, `\|\|`, `??` or `try` and N−1 per N-arm `match`. Include closures and assertions. |
| `L0004` | `--max-nesting` | 4 | Branch and loop depth. `else if` shares depth. `else { if ... }` adds one. |
| `L0005` | `--max-params` | 6 | Declared parameters, including `inout` |

Pass `--include-tests` to enforce routine limits on tests and properties. In `--json=v1`, inspect `result.summary`, `result.files[].functions[]` and diagnostic `facts.{metric,actual,limit}`.

## Recheck handles after a yield

`L0006` points to a write through a player, instance or lifetime that may have gone stale during a suspension. A player can leave, a part can be destroyed, or a lifetime can end while the routine sleeps, awaits a result or calls a yielding helper or Roblox API. Check the handle **after the last suspension** and before the write.

```toml
[crate]
name = "rename"
version = "1.0.0"
realm = "server"
capabilities = ["reads", "writes", "yields"]
```

```pristine
pub fn rename_later(part: Part) uses reads, writes, yields {
    sleep(1)
    if !Engine.inDataModel(part) { return }
    part.setName("Ready")
}
```

Use `Engine.connected(player)` for a player and `Engine.alive(life)` before `life.own(owner)`. For a native `Roblox.Part`, use `part.IsDescendantOf(Roblox.game())`. A `Parent != None` check or the `Some` arm of `match part.Parent` only establishes that an instance has a parent. Check the expected player session, character or owner separately when identity matters.

For client camera changes, get the current camera again with `Engine.currentCamera()` and obtain a fresh `CameraSubject` from that camera or a checked target. The generic `Engine.inDataModel` guard does not cover these handles.

The lint follows named handles, direct copies, casts, `inout` arguments, fresh assignments, guards and early exits within one routine. It checks writes, registrations and calls with write effects, including remote sends. It analyzes callback bodies separately and checks `defer` writes at block exit, including explicit returns and loop exits. It examines one additional iteration when a loop can leave a handle stale. It can miss longer chains across iterations, handles stored in containers, cleanup on exceptional exits and writes hidden behind other abstractions. A helper may also declare writes without mutating every handle it receives.

`L0006` fails `lint` and leaves `check` and compilation unchanged. Use `--include-tests` to check test bodies or `--metrics-only` to skip this advisory check and all metric limits. In `--json=v1`, the diagnostic span identifies the use. Its `facts` include `binding`, the `suspension` location and a suggested `guard`.

## Fuzz your properties

```sh
pristine fuzz examples/daily-rewards --seed 42 --runs 20
pristine fuzz examples/expense-report --backend both --release --runs 10 --json=v1
pristine fuzz std/csv --filter quoted --seed 10 --runs 5
```

Declare a pure property in the root package.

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

- Start with 10 consecutive `u64` seeds from `1` by default. Parameters can be `()`, `bool`, `int`, `i32`, `u32`, finite or refined `number`, `string` and plain records of these types.
- Select root properties by substring with `--filter`. An empty selection fails. The default backend is `reference`. Use `--backend r-engine`, `--backend lune` for explicit Lune compatibility or `--backend both` to compare `reference` vs `r-engine`. `--release` uses `r-engine` unless you set another backend. Choose `--optimize 0|1|2`.
- On the first failure Pristine shrinks inputs within the failing seed. Check `result.stopped_seed`, `result.stopped_backend` and `result.tests[].inputs`. Run `result.replay.argv` from the same directory.

This deliberate failure shrinks `n` to `2646645908401725`.

```sh
pristine fuzz crates/pristine/tests/fixtures/properties/seeded.pr --seed 42 --runs 1 --json=v1
```

## Compare the compiler backends

```sh
pristine fuzz --seed 20261204 --runs 1
pristine fuzz --seed 20261204 --runs 500 --json=v1
pristine fuzz --seed 20261204 --case 138
```

Omit the project path for generated fuzzing. It compares the reference interpreter against `r-engine` across six dev and release profiles (`-O0`, `-O1`, `-O2`). Each seed runs 216 programs with 18 inputs, yielding 23,328 comparisons. The default is one seed, `20261204`. New cases append to preserve indices.

| `--case` indices | Coverage |
| --- | --- |
| 0–167 | Arithmetic bounds, conditionals, mutation order, short-circuit, generic layouts, snapshots, maps, canonical JSON |
| 168–191 | `div_floor`/`mod` writeback, wrapping words/shifts, refined binary64, loop exits/`try`, nested generic containers, table dispatch |
| 192–197 | Spatial precomputation with mutable reads/calls/constructors |
| 198–203 | Fallback chains with early returns in functions, callbacks and loops |
| 204–209 | `sort_by` comparators capturing parameters/locals across expression depths |
| 210–215 | Array/map snapshots before later mutations, including missing vs stored `None` |

`F0001` indicates a compile, emit or reference failure. `F0002` includes the mismatching source, inputs, expected and actual results, profile and optimization level. For `lint` and `fuzz`, `--json` selects `--json=v1`. Require exit `0` and `outcome == "ok"`. For successful fuzz runs also check `completed == runs`.

## Source size and generated Luau

- `E0002` limits recursive syntax and left-associated chains to 256 levels. Extract a local or helper for deeper expressions.
- `E0302` checks Luau’s 200 locals per function, including loop state, temporaries, `inout` guards and three scratch slots. Expanded array types and nested anonymous callbacks each allow 64 levels. Use named records or flat storage.
- [Compile at the target optimization level](production-readiness.md#reproduce-the-local-checks) to check [upvalues and registers](https://luau.org/compatibility/#implementation-limits). Source builds need a C toolchain for [`stacker`](https://docs.rs/stacker/latest/stacker/fn.maybe_grow.html).
- JSON decoding allows depth 64 from root 0. Ignored and overwritten keys count.

## Test Roblox services in isolation

Wrap a test in `provide { ... } { ... }` to run ordinary `Engine` calls against fresh simulated services in the reference interpreter and emitted Luau. Linked places always use real bindings.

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

| Provider | Realm and capability | Test operations |
|---|---|---|
| `Clock.fixed(seconds)` | `reads` | Start at a nonnegative literal. `advance(delta)` moves the monotonic and server clocks independently of task timers. |
| `DataStore.simulated()` | Server, `datastore` | Queue `fail_next_read()`, `fail_next_write()`, `lose_next_reply()`, `conflict_next_update(raw)` or `stale_next_read(raw)`. Inspect `writes()` and `associated(store, key, user_id)`. |
| `Input.simulated()` | Client, `reads` and `writes` for dispatch | [Send input](roblox-input.md) with `press(name)`, `release(name)`, `move(name, x, y)`, `blur()`, `focus()` and `detach(name)`. |
| `Players.simulated()` | Server, `reads`, plus `writes` for controls | `simulate(user_id)`, `loading(user_id)`, `connect(p)`, `respawn(p)`, `despawn(p)`, `leave(p)`. They dispatch handlers synchronously and do not require `yields` on their own. Rejoining creates a fresh `Player`. |
| `Marketplace.simulated()` | Server, `marketplace`. Add `reads` for `prompts`, `writes` for `set_pass`, and `writes` and `yields` for `deliver`. | `set_pass(user_id, pass_id, owned)`, `prompts()`, `deliver(user_id, product_id, purchase_id, spent)`. Delivery returns `false` on invalid fields, a missing handler or failure. |

Each queued fault fires once. Cancelled transforms skip lost replies. Stale reads affect only cacheable reads. Properties stay pure. See [provider tests](../crates/pristine/tests/fixtures/providers.pr).

Use `pristine build --rojo` to bind DataStore, Marketplace, messaging and HTTP. Standalone `pristine emit` modules fail on those calls.

In `reference` and `--backend lune` tests, the default test world has no colliders, even when you create parts. Valid calls to `Engine.raycast`, `Engine.raycastAll` and `Engine.blockcast` return `None`, and `Engine.partsInBox` and `Engine.partsInRadius` return empty arrays. `r-engine` and linked places delegate collision queries to `Workspace`.

## Reproduce timer interleavings

Headless `run` and `test` process ready tasks in FIFO batches. `sleep(0)` moves to the next batch. An idle clock jumps to the earliest deadline and breaks ties in FIFO order. Each test resets the clock. Stalls report `R0007` and overflow reports `R0001`.

`Engine.waitForChild` checks the current tree and resumes once with `None` if absent. Use the [linked runner](linked-runner.md) for peer delivery. Built places use Roblox scheduling.

The compiler rejects a remote's `bytes` limit if its smallest request cannot fit (`E0252`). Add up the minimum sizes of the fields. A payload-free enum uses a four-byte tag even with only three variants. Strings, byte strings, arrays and maps each need a four-byte length prefix.

For example, an enum tag and a `string` need at least eight bytes. At that limit only the empty string fits. Allow room for the largest payload you expect. `send` and `sendTo` still enforce wire limits at runtime (`R0025`).

### Find a lost award

In [the ordering tests](../crates/pristine/tests/fixtures/tasks/ordering.pr), test 2 races an award against a late load. Test 3 waits.

```sh
file=crates/pristine/tests/fixtures/tasks/ordering.pr
pristine test "$file"
pristine test "$file" --schedule-seed 1 --schedule-runs 8 --json=v1
pristine test "$file" --test-indices 2 --schedule 0,0,1 --release
pristine test "$file" --test-indices 0,1,3,4 --schedule-seed 1 --schedule-runs 96
```

The middle two commands fail the balance assertion. Each choice indexes the remaining ready turns from zero. Single turns need no choice. A prefix falls back to FIFO. Use `--schedule '[]'` for FIFO throughout. The limit is 4,096 decisions per test.

`--schedule-seed` runs 1–1,000 consecutive seeds independently of `--seed`. On failure it tries up to 64 reductions to isolate one test while keeping the same fault, span and inputs. Use `result.replay.argv` to verify fingerprints. A manual `--schedule` skips that check.

## Rerun affected tests

```sh
pristine test examples/treasure-haul --affected --fail-empty
pristine test examples/treasure-haul --affected --fail-empty
pristine test examples/treasure-haul --affected --release --json=v1
```

The first run populates the cache. The second skips unchanged passing tests. Release mode has its own baseline. Run the full suite without `--affected` before release.

- Each test tracks its body, reachable functions and cleanup. Indirect calls track the whole graph. Engine and signal tests rerun together unless isolated with `provide`. Entropy always reruns.
- Changes outside recognized function bodies, or to manifests, locks, assets, initializers, standard packages, the compiler or runner invalidate the cache. Filters, root selection, seed, backend and optimization each get separate baselines.
- `pristine/affected-v1` in the user cache updates atomically after a full pass. Set `PRISTINE_TEST_CACHE` to a trusted directory or `off`. Missing or corrupt entries force a full run. Discard untrusted entries. Avoid combining `--affected` with `--schedule*` or `--test-indices`.
