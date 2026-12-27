# Scoped Roblox resources

Use a `Lifetime` for a player, character, tagged entity or screen. It is a copyable reference to a group of synchronous cleanup actions. The original `Scope` or `AppScope` owns the group. Children can end earlier. Handlers and tasks can keep the reference and check `Engine.alive(life)` before publishing a result.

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

- Create a child with `Engine.lifetime(parent)`. A parent can be a Scope, AppScope or Lifetime. Nest at most 64 levels. An ended parent returns an inactive child.
- Register a synchronous callback with `Engine.onCleanup(life,|| {...})`. Transfer an affine connection or synchronous scope with `life.own(handle)`. A late registration is cleaned up immediately. Registering a callback may therefore run it in the current call.
- Call `Engine.endLifetime(life)` to close a group. It becomes inactive before callbacks run. Actions run in reverse registration order and repeated closes are harmless. Removing a short-lived child releases its link from the parent.
- A Lifetime can be passed to scoped Engine operations and shared through an atom. It cannot own a TaskScope or accept a spawn. For storage, task joins and other yielding work, use the app's task scheduler. Recheck the lifetime and session identity after every yield, and release a late load. Ending a Lifetime cannot undo an external operation already in flight.
- `Map<Instance,T>` uses handle identity. Two chests with the same name remain distinct. Drop entries on removal to release the handles.

The [lifetime tests](../crates/pristine/tests/fixtures/lifetime.pr) include reentrant cleanup, late ownership, identity and a suspended worker.

## Native event sources

On the server, `Engine.connected(player)` checks [Player.Presence](https://create.roblox.com/docs/reference/engine/classes/Player#Presence). `Engine.presenceChanged(owner,player,|| {...})` follows that property. A player can join while their device is still loading. Schedule gameplay once they are connected. `Engine.characterAdded` and `Engine.characterRemoving` deliver the specific model. A deferred callback should check whether its model is still current before updating it.

Register `Engine.tagAdded(owner,tag,|instance| {...})` and `Engine.tagRemoved(owner,tag,|instance| {...})` before iterating `Engine.getTagged(tag)`. Guard additions with `Engine.inDataModel(instance)` and `Engine.hasTag(instance,tag)`. The [CollectionService signals](https://create.roblox.com/docs/reference/engine/classes/CollectionService) also cover entering and leaving the data model. `Engine.onDestroying(owner,instance,|| {...})` covers destruction. Deleting a tag, losing an ancestor or ending the owner can all invalidate the same entity.
