# Scoped Roblox resources

`Lifetime` is a copyable handle to synchronous cleanup actions owned by a `Scope` or `AppScope`. Handlers and async tasks keep a `Lifetime` and check `Engine.alive(life)` before committing work.

```toml
[crate]
name = "salvage"
version = "0.1.0"
realm = "server"
capabilities = ["reads", "writes"]

[dependencies]
life = { std = "roblox/lifecycle" }
entities = { std = "roblox/entities" }
```

```pristine
test "lifetime" {
    let count = atom(0)
    let owner = Scope.new()
    let player = Engine.lifetime(owner)
    let character = Engine.lifetime(player)
    Engine.onCleanup(character,|| { count.update(|n| n + 1) })
    Engine.endLifetime(character)
    assert Engine.alive(player) && count.get() == 1
    dispose(owner)
    assert !Engine.alive(player) && count.get() == 1
}
```

- `Engine.lifetime(parent)` accepts a `Scope`, `AppScope` or `Lifetime`. Depth is capped at 64. Cycles are invalid. An ended parent returns an ended child.
- `Engine.endLifetime(life)` marks the lifetime inactive, then runs all cleanups in reverse order. Errors preserve secondary faults. Repeated calls are safe.
- `Engine.onCleanup(life, || { ... })` and `life.own(handle)` run immediately on an ended lifetime. Remove `Map<Instance, T>` entries during cleanup to release handle references.
- The `Engine.onCleanup` handler allows synchronous `reads` and `writes`. Declaring `io(roblox)` on the registering function does not grant it to the handler. Keep the built-in `Humanoid` handle for cleanup, as in `if Engine.inDataModel(body) { body.setAutoRotate(previous) }`. Use `Roblox.fromHandle(body)` separately for native calls.
- Use the app scheduler for yielding work. A lifetime cannot own a `TaskScope`, accept `spawn` or cancel external I/O. Recheck `Engine.alive` and session identity after each yield. Release late loads.
- Use [native scoped creation](../crates/pristine/bindings/README.md) to tie `Roblox.newIn(life, "Part")` or `Roblox.cloneIn(life, source)` to the same lifetime. Transfer a returned registration with `life.own(c)`. Keep protected, bridged characters outside a disposable subtree.
- Run `pristine lint .` to find [writes through possibly stale handles](quality-tools.md#recheck-handles-after-a-yield). The check is advisory.

## Native event sources

- Check `Engine.connected(player)` and subscribe to `Engine.presenceChanged` on the server. Validate the current character in deferred `characterAdded` and `characterRemoving` callbacks. See [Player.Presence](https://create.roblox.com/docs/reference/engine/classes/Player#Presence).
- Subscribe to `Engine.tagAdded` and `tagRemoved` before scanning `Engine.getTagged(tag)`. Require `Engine.inDataModel(inst) && Engine.hasTag(inst, tag)` before adding an instance. Watch destruction with `Engine.onDestroying`. See [CollectionService](https://create.roblox.com/docs/reference/engine/classes/CollectionService).

## Gameplay scopes

Combine `roblox/lifecycle` on the server with the shared `roblox/entities` package.

```pristine
use life::{watch_players, watch_character};
use entities::{watch_tagged};

fn init(app: AppScope) uses reads,writes in no_yield {
    let root = Engine.lifetime(app)
    let avatars = atom(0)
    let _ = watch_players(root,|player,session| {
        let _ = watch_character(session,player,|model,avatar| {
            avatars.update(|n| n + 1)
            Engine.onCleanup(avatar,|| { avatars.update(|n| n - 1) })
        })
    })
    let _ = watch_tagged(root,"Salvage",|chest,life| {
        Engine.setAttrBool(chest,"Available",true)
        Engine.onCleanup(life,|| {
            if Engine.inDataModel(chest) { Engine.clearAttr(chest,"Available") }
        })
    })
}
```

End the returned child `Lifetime` to stop observing. The observed instance survives. Callbacks run synchronously. Forward yielding work through a channel and recheck liveness after waits.

- `watch_players` fires once per connected player handle. Give `watch_character` the session lifetime. A rejoin creates a new lifetime.
- `watch_instance` ends on destruction. `watch_tagged` covers existing and new instances, ignores stale removals and cleans up streamed-out handles. Guard access with `Engine.inDataModel`.
- `bind_entity(scene, inst, life)` gives a live instance one owner per `scene(limit)`. Duplicates, inactive instances and full registries fail. Use `entity_for`, `instance_for` and `scene_world` to query it. Ending `life` advances the entity generation before reuse.

## Test semantics & deferred signals

[Local tests](../crates/pristine/tests/fixtures/lifetime.pr) deliver signals immediately. `PlayerRemoving` still sees the player, tagged clones appear after `parent_to` and characters stay protected from `Engine.destroy`. Roblox may [defer signals](https://create.roblox.com/docs/scripting/events/deferred). Check current membership in each callback, independent of delivery order.
