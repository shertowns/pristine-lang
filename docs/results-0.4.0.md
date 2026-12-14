# Pristine 0.4.0 validation and decisions

0.4.0 ships [machine-readable feedback and replay](cli-v1.md), a [two-client linked runner](linked-runner.md) and a release optimization for transaction snapshots. The [evaluation harness](../tools/pilot/README.md) passed its controls. All 54 model trials were deferred. There are no measured agent success rates, repair costs or comparisons with Luau or 0.3.0.

## Release checks

The suite used Lune 0.11.2, Luau analyzer 0.720, Rojo 7.7.0 and Z3 5.4.1.

| Check | Result |
|---|---|
| Locked Rust workspace, including ignored tests | 383 passed in debug and 383 in release. Zero failed or ignored in either profile. |
| Formatting and Clippy | Passed with warnings denied. |
| [Generated differential suite](../crates/pristine/tests/generated_differential.rs) | 500 seeds from 20261204 through 20261703. The reference interpreter agreed with development Luau at levels 0, 1 and 2 and with release Luau on values and error codes. |
| [Diagnostics](../crates/pristine/tests/fixtures/diagnostics) | The packaged CLI accepted all 75 controls and rejected all 75 defective cases. Structured facts covered the 52 targeted cases across ownership (32), type mismatches (13) and effects (7). |
| [Seeded tests](../crates/pristine/tests/test_replay_v1.rs) | Both backends reported the same minimized seed-42 failure. Replay survived relocation and rejected changed inputs. Partial completion and malformed runner output failed. |
| Linked steering and purchase | Each ran in development and release at Luau levels 0, 1 and 2. All 12 runs passed, including strict analysis of six scripts per place. Tests covered recipient isolation, duplicate requests, denial, rollback and shutdown. |
| Offline evaluation | Four harness unit tests passed. Across six tasks and three configurations, all 18 correct controls passed. All 18 mutants passed the public example and failed their intended private check. The 72 executions recorded zero model attempts. The empty report exited unsuccessfully with 54 attempts missing. |

The pilot compares one decision expression per task in a fixed application. A separate controller must isolate the author, enforce budgets and record usage. The linked runner uses synchronous local delivery. Live Roblox scheduling, network latency, persistent storage and native execution remain unmeasured.

## Transaction snapshots

Release emission can reuse frozen, compiler-branded `Map<int,int>` and `Map<(int,int),int>` values when publishing state. Integer leaves cannot alias mutable arrays. Map writes still copy, and maps containing arrays still use recursive snapshots. [Regression tests](../crates/pristine/tests/transactions.rs) cover retained snapshots, host mutation, foreign brands, rollback and observer delivery.

The [paired benchmark](../tools/benchmarks/README.md) compares recursive snapshot publication with reuse of immutable state. The packaged compiler reproduced all six optimized scripts byte for byte.

## Scope decisions

Two regression tests document existing limits. A [verified dependency](../crates/pristine/tests/account_contracts.rs) can still leave its caller unknown. Extracting a [scalar helper from a record-valued proof](../crates/pristine/tests/verify_aggregate.rs) can do the same. Neither case counts as proved. Proof-cache hashing stays unchanged.
