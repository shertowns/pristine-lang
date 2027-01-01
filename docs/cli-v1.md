# Machine-readable CLI reports (`--json=v1`)

Use `--json=v1` with `check`, `verify`, `test`, linked `build`, [`explore`](models.md), [`lint` and `fuzz`](quality-tools.md). Supply one format switch. Only `lint` and `fuzz` treat plain `--json` as v1. Run these commands from the repository root with [the required tools](../CONTRIBUTING.md#tool-setup).

```sh
pristine check examples/easing.pr --json=v1
pristine test examples/daily-rewards --root-only --fail-empty --seed 42 --release --json=v1
pristine verify crates/pristine/tests/fixtures/contracts/debit.pr --json=v1
pristine lint examples/daily-rewards --json=v1
pristine fuzz examples/expense-report --seed 42 --runs 10 --json=v1
mkdir -p target
pristine build examples/reef-relay/server --client examples/reef-relay/client \
  --rojo examples/reef-relay/relay.project.json -o target/relay.rbxlx --release --json=v1
```

## Envelope & outcomes

Read one JSON object from stdout even on failure. Logs use stderr. Reject malformed or incomplete JSON. Require exit `0`, `schema_version == 1`, the expected `command` and `outcome == "ok"`. The first command returns this object.

```json
{
  "schema_version": 1,
  "compiler_version": "0.8.0",
  "command": "check",
  "inputs": {"path": "easing.pr"},
  "outcome": "ok",
  "diagnostics": [],
  "result": {"checked": true}
}
```

| Outcome | Meaning |
|---|---|
| `ok` | Succeeded (still verify test selection counts) |
| `invalid_input` | Invalid arguments, config or unloaded inputs |
| `failed` | Check, build, assertion, proof or required selection failed |
| `inconclusive` | Verification has `unknown`/`timeout` without a stronger failure |
| `incomplete` | Stalled execution or missing/inconsistent runner results |
| `tool_error` | External tool failure |

- Relative paths resolve against the project directory (primary project for linked builds) or standalone file's parent, and may use `../`. Linked checks/builds include `result.linked`, per-realm `profiles` (client disables native emission) and `output` on build.
- Inspect bundled sources with `pristine std <pkg>`. They appear as `std:<pkg>/src/lib.pr`. Literal project paths starting with `std:` carry a `./` prefix.

## Diagnostics

Branch on `code` and `facts`. Display `message` for context and `attached` for secondary diagnostics. Accept unknown fields or empty `facts`.

`file` and `span` can be null. Byte offsets `start` and `end` use a zero-based, half-open UTF-8 range. Lines and columns start at 1. Check `precision` for `exact`, `approximate` or `unavailable`. Generated Luau frames (`r-engine` and Lune) can have zero-width spans.

| Diagnostic | Fields in `facts` |
|---|---|
| `type_mismatch` | `expected`, `actual` |
| `ownership` | `binding`, `issue`, optional `prior_move` byte range |
| `effects` | `required_effects`, `declared_effects`, `required_context`, `callee_context`, `failure_context` |
| Test failure | `test_index` |

## Test selection, scheduling & replay

Tests include dependencies. Use `--root-only --fail-empty` to require a nonempty root run. Compare `selected`, `root_selected`, `completed`, `passed` and `failed` with `result.tests`. Each row identifies the index, package, root, file, name, kind, status and diagnostic index. Failing properties may include shrunk `inputs`. Seeds are decimal strings to preserve 64-bit precision.

```sh
pristine test crates/pristine/tests/fixtures/properties/seeded.pr --json=v1 --seed 42 --release
```

Expect `R0002` with `n = {"type":"int","value":2646645908401725}`. If `result.replay.supported` is true, execute `result.replay.argv` directly in the original working directory with the same tools. `--replay-fingerprint` reports `facts.issue == "stale_replay"` if sources, compiler version or settings changed.

- `--backend` selects `reference`, `r-engine` or `lune`. Native Roblox code and `--release` default to `r-engine`. Other tests default to `reference`.
- `--test-indices 0,3,5` selects increasing graph indices matching `--filter` and `--root-only`. Use `'[]'` for an empty selection.
- [`--affected`](quality-tools.md#rerun-affected-tests) reports `eligible`, `skipped`, `reason`, `cache`, `shared`, `conservative`, `always` and `require_nonempty` under `result.affected`. A full cache hit can pass `--fail-empty` with `selected == 0`. Its replay uses `--test-indices '[]'` and clears `fail_empty`.
- [`--schedule-seed U64`](quality-tools.md#find-a-lost-award) adds `result.campaign`, per-row `schedule.widths` and `schedule.choices`. On failure check `result.reduction`. A status of `requires_suite` retains whole-suite replay. `--schedule INDICES` replays one test. Expect `E0254` for invalid selection or prefix and `R0007` for a decision limit.

## Model exploration

For `explore` and `fuzz PATH --model NAME`, inspect `result.verdict`, `stats`, `failure`, `trace` and `replay.argv`. Only `exhaustive_pass` covers the entire graph. With `--require-exhaustive` a cutoff returns `outcome = "incomplete"` and a reason. See [model exploration](models.md).

## Verification

Set `PRISTINE_Z3` to the solver executable or install `z3` on `PATH`. Only explicit verification and packages with `verify = true` need the solver. An unavailable solver fails required verification even with a warm proof cache.

Check every required entry in `result.proofs`. Only `proved` satisfies `verify = true`. A `refuted` entry includes a `model`. For `unknown` and `timeout` inspect `reason.kind`. Use `rerun.argv` for Z3 or `replay.argv` for CLI-representable inputs when supported.

Inspect `normal_return_assumptions` and `runtime_checks`. Advisory `requires` narrow proofs without restricting callers. For generics, `runtime_checks.postconditions_for_verified_callers` is true when any concrete instance enforces postconditions for a verified caller. Reports deduplicate by declaration.

### Guarded updates and collection witnesses

The verifier merges flat scalar record writes across `if` and supports integer-valued maps and sets keyed by `int`, `string`, `(int, int)` and `(int, string)`. In a final conditional, tests read pre-branch state, assignments run in source order and `old` reads function entry. Only reachable arms incur obligations. Nested writes, early exits and mutable borrows in those arms remain `unknown`.

Text equality preserves literals. Missing map entries differ from zero. Proofs allow collections of any size. To reproduce a refutation the verifier tries 1, 2 and 4 entries per collection, then reports `unknown` if it needs more. Look in `model` for aggregate witnesses. See the [transition corpus](../tools/benchmarks/README.md#frozen-transition-corpus).
