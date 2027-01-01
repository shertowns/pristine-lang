# Local release checks

Run these checks from the repository root in Bash or Zsh.

## Reproduce the local checks

Install Rust with `rustfmt` and `clippy`, a C toolchain, Python 3.12+, Rojo 7 and Z3.

Fetch dependencies and install the pinned [r-engine](../tools/setup-r-engine.sh), [Lune](../tools/setup-lune.sh) and [Luau tools](../tools/setup-luau-analyze.sh) before going offline. Prebuilt `r-engine` 0.41.0 archives cover macOS arm64, Linux x86_64 and Windows x86_64. On other hosts, use `PRISTINE_R_ENGINE` or `PATH`. Lune is still needed for the linked runner and direct low-level compiler tests.

```sh
cargo fetch --locked
tools/setup-r-engine.sh
tools/setup-lune.sh
tools/setup-luau-analyze.sh
export PATH="$PWD/tools/.bin:$PATH"
```

### Quick installed check

Build with [checked-in Roblox catalogs](../crates/pristine/bindings/README.md#choosing-a-catalog) and run one seed. Cargo’s `--offline` flag alone does not disable catalog refresh.

```sh
env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo build --locked --offline --release -p pristine
python3 tools/qualify.py target/release/pristine --seed 20261228
```

### Full offline release suite

The [transition checks](../tools/benchmarks/README.md#frozen-transition-corpus) and [policy controls](../tools/pilot/README.md) require a fixed baseline. Set `BASELINE` to the matching executable or build it before going offline.

```sh
baseline_dir=$(mktemp -d)
git archive 0.4.0 | tar -xf - -C "$baseline_dir"
env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo build --locked --release -p pristine \
  --manifest-path "$baseline_dir/Cargo.toml" --target-dir "$baseline_dir/target"
BASELINE="$baseline_dir/target/release/pristine"
"$BASELINE" --version
```

Run the suite in the same shell. Stop on any failure.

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

Check the exit status and the complete JSON reports.

- [Release packaging](../tools/release_build.py) remaps build paths and [checks archive contents](../tools/release_archive.py). With an empty `PATH`, the installed CLI must load the pinned catalog, resolve inherited members, emit Luau wrappers and native calls, and parse a local `--dump`.
- [Qualification](../tools/qualify.py) verifies the archive checksum and installs into a path with spaces. It exercises every bundled package, template and example, [diagnostics](../crates/pristine/tests/fixtures/diagnostics), linked places, scheduling, models, `--affected` and both fuzzers. Generated Luau sources in its corpus must pass strict analysis with the pinned analyzer under Luau Solver V2 (`--fflags=LuauSolverV2=true`) and compile at `-O0`, `-O1` and `-O2`.
- These tests use simulated services. CLI globals alone do not supply Studio's Roblox types, so targeted Rust integration fixtures also check `task.defer` and `BindToClose` callback signatures. Run [Studio Play](../tools/studio/README.md#local-play-with-real-remoteevents) and [DataStore recovery](../tools/studio/README.md#optional-datastore-integration) separately.

### Package a release

Run [Release builds](../.github/workflows/release.yml) on the default branch with the existing version tag. When all six native builds pass, substitute the run ID below.

```sh
gh run download RUN_ID --dir artifacts
python3 tools/release_archive.py artifacts dist --collect 0.8.0
```

`--collect` rejects missing, duplicate or unexpected files and checks every digest and executable header. Publish the [six archives](../README.md#install) and `SHA256SUMS` together. A checksum cannot authenticate the publisher.
