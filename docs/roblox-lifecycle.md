# Scoped Roblox resources

Use a `Lifetime` for a player, character, tagged entity or screen. It is a copyable reference to a group of synchronous cleanup actions. The original `Scope` or `AppScope` owns the group. Children can end earlier. Handlers and tasks can keep the reference and check `Engine.alive(life)` before publishing a result.

Both examples use the following server manifest. The lifetime test only requires the `reads` and `writes` capabilities. The gameplay example uses both bundled packages.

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

- Create a child with `Engine.lifetime(parent)`. A parent can be a Scope, AppScope or Lifetime. Nest at most 64 lifetimes, including lifetimes inside transferred scopes. A group cannot own one of its ancestors. An ended parent returns an inactive child.
- Register a synchronous callback with `Engine.onCleanup(life,|| {...})`. Transfer an affine connection or synchronous scope with `life.own(handle)`. A late registration is cleaned up immediately. Registering a callback may therefore run it in the current call and requires both `reads` and `writes`.
- Call `Engine.endLifetime(life)` to close a group. It becomes inactive before callbacks run. Actions run in reverse registration order alongside other owned resources, and repeated closes are harmless. A failed cleanup does not prevent later cleanups. Secondary failures attach to the first. Removing a short-lived child releases its link from the parent.
- A Lifetime can be passed to scoped Engine operations and shared through an atom. It cannot own a TaskScope or accept a spawn. For storage, task joins and other yielding work, use the app's task scheduler. Recheck the lifetime and session identity after every yield, and release a late load. Ending a Lifetime cannot undo an external operation already in flight.
- `Map<Instance,T>` uses handle identity. Two chests with the same name remain distinct. Drop entries on removal to release the handles.

The [lifetime tests](../crates/pristine/tests/fixtures/lifetime.pr) include reentrant cleanup, late ownership, identity and a suspended worker.

## Native event sources

On the server, `Engine.connected(player)` checks [Player.Presence](https://create.roblox.com/docs/reference/engine/classes/Player#Presence). `Engine.presenceChanged(owner,player,|| {...})` follows that property. A player can join while their device is still loading. Schedule gameplay once they are connected. `Engine.characterAdded` and `Engine.characterRemoving` deliver the specific model. A deferred callback should check whether its model is still current before updating it.

Register `Engine.tagAdded(owner,tag,|instance| {...})` and `Engine.tagRemoved(owner,tag,|instance| {...})` before iterating `Engine.getTagged(tag)`. Guard additions with `Engine.inDataModel(instance)` and `Engine.hasTag(instance,tag)`. The [CollectionService signals](https://create.roblox.com/docs/reference/engine/classes/CollectionService) also cover entering and leaving the data model. `Engine.onDestroying(owner,instance,|| {...})` covers destruction. Deleting a tag, losing an ancestor or ending the owner can all invalidate the same entity.

## Gameplay scopes

Use `roblox/lifecycle` on the server and `roblox/entities` in either realm. Both packages register handlers explicitly.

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

Each observer returns a child Lifetime. End it to stop observing without closing the parent. Callbacks run synchronously. Send work to a channel for a yielding worker and recheck the lifetime after each wait. `watch_players` starts once per connected player handle, including already present players. A new handle with the same user ID gets a separate lifetime. Pass that lifetime to `watch_character` so removal ends the observer as well as the current avatar.

`watch_instance` closes on destruction. If the target has already left the data model it returns an ended lifetime. In a simulated world, destruction still notifies the other listeners if one throws. The first fault retains the additional failures. `watch_tagged` follows both existing and newly tagged instances. A removal signal for an object that is still visible and tagged is treated as obsolete. A streamed-out handle can identify an existing entry for cleanup. Check `Engine.inDataModel` before reading or editing it. Disposing an observer does not destroy the observed objects.

For a bounded ECS registry, create `scene(limit)` and call `bind_entity(scene,instance,life)` in the tag callback. A live instance has one primary owner per scene. A second owner, an inactive object or a full registry returns an explicit error. Use `entity_for` and `instance_for` to map in either direction. Fetch `scene_world(scene)` for each current `std/ecs` query. It returns a snapshot. Closing the lifetime invalidates the entity generation, so even a reused slot cannot inherit old components.

## Test semantics

Provided player worlds model immediate signals. A simulated avatar enters Workspace on spawn. CharacterRemoving can still resolve its player. The [PlayerRemoving](https://create.roblox.com/docs/reference/engine/classes/Players#PlayerRemoving) callback sees the departing player in Players. After removal both `Engine.connected` and `Engine.underPlayers` are false. A tagged clone appears only after `parent_to`. Destroying a subtree announces destruction, detaches the subtree and reports tag removals. Querying the liveness of a removed object returns false. Use `Engine.destroy` on the Instance returned by `Engine.create("Model",...)` to remove a script-created model. Player characters remain protected.

Roblox may [defer engine signals](https://create.roblox.com/docs/scripting/events/deferred). Check current membership in any delayed callback and avoid assumptions about the order of unrelated signals. The linked client regression simulates a removal after an object has already streamed out and an old removal after it has returned.
