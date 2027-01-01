# Pristine

Pristine compiles statically typed game code to `--!strict` Luau for Roblox. The compiler checks Roblox API calls, event handlers and resource cleanup before you open Studio.

> [!NOTE]
> Pristine is designed for AI agents. It doesn’t yet provide an editor extension, a language server or other tooling for human authors.

[0.8.0 release](../../releases/tag/0.8.0) · [Changelog](CHANGELOG.md) · [Examples](examples/README.md) · [Language reference](docs/llm-reference.md) · [llms.txt](llms.txt) · [Contributing](CONTRIBUTING.md)

## Install

- [Linux x86-64 (tar.gz)](../../releases/download/0.8.0/pristine-0.8.0-x86_64-unknown-linux-gnu.tar.gz) · [Linux ARM64 (tar.gz)](../../releases/download/0.8.0/pristine-0.8.0-aarch64-unknown-linux-gnu.tar.gz)
- [macOS x86-64 (tar.gz)](../../releases/download/0.8.0/pristine-0.8.0-x86_64-apple-darwin.tar.gz) · [macOS ARM64 (tar.gz)](../../releases/download/0.8.0/pristine-0.8.0-aarch64-apple-darwin.tar.gz)
- [Windows x86-64 (ZIP)](../../releases/download/0.8.0/pristine-0.8.0-x86_64-pc-windows-msvc.zip) · [Windows ARM64 (ZIP)](../../releases/download/0.8.0/pristine-0.8.0-aarch64-pc-windows-msvc.zip)

## Quick start

Build a spawn pad that turns neon green when your character lands on it.

In an empty directory, create a project with server, client and shared packages, then look up the pad's `Touched` event.

```sh
pristine init . --realm dual
pristine bindings inspect SpawnLocation Touched connect
```

The [bindings inspector](crates/pristine/bindings/README.md) reads the bundled Roblox API catalog offline. It shows that `onTouched` returns a `Connection`. The handler receives a `Roblox.BasePart` and cannot yield.

In `server/pristine.toml`, add `"roblox"` to the server's capabilities. Functions that call the native API declare `io(roblox)`.

```toml
capabilities = ["fails", "reads", "writes", "remotes", "roblox"]
```

Replace all of `server/src/lib.pr` with this server script.

```pristine
fn init(app: AppScope) uses reads, writes, io(roblox) {
    let pad = Roblox.newIn(app, "SpawnLocation")
    pad.setAnchored(true)
    pad.setSize(Engine.vector(32.0, 1.0, 32.0))
    pad.setParent(Roblox.getService("Workspace"))

    let touch = pad.onTouched(|_other| {
        pad.setMaterial(Enum.Material.Neon)
        pad.setColor(Engine.rgb(40, 220, 130))
    })
    app.own(touch)
}
```

`Roblox.newIn` gives the app ownership of the pad. `app.own(touch)` does the same for the event listener. When the app shuts down, it disconnects the listener and destroys the pad.

Compile the project into a Roblox place. This requires Rojo 7.

```sh
pristine build server --client client --rojo default.project.json --release -o game.rbxlx
```

Open `game.rbxlx` in Studio and press **Play**. The pad lights up when you land.

Try removing `app.own(touch)` and rebuilding. The compiler points to `touch` with `E0232` because `init` would leave the connection open with no owner.

To inspect the generated Luau, run `pristine emit server -o server.luau`. Run `pristine std` to list the [53 bundled packages](std/README.md).
