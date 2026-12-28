# Local release measurements

Run from the repository root with Python 3.10+, pinned Lune, Rojo 7 and Z3. Build both compilers for the same host. Change only the optimization you want to measure.

```sh
python3 tools/benchmarks/measure.py "$BEFORE" "$AFTER" --samples 101 > first.json
python3 tools/benchmarks/measure.py "$AFTER" "$BEFORE" --samples 101 > second.json
```

`--full` adds larger histories, verification cache modes and aggregate proofs. The runner discards one warm-up per compiler and case, then alternates compiler order. JSON records samples, medians, nearest-rank p95, units, compiler hashes, emitted sizes and tool versions.

`purchase/N/D` seeds `N` buyers with `D` receipts each. It times 64 alternating requests across two players using `os.clock()`. This includes simulated transport and excludes setup and shutdown. Compare `purchase/100/1` across two or more sessions. Check `purchase/0/1`, `purchase/1/100` and `steering` (linked Rojo build time) for regressions. These timings describe the local host.

## Frozen transition corpus

Build [the fixed baseline](../../docs/production-readiness.md#full-offline-release-suite) and candidate on the same host. Set `CANDIDATE` to your new binary. Use fresh output directories.

```sh
python3 tools/benchmarks/field.py "$BASELINE" target/evidence/tag --baseline
python3 tools/benchmarks/field.py "$CANDIDATE" target/evidence/candidate
```

[The corpus](../../crates/pristine/tests/fixtures/field/cases.json) fixes the verdicts for 18 functions.

| Compiler | Proved | Refuted | Unknown |
|---|---:|---:|---:|
| Baseline | 6 | 4 | 8 |
| Candidate | 10 | 6 | 2 |

The two map-of-records `withdraw` wrappers stay unknown. Both builds must pass 10 runtime controls and trigger 6 expected failures on the reference runtime and release Luau (`-O2`). Keep tool hashes stable and rerun the solver for aggregate refutations. [Lease](../../crates/pristine/tests/fixtures/delivery/lease.pr) and [delivery](../../crates/pristine/tests/fixtures/delivery/schedules.json) cases run separately.

To count traversals, emit a [publication fixture](publication) with `--release` and run `tools/.bin/lune run tools/benchmarks/publication/inspect.luau FILE`. `split_profile.pr` updates fields separately and serves only as a comparison.

## Linked fault controls

```sh
python3 tools/benchmarks/delivery.py target/release/pristine target/delivery
```

This rebuilds both realms under six optimization profiles and checks transitions, observations and the first expected failure for each defect. Keep the output directory to reuse [recorded replays](../../docs/linked-runner.md#replay-an-adversarial-delivery-schedule).

## Paired publication measurement

Build two release binaries from the same source. Vary only the eligibility check in `emit/module.rs`.

```sh
python3 tools/benchmarks/publication.py "$BEFORE" "$AFTER" target/evidence/publication --samples 101
```

The runner assembles `change.pr`, `server.pr` and `profile.pr` and reverses the order in the second session. Keep `inputs.json`, `session-*.json` and `decision.json`. Run on a stable host outside shared CI.

For both sessions require at least 101 samples, no unchanged entries and fewer than 20 edges on `profile/100` and `profile/2000`. Check for at least 5× median speedup on `profile/2000` and 10% on `linked/100`. Reject p95 regressions over 5%.
