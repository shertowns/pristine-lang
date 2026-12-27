# Harbor ferry

A ferry can reach Pier 3 directly in ten seconds. A route through piers 2 and 1 takes only six. [The example](src/lib.pr) chooses the cheaper route, cancels the first departure and starts a second crossing. A late cancellation from the first animation must leave the new trip intact.

Run from the repository root with [Pristine and Lune](../../README.md#tool-setup) on `PATH`.

```sh
pristine resolve examples/harbor-ferry --offline
pristine run examples/harbor-ferry demo
pristine test examples/harbor-ferry --release
pristine fuzz examples/harbor-ferry --backend both --release --seed 42 --runs 10
```

Both runtimes print `Lina chegou ao cais 3 em 6 s` for the demo. No Roblox session is needed.

1. Construct the [graph](../../std/graph/src/lib.pr) and [translated signs](../../std/localization/src/lib.pr) once per map. Road costs are seconds. Include a separate edge for each direction of travel.
2. Keep one [state machine](../../std/state_machine/src/lib.pr) per voyage. Pass the departure ID back with any cancel callback for that same voyage. Discard callbacks when destroying the voyage.
3. Call `tick` with monotonic milliseconds before processing new input. The first update at or beyond arrival returns `Ok(true)`. A second call at the same time returns `Ok(false)`.
4. Format the sign on a state or locale change. `pt-BR` selects the Portuguese arrival row. Boarding and crossing fall back to English. `rich_message` escapes dynamic markup. The host remains responsible for filtering user-generated text.

The example uses a small graph and a full search budget. For a large map, cache routes or cap the work and handle `Err("budget")` separately from `Err("unreachable")`.
