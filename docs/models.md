# Exploring a gameplay model

Use `pristine explore` to check every reachable state or `pristine fuzz --model` to sample action sequences.

## Run the chest recovery example

```sh
pristine resolve examples/treasure-haul --offline
pristine explore examples/treasure-haul --list
pristine explore examples/treasure-haul "chest recovery" --require-exhaustive
pristine fuzz examples/treasure-haul --model "chest recovery" --seed 13 --runs 12 --max-depth 20
pristine explore examples/treasure-haul --trace 1,0,2,0,1,5,1,2,5 --confirm-r-engine --release
```

[Chest recovery](../examples/treasure-haul/src/recovery.pr) calls `open_saved` and `replay` for two chests, disconnects, lost replies and retries. Expect 110 states and 472 transitions. Each trace choice indexes the current action array from zero. See [failure controls](../crates/pristine/tests/explore.rs). Test live services, permissions and quotas separately.

## Write a model

```pristine
record Wallet { saved:bool, coins:int }
enum Action { Purchase, LoseReply, Retry }

fn start() -> Wallet { Wallet { saved:false,coins:0 } }
fn choices(s:Wallet) -> Array<Action> {
    if s.saved { [Action.LoseReply,Action.Retry] } else { [Action.Purchase] }
}
fn apply(s:Wallet,a:Action) -> Wallet {
    match a {
        Purchase => Wallet { saved:true,coins:s.coins+10 },
        LoseReply => s,
        Retry => s,
    }
}
fn valid(s:Wallet) -> Result<(),string> {
    if s.coins>10 { Err("duplicate grant") } else { Ok(()) }
}

model "one grant" { initial:start, actions:choices, step:apply, invariant:valid }
```

The compiler checks all four functions for concrete types and purity. Run root-package models with `pristine explore`. Omit the name for a single model. The `test` command skips models.

| Role | Signature | Meaning |
| --- | --- | --- |
| `initial` | `() -> S` | Initial state |
| `actions` | `(S) -> Array<A>` | Enabled actions in stable order (`[]` ends the path) |
| `step` | `(S,A) -> S` | State transition |
| `invariant` | `(S) -> bool` or `(S) -> Result<(),string>` | Checked on initial and every reached state (use distinct `Err` IDs) |

Use immutable scalars, arrays, maps, sets, tuples, records, enums, options or results for states and actions. Omit handles, functions, atoms, affine resources, spatial values and assets. Model clocks, randomness and service outcomes explicitly. Assertion and arithmetic faults produce counterexamples.

## Read the result

| Result | Interpretation |
|---|---|
| `exhaustive_pass` | Breadth-first search covered the reachable graph. Deduplication sorts maps and sets and preserves strings, tags and signed zero. |
| `bounded_pass` | Some branches remain. Pass `--require-exhaustive` to fail on cutoffs. |
| `sampled_pass` | Seeded SplitMix64 trials passed. Defaults are 100 runs from seed `1`. |
| `trace_pass` | The chosen path, final invariant and enabled actions passed. `--trace '[]'` checks the initial state. |
| `counterexample` | Nonzero exit. Exhaustive search gives a shortest path. Sampling shrinks a failing trace from reset. |
| `incomplete` | Nonzero exit for zero transitions, interruption or an exceeded budget. |

Shrinking preserves phase, code, invariant ID or text and span. Check `reduction.original` and `reduction.limited`. It stops after 512 attempts or 65,536 state visits.

| Limit | Default | Maximum |
|---|---:|---:|
| `--max-depth` | 64 | 1,024 |
| `--max-states` | 10,000 | 100,000 |
| `--max-transitions` | 100,000 | 1,000,000 |

Allow up to 4,096 actions per state, 64 MiB retained state and 2 MiB intermediate values. These limits cannot sandbox untrusted code.

## Reproduce a failure

```sh
pristine fuzz crates/pristine/tests/fixtures/explore/duplicate.pr --model "lost confirmation" --seed 13 --runs 10 --confirm-r-engine --release --json=v1
```

The command above should fail. Pass `result.replay.argv` directly to a process runner. Changes to the compiler, sources, settings, assets, model name or choices produce `stale_replay`. With `--confirm-r-engine` (or compatibility `--confirm-lune`) the fingerprint also covers the runner, profile and `--optimize`.

The interpreter explores the model. `--confirm-r-engine` replays a witness in emitted Luau on `r-engine`, and `--confirm-lune` remains for explicit Lune compatibility. Confirmation compares the final step, phase, code, invariant ID and assertion span. Passing searches without `--trace` report `result.confirmation.status == "no_trace"`. See [CLI reports](cli-v1.md) and [quality tools](quality-tools.md).
