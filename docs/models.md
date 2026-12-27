# Exploring a gameplay model

A unit test exercises one sequence. A model lists the actions the game permits in each state and the condition every reachable state must satisfy. Pristine can enumerate those states or try reproducible random sequences. Both modes call your checked Pristine functions.

## Run the chest recovery example

```sh
pristine resolve examples/treasure-haul --offline
pristine explore examples/treasure-haul --list
pristine explore examples/treasure-haul "chest recovery" --require-exhaustive
pristine fuzz examples/treasure-haul --model "chest recovery" --seed 13 --runs 12 --max-depth 20
pristine explore examples/treasure-haul --trace 1,0,2,0,1,5,1,2,5 --confirm-lune --release
```

The [model](../examples/treasure-haul/src/recovery.pr) calls the expedition's actual `open_saved` and `replay` functions. It tracks two chests, a pending write, committed rewards and replies the diver received. It can disconnect during a write, lose the reply, retry after reconnecting, or finish a second chest while an older proposal is still pending. The invariant reloads the durable journal, checks XP against the committed IDs, checks every reply, and verifies that retries preserve both the save and the reward.

This model has 110 reachable states and 472 transitions. The last command follows one nine-action path. Indices start at zero and refer to the current state's action array. After a disconnect, the set of available actions changes.

The [regression test](../crates/pristine/tests/explore.rs) removes the conditional write check in a temporary copy. `Reef → Wreck → LostReply` then overwrites the second reward. Release Luau confirms that same XP failure at step three. This is a finite model of a host protocol. Real service calls, player permissions and storage quotas need separate validation.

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

Supply four concrete, pure functions. The compiler checks the declaration during ordinary compilation, including models in dependencies. The CLI exposes the root package's models. Omit the name when the root has exactly one model. Running `pristine test` does not implicitly enumerate models.

| Role | Signature | Meaning |
| --- | --- | --- |
| `initial` | `() -> S` | Start a fresh run |
| `actions` | `(S) -> Array<A>` | Return enabled actions in stable order. An empty array ends that path. |
| `step` | `(S,A) -> S` | Apply one action |
| `invariant` | `(S) -> bool` or `(S) -> Result<(),string>` | Check the initial state and each reached state. Use stable, distinct `Err` IDs for separate conditions. |

State and action values are immutable data. Use scalars, arrays, maps, sets, tuples, records, enums, options and results. Model engine objects with stable game IDs. Keep clocks, random draws and service outcomes explicit in the state or actions. Handles, functions, atoms, affine resources, spatial values and asset references are rejected. An assertion or arithmetic failure in any role can also yield a counterexample.

## Read the result

- `exhaustive_pass` means breadth-first exploration exhausted the reachable graph. Equal states are expanded once at the shortest depth. The comparison uses full canonical keys, sorted map and set contents, exact strings, all variant tags and round-trip finite numbers, including distinct signed zero. Witness previews can be truncated without affecting state comparisons.
- `bounded_pass` identifies an unexpanded branch and the first limit reached. Use `--require-exhaustive` in a release check. It makes any cutoff exit nonzero.
- `sampled_pass` means the requested random runs finished without a failure. `pristine explore --runs N` and `pristine fuzz PATH --model NAME --runs N` use a reproducible SplitMix64 sequence starting at `--seed`, default 1. Fuzz defaults to 100 runs.
- `trace_pass` covers the supplied path, including the final state's invariant and available actions. Use `--trace '[]'` for the initial state. Unavailable indices and choices left after a fault make the trace invalid.
- `counterexample` exits nonzero. Breadth-first search reports a shortest failing path in action order. Sampling retries the path from reset, removes ranges of choices, then tries lower indices. A reduction must preserve the phase, code, invariant ID or error text and source location. Reduction stops after 512 attempts or 65,536 candidate state visits. Inspect `reduction.original` and `reduction.limited`. Reduction does not guarantee a global minimum.
- `incomplete` covers cases such as a search exercising no transitions, an interrupted sample, or a model function exceeding its work allowance. These exit nonzero.

The defaults are `--max-depth 64 --max-states 10000 --max-transitions 100000`. The maxima are 1,024, 100,000 and 1,000,000 respectively. Depth counts traversed edges, including edges back to visited nodes. The explorer accepts up to 4,096 enabled actions per state. It has a 64 MiB retained-state accounting limit, a 2 MiB intermediate value allowance and a separate per-call evaluation budget. These deterministic limits do not sandbox untrusted programs.

## Reproduce a failure

```sh
pristine fuzz crates/pristine/tests/fixtures/explore/duplicate.pr --model "lost confirmation" --seed 13 --runs 10 --confirm-lune --release --json=v1
```

This intentionally fails. Pass `result.replay.argv` directly to a process runner. The replay fingerprint covers the compiler binary, source graph, project settings, assets, model name and exact choices. Confirmed runs also bind the Lune binary, emission profile and optimization level. Changing a bound input rejects the replay with `stale_replay`.

Search always runs in the reference evaluator. `--confirm-lune` executes the witness independently in emitted Luau from a fresh initial state. It compares the final step, phase and code, including the string ID for a failed invariant and the source location of an assertion. Release replays retain the cause of arithmetic, array-bound and field-refinement faults so a different error sharing the same code cannot confirm them. `result.confirmation.status` is `no_trace` for a passing search without a specified trace. A divergent or incomplete run fails. Use `--trace` to confirm a particular passing path. See the [v1 report contract](cli-v1.md) and [property fuzzer](quality-tools.md).
