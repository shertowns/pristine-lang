# Acceptance tests

Run commands from the repository root. To exercise the compiler and interpreter without Roblox tools, start with the CLI suite. It checks, among other cases, that `debit(11, 10)` returns `1` and that an invalid argument is rejected.

```sh
cargo test --locked -p pristine --test cli
```

## Reproduce the release checks

The full Rust workspace suite also runs generated Luau, analyzes it, builds Roblox places, and invokes Z3. Install Rust/Cargo, Git, Rojo 7 and Z3. The 0.1.0 release was checked with Rust 1.99.1 and Rojo 7.7.0. Install the pinned Lune and Luau analyzer binaries once using the setup scripts. Both scripts accept a previously downloaded archive and verify its checksum.

```sh
sh tools/setup-lune.sh
sh tools/setup-luau-analyze.sh
cargo test --locked --release --workspace -- --include-ignored
```

The `0.1.0` tag passed 250 tests with that release command. `--include-ignored` includes the opt-in backend tests. Once the dependencies and tools are installed, Cargo accepts `--offline`. For the formal checks, put Lean and Lake 4.24.0 on `PATH` and use Python 3 for the replay.

```sh
./formal/check.sh
./formal/check-projection.py
```

## Run a specific case

Each linked Rust file is a Cargo test target. For example, these commands exercise the scope scheduler and the generated two-realm steering place, respectively.

```sh
cargo test --locked --release -p pristine --test structured race_waves_agree_at_each_optimization_level
cargo test --locked --release -p pristine --test dive_steering two_client_steering_and_atomic_place_validation
```

| Behavior | What a passing run establishes | Test targets |
| --- | --- | --- |
| Pure source and Luau agree | Seeded functions return the same values. Numeric fixtures check exact-integer boundaries and wrapping 32-bit multiplication across Luau optimization levels. A rejected source fixture must match the expected diagnostic and byte span, and its paired control must compile. | [Differential execution](../crates/pristine/tests/generated_differential.rs), [numeric boundaries](../crates/pristine/tests/numeric_source.rs), [diagnostics](../crates/pristine/tests/diagnostic_fixtures.rs) |
| Authority and ownership survive a package boundary | A consumer needs DataStore authority to invoke an installer directly, through a generic, or through a trait object. Cleanup still releases the remaining owners after a finalizer panics. | [Installers](../crates/pristine/tests/installer.rs), [resources](../crates/pristine/tests/resources.rs) |
| Scoped work drains before delivery | An earlier scheduler step wins a race. Ties use source order. A cancelled task held inside an engine operation waits for that operation to return and unwinds before a subsequent source write. | [Structured tasks](../crates/pristine/tests/structured.rs), [engine calls](../crates/pristine/tests/engine_source.rs), [shutdown and placement](../crates/pristine/tests/placement.rs) |
| Player sessions survive departure and rejoin | A departure during a held load yields zero publications and saves. A successor can see progress `84` saved by its predecessor while the mock cache still holds `19`. A stale holder cannot overwrite a successor after lease loss. | [Generated coordinator](../crates/pristine/tests/session_project.rs), [lifecycle schedules](../crates/pristine/tests/fixtures/sessions/source_decisions.luau), [lease schedules](../crates/pristine/tests/fixtures/sessions/schedules.luau) |
| Proofs and release checks detect a wrong debit | With buyer `100`, bystander `80` and price `10`, the control returns balances `90` and `80`. The wrong-buyer mutation violates both clauses. An increment with only an advisory precondition still raises `R0001` at `MAX_INT`. | [Account contracts](../crates/pristine/tests/account_contracts.rs), [release checks](../crates/pristine/tests/release_checks.rs), [API compatibility](../crates/pristine/tests/guarantee_diff.rs) |
| Remote delivery and store confirmation | Malformed frames fail validation. A denied atom purchase publishes nothing. A retry of a durably committed purchase after a lost reply gives the recorded outcome on a fresh server. Promoting the current schema lock still protects older wallet decoders. | [Wire codecs](../crates/pristine/tests/remote.rs), [bound purchase handlers](../crates/pristine/tests/serve.rs), [schema compatibility](../crates/pristine/tests/store.rs), [marketplace and promos](../crates/pristine/tests/payments.rs) |
| Linked gameplay uses the right player and realm | Two clients send different hull trails. The simulated wall stops the first hull, and only its originating client receives that correction. An invalid layout leaves the previous place intact. | [Steering place](../crates/pristine/tests/dive_steering.rs), [source and layout](../examples/dive-steering/README.md) |
| Client UI and optional services | A reordered row keeps its input connection. Removing the row disconnects it. Reactive `mount_state` updates styled controls and `UIStroke` rims in place on hover/press/click and releases every instance, connection, and atom watcher on disposal. Dump-driven client properties enforce read-only/security/effect checks and round-trip against real `@lune/roblox` instances. Two attempts at one store transformation produce one analytics event after confirmation. | [UI](../crates/pristine/tests/ui.rs), [client adapter](../crates/pristine/tests/client_adapter.rs), [analytics and reviewed adapters](../crates/pristine/tests/adapters.rs) |
| Host boundaries, configs and native defaults | Saved ABI snapshots detect export, field and binding drift. Decoders validate plain Luau inputs and normalize signed integer zero. Factories and module configs materialize native Roblox datatypes and enum items while preserving shared native leaf identity within one materialization. | [Host ABI](../crates/pristine/tests/host_abi.rs), [decoders](../crates/pristine/tests/host_decoder.rs), [factories and configs](../crates/pristine/tests/host_factory.rs), [native identity](../crates/pristine/tests/factory_identity.rs), [Roblox enums](../crates/pristine/tests/roblox_enums.rs) |

The formal suite compares example traces and audits theorem assumptions. The source replay separately compares disposition and cleanup observations across the interpreter, Luau and Lean. The debit evaluation has its own eight-case oracle for Pristine and roblox-ts. Roblox place tests here use local simulated services; set `PRISTINE_PROFILE_STORE_DIR` to additionally replay the interop suite against an installed `@rbxts/profile-store` 1.0.3 package. [Kernel proofs](../formal/README.md) · [Scope-close assumptions](../formal/Scheduler.md) · [Replay subset](../formal/SequentialReplay.md) · [Paired debit evaluation](../evaluation/debit/README.md)
