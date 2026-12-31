# Map content contracts

Use [Rojo 7](../../CONTRIBUTING.md#tool-setup) to check scene paths, asset types and module placement offline from the repository root.

```sh
pristine check examples/content-contracts --rojo examples/content-contracts/content.project.json
mkdir -p target
pristine build examples/content-contracts \
  --rojo examples/content-contracts/content.project.json -o target/map.rbxlx
```

In [the map module](src/lib.pr), `scene lobby` creates a `reads` function, `lobby() -> Option<Folder>`. It checks `Workspace/Maps/Lobby` on every call. Try renaming the folder. `lobbyName()` returns `"unavailable"` for missing or duplicate children and wrong classes.

- Begin each path with a service class. Server-only services need a server crate. Intermediate objects must be folders or models.
- Replace placeholder IDs in [assets.json](assets.json) with positive decimal IDs. `ImageAsset`, `SoundAsset` and `MeshAsset` compile to typed URI literals.
- Export fixed values such as `RADIUS` with `pub const`. Scalars and records are frozen.
