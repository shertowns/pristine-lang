# Production readiness

Pristine targets game logic that can be run in a reference interpreter, emitted to strict Luau and linked into a Roblox place. See the [0.6.0 decision and evidence](results-0.6.0.md) for the qualified workflows and remaining limits.

## Acceptance criteria

1. Preserve the [frozen transition corpus](../tools/benchmarks/README.md#frozen-transition-corpus) from 0.4.0. In the baseline 6 functions proved, 4 refuted and 8 were unsupported. The target is 10, 6 and 2 respectively. Record-valued map wrappers stay explicit unknowns. Require a reproduced violation for every refutation and reject contradictory preconditions.
2. Run the independent lease case and two-client schedules with a deadline, checked inputs, replayable ordered observations, explicit shutdown and negative controls. Check development and release at optimization levels 0, 1 and 2. A wrong recipient, duplicate mutation or incomplete execution blocks release.
3. Ship offline, importable game packages with typed state, caller-supplied time and deterministic seeds. Check boundary cases, sequences of operations and cross-package examples on both runtimes. Keep external effects in realm-specific adapters.
4. Check recovery after a failed or ambiguous save, repeat delivery and reload. Keep simulated service outcomes separate from tested Studio behavior. Only use temporary, unique keys in a disposable, approved experience with Studio API access. Bypass read caches when checking a write and cleanup.
5. Require isolation of mutable descendants, observer order, rollback and old snapshots before admitting a publication optimization. Compare matched builds with reversed starting order, 101 samples per session and separate traversal counters. Require at least 5x at 2,000 entries and 10% at 100 in a linked workload, with no repeatable p95 regression over 5% in controls. Keep machine-specific performance out of CI.
6. Run locked workspace tests including ignored cases in both profiles, Clippy, formatting, strict Luau analysis, deterministic differential and property fuzzing, offline controls and independent review. Publish the exact scope, outstanding failures and untested behavior with the decision.
7. Exercise both entry points and the shared protocol in [Reef Relay](../examples/reef-relay/README.md). Compare queued two-client event digests across development and release. Require a clean shutdown with no pending deliveries.
8. Require exhaustive exploration of the [chest recovery model](../examples/treasure-haul/src/recovery.pr). Reproduce the same reduced failures, schedule choices and affected selections on a fresh install. Keep a full test run independent of the affected-test cache.
9. Check realm placement, transitive capabilities and test isolation. For example, `std = "roblox/profile"` resolves to `std:roblox/profile` in a lockfile and `server/std/roblox/profile` in a linked place. Check startup effects and deferred callbacks. Release places must exclude test services.
10. Test stale writers, receipt redelivery, malformed saves and capacity limits while an autosave is pending. A failed grant must leave the receipt pending. Check cleanup on respawn, departure and shutdown, and exercise slow clients, early readiness and resynchronization after overflow.

## Library design references

The synthetic examples cover purchases delivered before profile loading, saves with lost replies and callbacks that outlive a session.

- [RbxUtil](https://github.com/Sleitnick/RbxUtil) and [Ripple](https://github.com/littensy/ripple) motivate lifecycle, signals, interpolation and spring behavior. Use existing scoped connections for native callbacks.
- [Jecs](https://github.com/Ukendio/jecs) motivates entity identity, component storage and deterministic iteration. Keep handles valid across slot reuse.
- [Zap](https://github.com/red-blox/zap) and [Charm](https://github.com/littensy/charm) motivate typed wire boundaries and observable state. Keep transport scheduling outside the pure update functions.
- [ProfileStore](https://github.com/MadStudioRoblox/ProfileStore) motivates session ownership. Follow Roblox's [DataStore update](https://create.roblox.com/docs/cloud-services/data-stores) and [verification read](https://create.roblox.com/docs/cloud-services/data-stores/versioning-listing-and-caching#disable-caching) guidance.
- [run-in-roblox](https://github.com/rojo-rbx/run-in-roblox) illustrates a command-line handoff into Studio. Keep local builds reproducible and make entry into a cloud-backed integration test explicit.
- Blood's [providers](https://github.com/anomalyco/blood/blob/dev/docs/guide/effects.md), [testing](https://github.com/anomalyco/blood/blob/dev/docs/guide/testing.md) and [verification](https://github.com/anomalyco/blood/blob/dev/pkg/verify/README.md) informed Pristine's isolated test services and trace exploration. Pristine keeps Luau garbage collection and uses scoped cleanup for engine resources.
- The Roblox [purchase persistence guide](https://create.roblox.com/docs/cloud-services/data-stores/player-data-purchasing), [MarketplaceService reference](https://create.roblox.com/docs/reference/engine/classes/MarketplaceService), [Input Action System](https://create.roblox.com/docs/input/input-action-system) and [remote event model](https://create.roblox.com/docs/scripting/events/remote) describe the engine interfaces. Prediction covers application commands and authoritative state. Games control physics and place settings.

## Reproduce the local checks

Run from the repository root in Bash or Zsh. Use Rust with rustfmt and Clippy, a C toolchain and Python 3.10 or later. Put Rojo 7 and Z3 on `PATH`. See the [tool versions used for 0.6.0](results-0.6.0.md#installed-compiler).

Before going offline, fetch the locked dependencies and install [Lune](../tools/setup-lune.sh) and [both Luau tools](../tools/setup-luau-analyze.sh). The setup scripts verify their downloads and install into `tools/.bin`.

```sh
cargo fetch --locked
tools/setup-lune.sh
tools/setup-luau-analyze.sh
export PATH="$PWD/tools/.bin:$PATH"
```

### Check an installed compiler

For a quick check, build the compiler and run the installed suite with one seed. This also runs the linked examples, analyzes strict Luau and compiles bytecode at three optimization levels. The suite copies the executable to a temporary directory. It leaves Studio and Roblox services untouched.

Cargo's `--offline` controls dependency access. The [build script selects the Roblox catalogs separately](../crates/pristine/bindings/README.md#choosing-a-catalog). The commands below clear any local dump override and use the catalogs checked into each revision.

```sh
env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo build --locked --offline --release -p pristine
python3 tools/qualify.py target/release/pristine --seed 20261228
```

### Reproduce the full release checks

The field and policy comparisons use the compiler at tag `0.4.0`. If you already have that executable, set `BASELINE` to its absolute path. Otherwise, build the tag in a temporary directory before going offline. This keeps your current checkout in place.

```sh
baseline_dir=$(mktemp -d)
git archive 0.4.0 | tar -xf - -C "$baseline_dir"
env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo build --locked --release -p pristine \
  --manifest-path "$baseline_dir/Cargo.toml" --target-dir "$baseline_dir/target"
BASELINE="$baseline_dir/target/release/pristine"
"$BASELINE" --version
```

Use the same shell for the offline run. Stop if a command fails. The full qualification uses a newly packaged archive and writes its report and the control results to a fresh directory.

```sh
unset PRISTINE_API_DUMP
export PRISTINE_API_DUMP_OFFLINE=1 CARGO_NET_OFFLINE=true PRISTINE_PROOF_CACHE=off
export PATH="$PWD/tools/.bin:$PATH"
cargo fmt --all -- --check
cargo clippy --locked --offline --workspace --all-targets -- -D warnings
cargo test --locked --offline --workspace --no-fail-fast -- --include-ignored
cargo test --locked --offline --workspace --no-fail-fast --release -- --include-ignored
cargo build --locked --offline --release -p pristine
python3 -m unittest discover -s tools
python3 -m unittest discover -s tools/pilot
candidate=target/release/pristine
out=$(mktemp -d)
host=$(rustc -vV | awk '/^host:/ {print $2}')
python3 tools/release_build.py --target "$host" --output "$out/dist"
archive=$(find "$out/dist" -name '*.tar.gz' -o -name '*.zip')
python3 tools/qualify.py "$archive" --seed 20261228 --compiler-runs 1000 --property-runs 50 > "$out/installed.json"
python3 tools/benchmarks/field.py "$BASELINE" "$out/tag" --baseline
python3 tools/benchmarks/field.py "$candidate" "$out/field"
python3 tools/benchmarks/delivery.py "$candidate" "$out/delivery"
python3 tools/pilot/pilot.py controls --baseline "$BASELINE" --candidate "$candidate" > "$out/policies.json"
printf 'Evidence directory %s\n' "$out"
```

[The release builder](../tools/release_build.py) requires Python 3.12 or newer. It builds the native target with the pinned catalogs, remaps toolchain and workspace paths, checks the executable header, then installs and runs the packaged CLI. [The packaging tool](../tools/release_archive.py) emits a single-executable archive and `SHA256SUMS`. The adjacent checksum detects mismatched bytes and does not authenticate the publisher.

[The installation check](../tools/qualify.py) verifies the archive checksum, file name, member count and executable mode, then installs into a temporary path with spaces. You can also pass a bare executable for a development run. In that case the report's `archive_sha256` is null.

It checks every bundled source, all four project templates, each example and both [Studio recovery fixtures](../tools/studio/README.md#optional-datastore-integration). After removing the temporary standard library sources it resolves every example and recovery lock from scratch and compares the bytes. Each package must pass lint and have at least one root test. The test identities must agree across the interpreter, development Lune at optimization level 0 and release Lune at level 2. Property campaigns run the same seeds twice, once against each Lune profile with the interpreter as the reference. The report counts trials per backend in one campaign.

The check requires zero strict Luau diagnostics, including lint warnings, for every standalone module and every script in the linked places in both profiles. Its linked analyzer declares Roblox global names and leaves engine types to the engine tests. It also compiles each script to bytecode with `luau-compile` at levels 0, 1 and 2, including code a playtest might never load. A separate control must fail compilation at level 0 when a function exceeds the Luau local limit.

The installed CLI also runs the [diagnostic corpus](../crates/pristine/tests/fixtures/diagnostics) with `--json=v1`. Each passing control must have a clean report. Each defective file must produce the expected set of codes, exact UTF-8 byte spans, line and character positions, and structured facts for type, ownership and effect errors.

The runner exercises Dive Steering and both Reef Relay delivery modes. It compares queued relay traces at levels 0 and 2, runs the chest recovery model, and checks complexity rejection, scheduling, selection, shrinking, replay and stale-source rejection. Each subprocess has a timeout. Omit the run-count options for a one-seed smoke test. Require exit zero as well as a complete report.

### Package a release

Run the manual [Release builds workflow](../.github/workflows/release.yml) on the default branch and supply the version tag. Each of the six native jobs builds the tagged source, checks the CLI version, runs a reference test, emits strict Luau and reads a bundled package. The workflow has read-only repository access. Use the run ID to download its artifacts into a new directory.

```sh
gh run download RUN_ID --dir artifacts
python3 tools/release_archive.py artifacts dist --collect 0.6.0
```

The collector verifies every checksum and executable format. It rejects missing, duplicate and unexpected downloads. Publish the contents of `dist` together. The [install guide](../CHANGELOG.md#install) lists the supported platforms and archive names.

[Publication measurements](../tools/benchmarks/README.md#paired-publication-measurement) require a matched pair of builds. Keep them separate from concurrent tests. The commands above never open Studio or access a DataStore. [Local Studio Play](../tools/studio/README.md#local-play-with-real-remoteevents) exercises real RemoteEvents in an unpublished file. [DataStore recovery](../tools/studio/README.md#optional-datastore-integration) requires a separate disposable published experience.
