# Pristine 0.5.0 release decision

**Ready for controlled production use of the tested Roblox game-logic workflows.** Use the bundled packages, pin the CLI and toolchain, and test the linked place in Studio before rollout. The [0.5.0 release](../../../releases/tag/0.5.0) includes the verified archive and its checksum. The binary has an ad hoc signature and has not been notarized by Apple.

The checks cover the reference interpreter, emitted Luau, linked places and selected Studio integrations. For a live economy, validate concurrent servers, service limits, migration and recovery in a dedicated staging experience. The sample receipt policies have bounded histories and do not provide a complete player-data lifecycle.

## What to use

- The [40 bundled packages](../std/README.md) include collections, text, CSV, math and deterministic game systems. [Reef patrol](../examples/reef-patrol/README.md) combines simulation time, ECS and pathfinding. [Harbor ferry](../examples/harbor-ferry/README.md) combines routing, state transitions and localization.
- [Daily rewards](../examples/daily-rewards/README.md), [treasure haul](../examples/treasure-haul/README.md) and [reef relay](../examples/reef-relay/README.md) cover repeated claims, atomic awards, lost requests and client prediction. The examples use synthetic data.
- [Lint and fuzz](quality-tools.md) measure file and function LOC, cyclomatic complexity, nesting and parameters, exercise properties and compare compiler backends. [Structured reports](cli-v1.md) include exact source spans, replay arguments and stale-input checks.

## Reproducing the build

Follow the [offline procedure](production-readiness.md#reproduce-the-local-checks) at tag `0.5.0`. The release is distributed as source.

## Qualification

| Check | Result |
|---|---|
| Locked Rust workspace | 495 passed in debug and 495 in release with ignored tests enabled. Zero failures or skipped tests in either run. Formatting and Clippy with warnings denied passed. |
| Python | 12 tool tests and 6 evaluation harness tests passed. |
| Installed CLI | 65 nonempty projects including all packages, four templates, examples and the recovery fixture. Each of the reference, development Lune and release Lune profiles passed the same 167 root tests. Example and recovery locks regenerated from bundled sources. |
| Strict Luau | 182 emitted sources, zero analyzer errors or warnings. All 546 bytecode compilations passed at levels 0, 1 and 2. Roblox globals were declared for linked analysis. Studio checked the separate engine cases below. |
| Diagnostic controls | 75 valid files accepted and 75 defective files rejected at their expected byte spans. Structured repair facts for 32 ownership, 13 type and 7 effect errors. |
| Differential fuzzing | 500 consecutive seeds starting at 20261204. 108,000 generated programs × 18 inputs × 6 development and release configurations produced 11,664,000 matching comparisons. |
| Property fuzzing | 32 projects and 25 seeds per project. Each paired campaign ran 55,596 trials per backend, first reference against development, then reference against release. |
| Negative controls | The toolchain rejected an over-limit Luau function, an excessive complexity score and a deliberately failing property. The minimized failure replayed and an edited source invalidated replay. |
| [Offline evaluation](../tools/pilot/README.md) | 18 correct policies passed and 18 defective policies failed their intended private checks across 72 executions. The 54 live model trials remain deferred. No agent productivity claim follows from these controls. |



## Contracts, delivery and state

The [frozen corpus](../tools/benchmarks/README.md#frozen-transition-corpus) has 16 cases and 18 named functions. Pristine 0.4.0 proved 6, refuted 4 and returned 8 unknowns. Pristine 0.5.0 proved 10, refuted 6 and returned 2 unknowns. Both compilers passed the 10 runtime controls and triggered the 6 expected assertions on both backends. Proof caching was disabled.

The two `withdraw` wrappers over maps of records remain explicitly unsupported. Their `take` helpers prove. Treat an unknown or timeout as inconclusive. The verifier checks a concrete counterexample before reporting a refutation. The proof query is unbounded in map size, while witness reconstruction tries up to four entries per collection. A solver rerun is available even when aggregate values cannot be passed directly to `run`.

The [scripted delivery suite](linked-runner.md#replay-an-adversarial-delivery-schedule) passed 54 controls, detected 72 injected defects at the intended checkpoints and reproduced all 126 outcomes in fresh processes. It exercises both orders of competing lease completion, delayed replies, duplicate requests, ambiguous saves, restart and teardown. The runner models explicit schedules with synchronous callbacks. It does not emulate the Roblox scheduler or network.

The [snapshot optimization](benchmarks/publication-0.5.0.md) avoids repeated traversal of unchanged state.

## Studio evidence and limits

The [Studio fixtures](../tools/studio/README.md) use separate local Play and disposable published environments.

- Real Play exposed a startup race in `ReplicatedFirst`. The linked client now waits for its required endpoints with a shared 30-second budget before initialization. Both installed development and release purchase places ran with one client and real RemoteEvents. Each produced six expected receipts, a balance of two coins and two purchases. The separate Lune tests check two-client isolation.
- Local steering accepted revisions 21 and 22 with the expected vehicle pivots. The native HUD showed its labels, responded to hover and closed on click. The keyed scoreboard replaced the stale score. The three rebuilt place files matched the Studio-tested files byte for byte.
- In the approved disposable experience, the installed recovery module used real DataStore calls in Studio Edit. It preserved metadata, confirmed a committed award after a discarded response, handled retries and conflicting amounts, and refused to replace corrupt data. Two fresh module instances ran in **one Studio process**. Across three integration runs, all six unique temporary keys were removed and independently read back as absent with caching disabled. The namespace and [version history](https://create.roblox.com/docs/cloud-services/data-stores/versioning-listing-and-caching#versioning) may remain.

No live multiplayer load, independent production servers, prolonged outages, other host platforms or public deployment were qualified.
