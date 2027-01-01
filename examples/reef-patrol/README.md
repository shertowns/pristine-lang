# Reef patrol

Divers start on cells 0 and 11. Both head for the boat at 2. Reefs block 1 and 5.

```text
 0  #  2  3
 4  #  6  7
 8  9 10 11
```

[One flow field](src/lib.pr) guides both divers one cell per 100 ms. Each frame runs at most eight updates, discards excess whole ticks and carries the remainder. Recompute the field when the map or destination changes.

Run from the repository root with [Pristine and r-engine](../../CONTRIBUTING.md#tool-setup) on `PATH`.

```sh
pristine resolve examples/reef-patrol --offline
pristine run examples/reef-patrol demo
pristine test examples/reef-patrol --release
pristine fuzz examples/reef-patrol --seed 91 --runs 10 --backend both --release
```

After 350 ms, expect `Diver cells 9 and 2, carry 50 ms`. The long-frame property checks the budget, carry and arrival.
