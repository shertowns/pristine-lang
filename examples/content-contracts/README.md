# Map content contracts

Build from this directory with `pristine build . --rojo content.project.json -o map.rbxlx`. Use `pristine check . --rojo content.project.json` for the same placement diagnostics without writing a place.

Each declaration defines a zero-argument accessor. Package imports and visibility work as for functions. The client calls `lobby()` each time it needs the folder. The lookup has the `reads` effect and returns `Option<Folder>`. It checks each child name for uniqueness, validates intermediate folders or models, and verifies the final concrete class before wrapping the handle. For `Workspace/Maps/Lobby`, two children named `Lobby` or a replacement of the wrong class yield `None`. Replacing the folder with a single new `Folder` makes the next `lobby()` call return the new handle. Supported target classes are `Folder` and `AudioPlayer`. Paths begin with a service class and use slash-separated instance names. Server-only service roots require a server crate.

The root project's local `assets.json` maps names to asset kinds and positive decimal Roblox IDs. The sample IDs are placeholders. Generated Luau represents each kind as its own union of manifest URI literals. The compiler checks the manifest offline.

The `radius` declaration checks both the literal's explicit unit and the interval in the declared unit. It requires a one-line documentation string. Its accessor returns `number<studs>`.
