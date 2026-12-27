# Machine-readable CLI reports

Pristine supports `--json=v1` on `check`, `verify`, `test`, linked `build`, [`explore`](models.md), [`lint` and `fuzz`](quality-tools.md). Use exactly one format switch. Existing text and `--json` invocations retain their previous formats.

```sh
pristine check main.pr --json=v1
pristine test app --root-only --fail-empty --seed 42 --release --json=v1
pristine verify main.pr --json=v1
pristine lint examples/daily-rewards --json=v1
pristine fuzz examples/expense-report --seed 42 --runs 10 --json=v1
pristine build server --client client --rojo game.project.json -o game.rbxlx --release --json=v1
```

## Consuming a result

Read one JSON object from stdout even on a nonzero exit. Send logs to stderr. Require a zero exit, `schema_version == 1`, the expected `command`, and `outcome == "ok"`. Treat missing, truncated, malformed or unexpected results as failures. A successful standalone check looks like this.

```json
{
  "schema_version": 1,
  "compiler_version": "0.5.0",
  "command": "check",
  "inputs": {"path": "main.pr"},
  "outcome": "ok",
  "diagnostics": [],
  "result": {"checked": true}
}
```

| Outcome | Meaning |
|---|---|
| `ok` | Command completed successfully. Check test selection as well. |
| `invalid_input` | Arguments, configuration or inputs could not be loaded. |
| `failed` | A check, build, assertion, proof or required selection failed. |
| `inconclusive` | Verification includes an unknown result or timeout without a stronger failure. |
| `incomplete` | Execution stalled, or the runner returned missing or inconsistent results. |
| `tool_error` | An external tool could not run successfully. |

Use the input directory for a project, or the file's parent for a standalone source, as the base for relative paths. For linked builds, this is the primary project. Paths may refer to a sibling using `../`. `inputs` also records the client and Rojo paths if applicable. A successful linked check or build reports `result.linked` and resolved per-realm `profiles`. A build includes `output`. The client profile disables native emission.

Bundled sources have stable identifiers such as `std:arrays/src/lib.pr`. Use `pristine std arrays` to read that exact source. A project file whose name literally starts with `std:` has a leading `./` in the report.

## Diagnostics

Use `code` and `facts` to decide on a repair. Keep `message` for context. A diagnostic can have `attached` secondary diagnostics. The `file` and `span` may be null. Span `start` and `end` are zero-based, half-open UTF-8 byte offsets. Line and character column are one-based. Respect `precision` values `exact`, `approximate` and `unavailable`. Generated Lune frames can map to a statement with a zero-width span.

- `facts.kind == "type_mismatch"` includes source-level `expected` and `actual` types.
- `ownership` includes the `binding`, `issue` and an optional `prior_move` byte range.
- `effects` includes `required_effects`, `declared_effects`, `required_context`, `callee_context` and `failure_context`. A capability diagnostic can name the required capability.
- For test failures, `facts.test_index` identifies the original test. Tool and selection errors carry their own fields. Allow empty facts and additional fields.

## Test selection and replay

Tests include dependencies by default. `--filter` matches substrings. The flags `--root-only` and `--fail-empty` combine to require a nonempty root selection. Without the latter, an empty selection can succeed. Check the identities under `result.tests` and compare `selected`, `root_selected`, `completed`, `passed` and `failed`. Stalled or unrun tests do not count as completed.

Rows carry a graph-wide `index`, `package` (null for a file), `root`, `file`, `name`, `kind` and `status`. Use `diagnostic_index` to look up failures in the top-level array. A failed property can include minimized `inputs` keyed by parameter with typed values. The seed is a decimal string so all 64 bits survive a JSON round trip.

```sh
pristine test crates/pristine/tests/fixtures/properties/seeded.pr --json=v1 --seed 42 --release
```

This example deliberately fails. Expect code `R0002` and input `n` equal to `{"type":"int","value":2646645908401725}`. To repeat it, execute `result.replay.argv` as an argument vector in the original working directory when `supported` is true. The vector includes the program name. Use the same trusted executable and tool versions. A moved project can supply its new input path. Seeded replay reruns the selection, including shrinking. It checks the source, compiler version and resolved settings against `--replay-fingerprint`. Changed inputs yield `facts.issue == "stale_replay"` if loading and checking still succeed. External tool versions and environmental side effects must be controlled separately.

`--test-indices 0,3,5` selects strictly increasing graph indices. Each must also match the filter and root setting. Use `'[]'` for an empty selection. The indices are specific to the checked graph.

`--affected` adds a [local selection report](quality-tools.md#rerun-affected-tests) in `result.affected`. `eligible` counts matches before caching, `skipped` counts previously passing cases, and `selected` at the result level counts actual executions. `reason` can be `missing`, `corrupt`, `invalidated`, `changed`, `unchanged`, `disabled`, `unknown` or `unavailable`. `cache` reports `saved`, `hit`, `unchanged` on error, `disabled` or `unavailable`. `shared` counts tests grouped for shared state, `conservative` counts whole-source dependencies and `always` counts cases that must run even on a cache hit. These counts can overlap.

`require_nonempty` records whether `--fail-empty` was requested for the eligible set. A cached nonempty set can have zero executions. The corresponding guarded replay selects `--test-indices '[]'` with `fail_empty = false` and needs no cache.

With `--schedule-seed U64 [--schedule-runs N]`, `result.campaign` counts suites, and `result.tests` describes the last attempted suite. Each row includes `schedule.widths` and `schedule.choices`. `--schedule INDICES` replays a prefix for exactly one selected test. `E0254` reports an invalid selection or prefix. A decision limit yields `R0007`.

When reduction succeeds, `result.reduction` includes the original choices, the reduced `prefix`, `attempts`, `limited` and `seed_replay`. The primary `result.replay` carries the reduced command and its own fingerprint. The top-level result fingerprint identifies the last seeded run. If isolation fails, `status = "requires_suite"` leaves the original replay intact. See [the worked example](quality-tools.md#find-a-lost-award).

## Model exploration

For `explore` and `fuzz PATH --model NAME`, inspect `result.verdict` and `result.stats`. Only `exhaustive_pass` covers the entire reachable graph. A `bounded_pass` includes `reason` and returns `outcome = "incomplete"` if `--require-exhaustive` was requested. A counterexample includes the failing phase, code and ID in `result.failure`, the shortest or reduced action sequence in `result.trace` and a guarded `result.replay.argv`. See [model limits and independent Luau confirmation](models.md).

## Verification

Inspect every required function in `result.proofs`. Only `proved` satisfies a proof requirement. `refuted` includes a model. `unknown` and `timeout` are inconclusive. Use `reason.kind` to distinguish a counterexample, unsupported theory, timeout, invalid configuration, solver error or other unknown result. An early package verification failure can stop enumeration.

Read `normal_return_assumptions` and `runtime_checks` alongside the status. Advisory preconditions can limit a proof's domain while executable code still accepts other inputs. A `rerun.argv` invokes the verifier again. For a refutation, `replay.argv` invokes `run` on the model inputs only when the CLI can represent them. A successful execution can still return a value violating the postcondition. Unsupported witness execution has `supported: false` and null arguments.

For a generic dependency, `runtime_checks.postconditions_for_verified_callers` is true if any concrete instance checks those clauses on return to a verified caller. The template can still have an unknown proof status. Multiple instances enforcing the same clauses appear once in the caller's `normal_return_assumptions`. Two declarations in different files remain distinct.

### Guarded updates and collection witnesses

The source verifier can merge flat scalar record writes across an `if`. On integer-valued maps and sets it supports keys of type `int`, `string`, `(int, int)` and `(int, string)`, including tuple parameters. A final collection conditional can assign fields and return a value. Conditions use the state before either arm executes, assignments within an arm run in source order, and `old` always refers to function entry. Arithmetic and assertion obligations apply only to reachable arms. Nested writes, early exits and calls that borrow mutable arguments in the new arms remain inconclusive.

Text equality and membership preserve literal identity. Unconstrained text in a model is one representative of an equality class. A missing map cell differs from a cell containing zero. The proof query has no finite-entry limit. After a violating result, the verifier tries to construct an input with up to 1, 2 and then 4 entries per collection and executes the original function with that input. A violation needing more support is `unknown`. Aggregate witnesses appear in `model` even when the CLI cannot accept them as `run` arguments.

Use [the frozen cases](../tools/benchmarks/README.md#frozen-transition-corpus) to compare both runtimes and every expected proof status. The `take` helpers prove their record transitions. Both `withdraw` wrappers over maps of records remain unsupported.
