# Changelog

## 0.7.0 · 2026-12-28

- Compile typed `Roblox.*` calls and `Enum.*` values from Studio’s Full API dump. The compiler checks inheritance, argument types, property access, events, callbacks and required effects. Native calls require `io(roblox)`.
- Inspect a member with `pristine bindings inspect Model GetBoundingBox call`. Export JSON with `pristine bindings generate` or Luau wrappers with `pristine bindings luau`.
- Select a snapshot with `--latest` or `--dump FILE` for a bindings command, or `PRISTINE_API_DUMP` for the compiler. Downloads use system CA certificates when Python’s default trust store is empty.

**Upgrading from 0.6.0** — Scripts that expect the reviewed Engine catalog should use `pristine bindings generate --reviewed`. The default now includes the full catalog, including restricted entries. Check `scriptable` before using a member in a game script.

[Install](README.md#install) · [Bindings guide](crates/pristine/bindings/README.md) · [Changes since 0.6.0](../../compare/0.6.0...0.7.0)

## 0.6.0 · 2026-12-28

Added 13 [Roblox packages](std/README.md) for data, purchases, replication, input and UI. Added schema derivation, test service providers, model exploration, seeded scheduling and affected-test selection.

Projects upgrading from 0.5.0 that pin `ecs`, `leases` or `netcode` should run `pristine resolve .`, review the updated `source_sha256` entries and commit `pristine.lock`. Verify with `pristine resolve . --offline`. Regenerate replays if compiler or source fingerprints change.

[0.6.0 release notes](../../releases/tag/0.6.0)

## 0.5.0 · 2026-12-27

Added 40 standard packages, [lint and seeded fuzzing](docs/quality-tools.md), [two-client replay](docs/linked-runner.md) and fresh DataStore reads. See the [0.5.0 upgrade guide](../../releases/tag/0.5.0).
