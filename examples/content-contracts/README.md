# Map content contracts

From the repository root, check placement before writing a place. The build uses [Rojo 7](../../README.md#tool-setup).

```sh
pristine check examples/content-contracts --rojo examples/content-contracts/content.project.json
mkdir -p target
pristine build examples/content-contracts \
  --rojo examples/content-contracts/content.project.json -o target/map.rbxlx
```

Each `scene` declaration defines a zero-argument accessor. Package imports and visibility work as for functions. The client calls `lobby()` each time it needs the folder. The lookup has the `reads` effect and returns `Option<Folder>`. It checks each child name for uniqueness, validates intermediate folders or models, and verifies the final concrete class before wrapping the handle. For `Workspace/Maps/Lobby`, two children named `Lobby` or a replacement of the wrong class yield `None`. Replacing the folder with a single new `Folder` makes the next `lobby()` call return the new handle. Supported target classes include all concrete reviewed ordinary classes (`Folder`, `AudioPlayer`, `Part`, `MeshPart`, `Humanoid`, `Sound`, `ProximityPrompt`, `Highlight`, `Attachment`, lights, `ParticleEmitter`). Paths begin with a service class and use slash-separated instance names. Server-only service roots require a server crate.

The root project's local `assets.json` maps names to asset kinds (`ImageAsset`, `SoundAsset`, `MeshAsset`) and positive decimal Roblox IDs. The sample IDs are placeholders. Generated Luau represents each kind as its own union of manifest URI literals. The compiler checks the manifest offline.

Plain constants such as `pub const RADIUS: number = 24.0;` export frozen scalar or record values alongside `scene` and `asset` declarations.
