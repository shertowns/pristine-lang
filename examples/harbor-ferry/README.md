# Harbor ferry

[Route the ferry](src/lib.pr) via piers 2 and 1 to reach Pier 3 in six seconds instead of ten. A late cancellation from the first trip must leave the second trip intact.

Run from the repository root with [Pristine and r-engine](../../CONTRIBUTING.md#tool-setup) on `PATH`.

```sh
pristine resolve examples/harbor-ferry --offline
pristine run examples/harbor-ferry demo
pristine test examples/harbor-ferry --release
pristine fuzz examples/harbor-ferry --backend both --release --seed 42 --runs 10
```

Expect `Lina chegou ao cais 3 em 6 s`.

1. Build the [graph](../../std/graph/src/lib.pr) and [translations](../../std/localization/src/lib.pr) once per map. Add a directed edge for each route with cost in seconds.
2. Give each trip a [state machine](../../std/state_machine/src/lib.pr). Include the departure ID in cancellation callbacks and discard them on teardown.
3. Call `tick` with monotonic milliseconds before input. Only the first arrival returns `Ok(true)`.
4. Refresh signs on state or locale changes. `pt-BR` translates arrival and falls back to English for other states. `rich_message` escapes markup. The host still filters user text.

On large maps cache routes or cap the search. Distinguish `Err("budget")` from `Err("unreachable")`.
