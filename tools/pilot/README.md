# Offline policy evaluation

Compare six decisions in the baseline compiler, the current compiler and strict Luau. Controls cover inventory, rewards, revisions, duplicate purchases, movement and listener lifetime. They run offline without model calls.

## Offline release controls

Follow [the release setup](../../docs/production-readiness.md#full-offline-release-suite) to build `BASELINE` and install the tools. The candidate must match the version in [Cargo.toml](../../crates/pristine/Cargo.toml).

```sh
env -u PRISTINE_API_DUMP PRISTINE_API_DUMP_OFFLINE=1 cargo build --locked --release -p pristine
python3 -m unittest discover -s tools/pilot
python3 tools/pilot/pilot.py controls --baseline "$BASELINE" --candidate target/release/pristine
```

Expect 18 valid controls to pass, 18 defective controls to fail their intended check and 72 completed runs. Each run uses one server, two clients and shutdown checks.

Use `controls` for current releases. The [external evaluation commands](pilot.py) use a fixed historical pair of compilers and separate private inputs. Keep evaluator files and results outside author workspaces.
