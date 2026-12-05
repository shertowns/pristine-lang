#[path = "support/luau_analyze.rs"]
mod luau_analyze;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn success(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn lune() -> PathBuf {
    std::env::var_os("PRISTINE_LUNE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/.bin/lune"))
}

const PALETTE: &str = r#"
record Meta { label: string, count: int }
record Swatch { color: Color3, optional: Option<Color3>, missing: Option<Color3> }
record Palette {
    meta: Meta,
    overlayColor: Color3,
    smokeDeepColor: Color3,
    independentColor: Color3,
    firstSwatch: Swatch,
    secondSwatch: Swatch,
    optionalSwatch: Option<Swatch>,
    list: Array<Color3>,
    named: Map<string, Color3>,
    vectorA: Vector3, vectorB: Vector3, vectorC: Vector3,
    frameA: CFrame, frameB: CFrame, frameC: CFrame,
    v2A: Vector2, v2B: Vector2, v2C: Vector2,
    udimA: UDim, udimB: UDim, udimC: UDim,
    udim2A: UDim2, udim2B: UDim2, udim2C: UDim2,
    fontA: Font, fontB: Font, fontC: Font,
    kpA: NumberSequenceKeypoint, kpB: NumberSequenceKeypoint, kpC: NumberSequenceKeypoint,
    seqA: NumberSequence, seqB: NumberSequence, seqC: NumberSequence,
}

fn defaults() -> Palette {
    let shared = Engine.rgb(1, 2, 3)
    let swatch = Swatch { color: shared, optional: Some(shared), missing: None }
    var named: Map<string, Color3> = Map()
    named.set("overlay", shared)
    named.set("smoke", shared)
    named.set("separate", Engine.rgb(1, 2, 3))
    let vec = Engine.vector(1.0, 2.0, 3.0)
    let frame = Engine.pose(vec, 0.0, 0.0, 0.0)
    let v2 = Engine.vector2(0.5, 0.25)
    let udim = Engine.udim(0.5, 4)
    let udim2 = Engine.udim2(1.0, -8, 0.0, 24)
    let family = "rbxasset://fonts/families/Arimo.json"
    let font = Engine.font(family, Enum.FontWeight.Bold, Enum.FontStyle.Normal)
    let kp = Engine.numberKeypoint(0.0, 1.0, 0.0)
    let seq = Engine.numberSequence([kp, Engine.numberKeypoint(1.0, 2.0, 0.0)])
    Palette {
        meta: Meta { label: "classic", count: 2 },
        overlayColor: shared,
        smokeDeepColor: shared,
        independentColor: Engine.rgb(1, 2, 3),
        firstSwatch: swatch,
        secondSwatch: swatch,
        optionalSwatch: Some(swatch),
        list: [shared, Engine.rgb(1, 2, 3), shared],
        named: named,
        vectorA: vec, vectorB: vec, vectorC: Engine.vector(1.0, 2.0, 3.0),
        frameA: frame, frameB: frame, frameC: Engine.pose(Engine.vector(1.0, 2.0, 3.0), 0.0, 0.0, 0.0),
        v2A: v2, v2B: v2, v2C: Engine.vector2(0.5, 0.25),
        udimA: udim, udimB: udim, udimC: Engine.udim(0.5, 4),
        udim2A: udim2, udim2B: udim2, udim2C: Engine.udim2(1.0, -8, 0.0, 24),
        fontA: font, fontB: font, fontC: Engine.font(family, Enum.FontWeight.Bold, Enum.FontStyle.Normal),
        kpA: kp, kpB: kp, kpC: Engine.numberKeypoint(0.0, 1.0, 0.0),
        seqA: seq, seqB: seq, seqC: Engine.numberSequence([
            Engine.numberKeypoint(0.0, 1.0, 0.0),
            Engine.numberKeypoint(1.0, 2.0, 0.0),
        ]),
    }
}

pub factory newPalette = defaults;
pub config CLASSIC_PALETTE = defaults;
"#;

const DRIVER: &str = r#"
local fs = require("@lune/fs")
local luau = require("@lune/luau")
local rbx = require("@lune/roblox")

local source = fs.readFile("palette.luau")

local function loadInstrumented(level)
    local counts = {}
    local function count(name, fn)
        counts[name] = 0
        return function(...)
            counts[name] += 1
            return fn(...)
        end
    end
    local env = {
        Enum = rbx.Enum,
        Color3 = { fromRGB = count("Color3", rbx.Color3.fromRGB) },
        Vector3 = { new = count("Vector3", rbx.Vector3.new) },
        CFrame = { new = count("CFrame", rbx.CFrame.new) },
        Vector2 = { new = count("Vector2", rbx.Vector2.new) },
        UDim = { new = count("UDim", rbx.UDim.new) },
        UDim2 = { new = count("UDim2", rbx.UDim2.new) },
        Font = { new = count("Font", rbx.Font.new) },
        NumberSequenceKeypoint = { new = count("NumberSequenceKeypoint", rbx.NumberSequenceKeypoint.new) },
        NumberSequence = { new = count("NumberSequence", rbx.NumberSequence.new) },
    }
    local bytecode = luau.compile(source, { optimizationLevel = level })
    local api = luau.load(bytecode, { environment = env, injectGlobals = true })()
    return api, counts
end

local function checkPalette(p, counts)
    -- Reused leaf shares identity across record fields, nested records, options, arrays and maps.
    assert(p.overlayColor == p.smokeDeepColor and rawequal(p.overlayColor, p.smokeDeepColor))
    assert(p.overlayColor == p.independentColor and not rawequal(p.overlayColor, p.independentColor))
    assert(rawequal(p.overlayColor, p.firstSwatch.color))
    assert(rawequal(p.overlayColor, p.firstSwatch.optional))
    assert(p.firstSwatch.missing == nil)
    assert(rawequal(p.overlayColor, p.secondSwatch.color))
    assert(rawequal(p.overlayColor, p.optionalSwatch.color))
    assert(rawequal(p.overlayColor, p.list[1]) and rawequal(p.overlayColor, p.list[3]))
    assert(p.overlayColor == p.list[2] and not rawequal(p.overlayColor, p.list[2]))
    assert(rawequal(p.overlayColor, p.named.overlay) and rawequal(p.overlayColor, p.named.smoke))
    assert(p.overlayColor == p.named.separate and not rawequal(p.overlayColor, p.named.separate))

    -- Raw table key lookup matches shared identity and distinguishes separate constructions.
    local byColor = {}
    byColor[p.overlayColor] = "shared"
    assert(byColor[p.smokeDeepColor] == "shared")
    assert(byColor[p.firstSwatch.color] == "shared")
    assert(byColor[p.named.smoke] == "shared")
    assert(byColor[p.independentColor] == nil)
    assert(byColor[p.list[2]] == nil)
    assert(byColor[p.named.separate] == nil)

    -- Ordinary tables stay fresh and independently writable even when sourced from the same record binding.
    assert(not rawequal(p.firstSwatch, p.secondSwatch))
    assert(not rawequal(p.firstSwatch, p.optionalSwatch))
    p.firstSwatch.color = rbx.Color3.fromRGB(9, 9, 9)
    assert(rawequal(p.secondSwatch.color, p.overlayColor))

    -- All remaining constructed Roblox datatypes preserve shared leaf identity and keep separate constructions distinct.
    for _, triple in {
        { "Vector3", p.vectorA, p.vectorB, p.vectorC },
        { "CFrame", p.frameA, p.frameB, p.frameC },
        { "Vector2", p.v2A, p.v2B, p.v2C },
        { "UDim", p.udimA, p.udimB, p.udimC },
        { "UDim2", p.udim2A, p.udim2B, p.udim2C },
        { "Font", p.fontA, p.fontB, p.fontC },
        { "NumberSequenceKeypoint", p.kpA, p.kpB, p.kpC },
        { "NumberSequence", p.seqA, p.seqB, p.seqC },
    } do
        local name, a, b, c = triple[1], triple[2], triple[3], triple[4]
        assert(a == b and rawequal(a, b), name .. " lost shared identity")
        assert(a == c and not rawequal(a, c), name .. " conflated separate construction")
    end

    -- Constructor counts prove each shared leaf was materialized once per projection.
    assert(counts.Color3 == 4, "expected 4 Color3 constructions, got " .. counts.Color3)
    assert(counts.Vector3 == 2, "expected 2 Vector3 constructions, got " .. counts.Vector3)
    assert(counts.CFrame == 2, "expected 2 CFrame constructions, got " .. counts.CFrame)
    assert(counts.Vector2 == 2, "expected 2 Vector2 constructions, got " .. counts.Vector2)
    assert(counts.UDim == 2, "expected 2 UDim constructions, got " .. counts.UDim)
    assert(counts.UDim2 == 2, "expected 2 UDim2 constructions, got " .. counts.UDim2)
    assert(counts.Font == 2, "expected 2 Font constructions, got " .. counts.Font)
    -- 2 explicit keypoint leaves + 2 keypoints inside seqA + 2 keypoints inside seqC.
    assert(counts.NumberSequenceKeypoint == 6, "expected 6 NumberSequenceKeypoint constructions, got " .. counts.NumberSequenceKeypoint)
    assert(counts.NumberSequence == 2, "expected 2 NumberSequence constructions, got " .. counts.NumberSequence)
end

for level = 0, 2 do
    local api, counts = loadInstrumented(level)
    -- pub config CLASSIC_PALETTE materialized once at module load.
    local config = api.CLASSIC_PALETTE
    checkPalette(config, counts)

    -- Reset constructor counters; each pub factory call uses a fresh per-call identity scope.
    for k in counts do counts[k] = 0 end
    local first = api.newPalette()
    checkPalette(first, counts)
    assert(not rawequal(config, first))
    assert(not rawequal(config.overlayColor, first.overlayColor))

    for k in counts do counts[k] = 0 end
    local second = api.newPalette()
    checkPalette(second, counts)
    assert(not rawequal(first, second))
    assert(not rawequal(first.overlayColor, second.overlayColor))
    assert(not rawequal(first.vectorA, second.vectorA))
    assert(not rawequal(first.fontA, second.fontA))
    assert(not rawequal(first.seqA, second.seqA))
end
"#;

#[test]
fn host_materialization_preserves_shared_native_leaf_identity_per_call() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    fs::write(path.join("palette.pr"), PALETTE).unwrap();
    fs::write(path.join("driver.luau"), DRIVER).unwrap();
    success(
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(path)
            .args(["emit", "palette.pr", "-o", "palette.luau"]),
    );
    let emitted = fs::read_to_string(path.join("palette.luau")).unwrap();
    luau_analyze::check("factory-identity", &emitted);
    success(
        Command::new(lune())
            .current_dir(path)
            .args(["run", "driver.luau"]),
    );
}

#[test]
fn scalar_and_bare_leaf_factories_omit_unused_identity_helpers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let scalar_only = r#"
        record Controls { speed: number, keys: Array<KeyCode> }
        fn defaults() -> Controls { Controls { speed: 12.5, keys: [Enum.KeyCode.W] } }
        fn single() -> int { 7 }
        fn singleColor() -> Color3 { Engine.rgb(10, 20, 30) }
        pub factory newControls = defaults;
        pub config CONTROLS = defaults;
        pub factory answer = single;
        pub factory accent = singleColor;
    "#;
    fs::write(path.join("scalar.pr"), scalar_only).unwrap();
    success(
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(path)
            .args(["emit", "scalar.pr", "-o", "scalar.luau"]),
    );
    let emitted = fs::read_to_string(path.join("scalar.luau")).unwrap();
    assert!(
        !emitted.contains("host_leaf"),
        "unexpected host_leaf helper in scalar-only module:\n{emitted}"
    );
    luau_analyze::check("scalar-factory", &emitted);

    let bare_only = "fn single() -> int { 7 }\npub factory answer = single;";
    fs::write(path.join("bare.pr"), bare_only).unwrap();
    success(
        Command::new(env!("CARGO_BIN_EXE_pristine"))
            .current_dir(path)
            .args(["emit", "bare.pr", "-o", "bare.luau"]),
    );
    let bare = fs::read_to_string(path.join("bare.luau")).unwrap();
    assert!(!bare.contains("host_copy") && !bare.contains("host_leaf"));
    luau_analyze::check("bare-factory", &bare);
}
