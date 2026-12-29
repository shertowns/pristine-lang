# Changelog

## 0.8.0 · 2026-12-29

Native Roblox registrations such as `SubscribeAsync` and `BindToRenderStep` now return an owned `Connection`. Disposing a render binding unbinds its name. A cancelled task releases a subscription that finishes during cancellation.

`Roblox.newIn(owner, "Part")` and `Roblox.cloneIn(owner, source)` attach instances to a `Scope`, `AppScope` or `Lifetime` for destruction at cleanup, even after reparenting. Native and `Engine` handles share destruction tracking.

This client example records the frame duration in seconds. In the client package, add `"reads"`, `"writes"` and `"roblox"` to `capabilities` in `pristine.toml`. Use a unique binding name for each active tracker. Ending `life` removes the render binding and destroys the `NumberValue`.

```pristine
pub fn trackFrameTime(life: Lifetime, parent: Roblox.Folder, run: Roblox.RunService)
    uses reads, writes, io(roblox) {
    let seconds = Roblox.newIn(life, "NumberValue")
    seconds.setName("FrameSeconds")
    seconds.setParent(parent)
    let conn = run.BindToRenderStep("RecordFrameTime", 10, |dt| {
        seconds.setValue(dt)
    })
    life.own(conn)
}
```

### Upgrading from 0.7.0

1. Replace `c.Disconnect()` on returned registrations with `dispose(c)`, `scope.own(c)` or `life.own(c)`. Borrowed `Roblox.RBXScriptConnection` handles keep `.Connected` and `.Disconnect()`.
2. Pass a typed closure or named function to [checked callback slots](crates/pristine/bindings/README.md#realms-and-callbacks). Keep `UpdateAsync` transforms pure and free of resource acquisition. Use `Roblox.asDictionary` and `Roblox.asArray` to unpack stored tables. Move instance creation, destruction and service lookups outside `in frame` callbacks. Server receipt handlers can yield.
3. Run `pristine bindings inspect RunService BindToRenderStep call` to see the required realm, context and effects. Where required, declare `io(moderation)` or `io(capability_control)` and the matching capability in `pristine.toml`. Use `game.bind_to_close` for shutdown and `Parallel` workers for parallel callbacks.
4. Run `pristine lint .`. [L0006](docs/quality-tools.md#recheck-handles-after-a-yield) flags writes through handles that may have gone stale during a suspension. Recheck the handle after the last yield, for example with `Engine.connected(player)`. This rule affects `lint` and leaves `check` and compilation unchanged.

### Tools and runtime

- Load a local Studio API dump with `pristine bindings stats --dump FILE` or set `PRISTINE_API_DUMP` to its path. The CLI and Cargo parse local dumps in Rust. Online refresh with `--latest` requires Python 3.9+ and network access.
- Set `PRISTINE_Z3` to a solver path or executable name for contract verification. The default is `z3` on `PATH`.
- `Parallel.range` and `Parallel.range_with` reject counts above 16,777,216 before dispatch.

[Install](README.md#install) · [Bindings guide](crates/pristine/bindings/README.md) · [Lifetimes](docs/roblox-lifecycle.md) · [Changes since 0.7.0](../../compare/0.7.0...0.8.0)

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
