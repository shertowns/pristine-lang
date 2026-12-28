# Pristine 0.6.0 release decision

**Use 0.6.0 for the tested Roblox game workflows.** Before enabling a live economy, test the destination experience's products, storage limits, migrations, multi-server takeover and recovery.

## What was exercised

The [release checks](production-readiness.md#acceptance-criteria) use failure cases from [daily rewards](../examples/daily-rewards/README.md#connecting-these-rules-to-roblox). The [13 Roblox packages](../std/README.md) include six for servers, four for clients and three shared by both realms.

| Game workflow | Pristine implementation | Failure checked |
|---|---|---|
| Load, renew and save a player's data | [Profiles and bounded schemas](roblox-profiles.md) | Stale reads, expired ownership, a departure during a save and recovery after a lost reply |
| Grant a developer product | [Commerce](../std/roblox/commerce/src/lib.pr) | Delivery before load, replay after losing a commit response and a conflicting price |
| Show the right state to each player | [Replication](roblox-replication.md) and [prediction](roblox-prediction.md) | Readiness before load, drops, reordering, corrections and commands from an old session |
| Follow players, characters and tagged instances | [Lifecycle and entities](roblox-lifecycle.md) | Respawn, removal, replacement and stale callbacks |
| Bind input and update the HUD | [Input](roblox-input.md) and [UI](roblox-ui.md) | Repeated input, screen replacement, resizing and stale click handlers |

## Studio

In Studio Edit on a disposable published experience, [the profile probe](../tools/studio/README.md#session-and-purchase-recovery) used one synthetic key in a fresh scope. Two instances of the release module made five commits. An overlapping claim was rejected. Two successful writes had their replies deliberately dropped. Fresh reads confirmed the grant and the recovery claim. The balance went from zero to nine to twelve. Receipt replay gave no extra credits, and a conflicting price was rejected. The probe checked the lease generations, user association and metadata, removed the test entry and verified absence. A separate uncached read also found no value. Roblox can retain version history.

The storage test used two modules in one process. It did not run two independent Roblox servers. The score service, product delivery, prompts and pass queries used controlled service responses. No Robux changed hands. No experience was published or reconfigured.

## Installed compiler

Use the [offline commands](production-readiness.md#reproduce-the-local-checks) with Rust, Python, Lune 0.11.2, Luau 0.720, Rojo 7.7.0 and Z3 5.4.1. The [binding catalog](../crates/pristine/bindings/README.md) reproduced from the pinned Studio 751 dump. The [qualification report](benchmarks/qualification-0.6.0.json) records seeds, test counts, model statistics and schedule digests.

| Check | Result |
|---|---|
| Workspace | 627 tests passed in debug and 627 in release, including ignored tests. Zero failures and zero skipped. Formatting and Clippy with warnings denied passed. The Python tool and policy suites passed 13 and 6 tests. |
| Pristine lint | With `--include-tests`, the 13 Roblox packages contained 2,339 code lines. They passed the default limits with a maximum cyclomatic complexity of 10. |
| Installed archive | 79 nonempty projects, including 53 bundled packages, four templates, examples and two recovery fixtures. 200 root tests passed in each of the interpreter, development Luau and release Luau. Rebuilding the example and recovery locks reproduced the checked-in bytes. |
| Upgrade from 0.5.0 | All 14 example projects from that tag passed on the interpreter and release Luau. [Refreshing the locks](../CHANGELOG.md#upgrading-from-050) changed only the `ecs` hash in Reef Patrol and the `netcode` hash in Reef Relay's client and server. Four isolated projects confirmed that `leases` also needs a refresh and `arrays` keeps its old hash. All 18 passed offline resolution after the upgrade. |
| Emission | 214 sources passed strict Luau analysis with no errors or warnings. 642 bytecode compilations passed across optimization levels 0, 1 and 2. Linked analysis declared engine globals. Native behavior was checked separately. |
| Diagnostics | 75 valid controls accepted and 75 invalid variants rejected at the expected spans. Repair facts covered 32 ownership, 13 type and 7 effect errors. |
| Differential fuzzing | 1,000 consecutive seeds from 20261228. All 216,000 generated programs × 18 inputs × 6 configurations matched across 23,328,000 comparisons. |
| Properties | 32 projects and 50 seeds each. Each campaign ran 111,198 trials per backend, first reference against development, then reference against release. |
| Integration | Six linked runs covered [Dive Steering](../examples/dive-steering/README.md) and both [Reef Relay](../examples/reef-relay/README.md) delivery modes. The queued relay produced the same schedule digest at development level 0 and release level 2. |
| Reproduction | A five-action failure reduced to `[0, 1, 1]` and replayed. Affected selection skipped both unchanged tests and reran just the dependent test after an edit. Timer schedules, stale replays, complexity rejection and the Luau locals limit have separate controls. |

### Models and contracts

[Exhaustive exploration](models.md) finished for the [chest recovery model](../examples/treasure-haul/src/recovery.pr). The result applies to its declared initial state, actions and invariants. Fuzz samples and bounded cutoffs carry no claim of exhaustiveness.

| Model | States | Transitions | Maximum depth |
|---|---:|---:|---:|
| Treasure Haul chest recovery | 110 | 472 | 7 |

The [frozen transition corpus](benchmarks/field-0.6.0.json) has 18 named functions. With proof caching disabled, 0.4.0 proved 6, refuted 4 and returned 8 unknowns. Both 0.5.0 and 0.6.0 proved 10, refuted 6 and returned 2 unknowns. The 0.4.0 baseline and the 0.6.0 candidate passed the 10 runtime controls and rejected the six expected assertion failures on both backends. Both `withdraw` wrappers over maps of records remain unsupported. Their `take` helpers prove. Counterexamples include solver reruns. Aggregate witnesses do not support direct CLI execution.

The [delivery and policy results](benchmarks/controls-0.6.0.json) cover 54 matching linked schedules, 72 detected faults and 126 fresh replays. The [offline policy harness](../tools/pilot/README.md) passed 18 controls and rejected 18 deliberately defective policies across 72 executions. No human evaluation was run.

### Build measurements

The [paired benchmark](../tools/benchmarks/README.md#paired-publication-measurement) compares a release build of [Dive Steering](../examples/dive-steering) with 0.5.0. Each session discards one warm-up and alternates the order for 101 samples per compiler. The timings include starting the CLI and running Rojo.

At 0.6.0 the compiler validates each reviewed declaration once and resolves inherited bindings on demand. All 871 adapter rows remained byte-identical. In two sessions, the median build times differed by less than 0.5% and the three simulated purchase controls differed by less than 2.4%. These results do not estimate Roblox service latency or server capacity.

## Release limits

The workspace suites exercise source builds and the installed compiler. Test coverage includes lease expiry during saves, interrupted purchases, lost acknowledgments, stale subscriptions and replay identity. The [recovery probe](../tools/studio/profile-recovery.luau) uses a fresh random scope on each generation.

Sustained production load and actual payments require separate validation. Persist awards before displaying them as final. Rankings may lag. A profile holds at most 1,024 purchase IDs and may reach its encoded size limit sooner. Review [session recovery and receipt decisions](roblox-profiles.md#recovery-and-receipts) before enabling persistence or purchases.
