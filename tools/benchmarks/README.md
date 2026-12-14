# Local release measurements

Run from the repository root with Python 3.10+, pinned Lune, Rojo 7 and Z3. Supply one or more release binaries built for the same host. For a paired measurement, use two matching versions with just the optimization under study varied.

```sh
python3 tools/benchmarks/measure.py "$BEFORE" "$AFTER" --samples 101 > first.json
python3 tools/benchmarks/measure.py "$AFTER" "$BEFORE" --samples 101 > second.json
```

Use `--full` for larger histories, verification with empty, populated and disabled caches, and the aggregate proof and mutation. This can take substantially longer. There is one discarded warm-up per compiler and case. Each successive sample reverses execution order. Keep the machine load and tool versions stable.

`purchase/N/D` seeds N prior buyers with D receipts each, then times 64 successful requests alternating between two current players. Server state setup, module loading, duplicate rejection, rollback and shutdown sit outside the timed interval. The timer includes both directions of simulated transport and checking each response. The steering case measures a two-realm build including Rojo. Compiler invocations use wall time. Transaction samples use Lune's `os.clock()`. JSON includes raw samples, medians, nearest-rank p95, units, compiler hashes, emitted script sizes and tool versions.

For purchase timings, compare `purchase/100/1` across at least two sessions. Check `purchase/0/1`, `purchase/1/100` and the steering build for regressions. These are local observations with simulated services.
