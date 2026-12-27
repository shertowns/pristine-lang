# Local release measurements

Run from the repository root with Python 3.10+, pinned Lune, Rojo 7 and Z3. Supply one or more release binaries built for the same host. For a paired measurement, use two matching versions with just the optimization under study varied.

```sh
python3 tools/benchmarks/measure.py "$BEFORE" "$AFTER" --samples 101 > first.json
python3 tools/benchmarks/measure.py "$AFTER" "$BEFORE" --samples 101 > second.json
```

Use `--full` for larger histories, verification with empty, populated and disabled caches, and the aggregate proof and mutation. This can take substantially longer. There is one discarded warm-up per compiler and case. Each successive sample reverses execution order. Keep the machine load and tool versions stable.

`purchase/N/D` seeds N prior buyers with D receipts each, then times 64 successful requests alternating between two current players. Server state setup, module loading, duplicate rejection, rollback and shutdown sit outside the timed interval. The timer includes both directions of simulated transport and checking each response. The steering case measures a two-realm build including Rojo. Compiler invocations use wall time. Transaction samples use Lune's `os.clock()`. JSON includes raw samples, medians, nearest-rank p95, units, compiler hashes, emitted script sizes and tool versions.

For purchase timings, compare `purchase/100/1` across at least two sessions. Check `purchase/0/1`, `purchase/1/100` and the steering build for regressions. These are local observations with simulated services.

The [0.6.0 comparison](../../docs/results-0.6.0.md#build-measurements) uses the 0.5.0 binary as the baseline. Compare the compilers within each session to account for changes in machine load.

## Frozen transition corpus

See the [0.6.0 results](../../docs/results-0.6.0.md#models-and-contracts) for [per-function verdicts and counterexamples](../../docs/benchmarks/field-0.6.0.json). The [0.5.0 results](../../docs/results-0.5.0.md#contracts-delivery-and-state) use the same corpus.

Use the release executable built from tag `0.4.0` and a candidate executable on the same host.

```sh
python3 tools/benchmarks/field.py "$BASELINE" target/evidence/tag --baseline
python3 tools/benchmarks/field.py "$CANDIDATE" target/evidence/candidate
```

[The case manifest](../../crates/pristine/tests/fixtures/field/cases.json) pins the sources, test identities and expected verdict for each named function. Use a fresh directory per run. Both runs require 10 passing controls and 6 assertion failures on the reference runtime and on release Luau at level 2. Each saves the exact v1 reports and checks that tool fingerprints are unchanged at the end.

The harness checks the compiler version, root test selection, profile and completion counts. It requires the same advisory contract settings and normal-return assumptions in both builds. A refutation must include a counterexample and a postcondition failure. These aggregate inputs have no direct CLI invocation, so each report offers a solver rerun and marks execution by `run` as unsupported. Only an unsupported construct counts toward the expected unknowns. A missing tool, timeout or incomplete test run fails the comparison.

The separate [lease fixture](../../crates/pristine/tests/fixtures/delivery/lease.pr) exercises expired work, duplicate completions and reuse of the same worker identity. [Delivery cases](../../crates/pristine/tests/fixtures/delivery/schedules.json) pin the order, event IDs, expected values and first failing checkpoints for injected defects. These stay outside the 18-function count.

For the initial publication traversal count, emit each of `profile.pr`, `flat.pr`, `fast.pr` and `split_profile.pr` in [publication](publication) with `--release` and pass the emitted file to `tools/.bin/lune run tools/benchmarks/publication/inspect.luau FILE`. The two invocations of each program use separate instances for instrumentation and timings. The split publication is a comparison only. It cannot provide an atomic update across both fields.

## Linked fault controls

Run `python3 tools/benchmarks/delivery.py target/release/pristine target/delivery` to rebuild both realms with the frozen independent lease transition. The command checks the reference transitions, all six generated profiles, every expected observation, the designated first failure of each defect, and a fresh replay for each result. Keep the output directory to reuse the recorded absolute argument vectors. See [the script API and replay example](../../docs/linked-runner.md#replay-an-adversarial-delivery-schedule).

## Paired publication measurement

Build two release binaries from the same source with only the eligibility check in `emit/module.rs` varied. The [measured comparison](../../docs/benchmarks/publication-0.5.0.md) uses the original recursive traversal as the baseline.

```sh
python3 tools/benchmarks/publication.py "$BEFORE" "$AFTER" target/evidence/publication --samples 101
```

The harness assembles `change.pr` and `server.pr` with `profile.pr`, builds both linked projects and runs two paired sessions with opposite starting orders. `inputs.json` includes compiler and tool hashes and emitted sizes. Session files include raw timings and separate traversal counters. Inspect `decision.json` for the [admission criteria](../../docs/production-readiness.md#acceptance-criteria). Short samples are smoke runs. Timing thresholds are specific to a quiet local host and stay outside shared CI.
