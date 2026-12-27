# Reef patrol

Two divers share a route to the boat. Cells use row-major IDs. The reef blocks cells 1 and 5.

```text
 0  #  2  3
 4  #  6  7
 8  9 10 11
```

The divers start at 0 and 11. The boat is at 2. [The example](src/lib.pr) computes one flow field, stores positions by entity, then moves both divers one cell per 100 ms. At most eight updates run per frame. Elapsed time beyond the cap drops whole ticks and carries the fractional remainder. In a continuous game, keep the world and component store between frames and recompute the field only when the map or destination changes.

Run from the repository root with [Pristine and Lune](../../README.md#tool-setup) on `PATH`.

```sh
pristine resolve examples/reef-patrol --offline
pristine run examples/reef-patrol demo
pristine test examples/reef-patrol --release
pristine fuzz examples/reef-patrol --seed 91 --runs 10 --backend both --release
```

The preview prints `Diver cells 9 and 2, carry 50 ms`. The two backends agree on 350 ms worth of movement. The long-frame property checks the budget, the remaining milliseconds and arrival at the boat.
