# Changelog

## 0.8.0 · Unreleased

- Native Roblox registrations now return an owned `Connection`, including `SubscribeAsync` and `BindToRenderStep`. A cancelled task releases a subscription that finishes while the task is stopping.
- Use `Roblox.newIn(owner, "Part")` and `Roblox.cloneIn(owner, source)` for automatic destruction. Native and Engine handles share destruction tracking. Borrowed Engine handles retain their clone and destruction restrictions.
- The compiler checks more client, server and plugin boundaries. Native `UpdateAsync` transforms must be pure and safe to retry. Use `Roblox.asDictionary` and `Roblox.asArray` to unpack stored values. Frame callbacks can update properties and run selected queries. Receipt handlers can yield.
- [Lint rule L0006](docs/quality-tools.md#recheck-handles-after-a-yield) flags writes through handles that may have gone stale during a suspension.
- Load local Studio dumps directly in Rust with `--dump FILE` or `PRISTINE_API_DUMP`. Online refresh still uses Python. Select a Z3 executable with `PRISTINE_Z3`.

**Upgrading from 0.7.0** — Replace `c.Disconnect()` on returned registrations with `dispose(c)` or transfer them with `scope.own(c)`. Pass typed callbacks to [checked slots](crates/pristine/bindings/README.md#realms-and-callbacks). Check `native.realm`, `native.context`, `native.restriction` and `native.effects` in `pristine bindings inspect`. Where required, declare `io(moderation)` or `io(capability_control)` and the matching package capability.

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
