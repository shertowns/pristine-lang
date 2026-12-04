local rbx = require("@lune/roblox")
local luau = require("@lune/luau")
local path = assert(require("@lune/process").args[1], "pass an emitted .luau module or a linked .rbxlx place")
local source = require("@lune/fs").readFile(path)
if path:sub(-6) == ".rbxlx" then
    source = rbx.deserializePlace(source).ServerStorage.Defaults.Source
end
local env = {game = {BindToClose = function() end}, task = require("@lune/task"), warn = warn}
for _, name in {"Vector2", "UDim", "UDim2", "Enum", "Font", "NumberSequenceKeypoint", "NumberSequence"} do
    env[name] = rbx[name]
end

for level = 0, 2 do
    local code = luau.compile(source, {optimizationLevel = level})
    local api = luau.load(code, {environment = env, injectGlobals = true})()
    local config = api.newDefaults()
    local frame = rbx.Instance.new("Frame")
    frame.AnchorPoint, frame.Size = config.anchor, config.size
    assert(typeof(config.anchor) == "Vector2" and frame.AnchorPoint == rbx.Vector2.new(0.17, 0.11))
    assert(typeof(config.size) == "UDim2" and frame.Size == rbx.UDim2.new(1, -8, 0, 24))
    local corner = rbx.Instance.new("UICorner")
    corner.CornerRadius = config.radius
    assert(typeof(config.radius) == "UDim" and corner.CornerRadius == rbx.UDim.new(0.5, 0))
    assert(config.easing.EnumType == rbx.Enum.EasingStyle and config.easing == rbx.Enum.EasingStyle.Quad)
    assert(config.direction.EnumType == rbx.Enum.EasingDirection and config.direction == rbx.Enum.EasingDirection.Out)
    assert(typeof(config.keys[1]) == "EnumItem" and config.keys[1] == rbx.Enum.KeyCode.W)
    local part = rbx.Instance.new("Part")
    for _, pair in {{config.shield, rbx.Enum.Material.ForceField}, {config.glow, rbx.Enum.Material.Neon},
                    {config.hull, rbx.Enum.Material.SmoothPlastic}} do
        part.Material = pair[1]
        assert(part.Material == pair[2] and part.Material.EnumType == rbx.Enum.Material)
    end
    local highlight = rbx.Instance.new("Highlight")
    highlight.DepthMode = config.highlightDepth
    assert(highlight.DepthMode == rbx.Enum.HighlightDepthMode.Occluded)
    local label = rbx.Instance.new("TextLabel")
    label.TextXAlignment = config.titleAlignment
    assert(label.TextXAlignment == rbx.Enum.TextXAlignment.Center)
    label.TextXAlignment = config.captionAlignment
    assert(label.TextXAlignment == rbx.Enum.TextXAlignment.Left)
    for _, pair in {{config.normal, rbx.Enum.FontStyle.Normal}, {config.italic, rbx.Enum.FontStyle.Italic}} do
        label.FontFace = pair[1]
        assert(typeof(label.FontFace) == "Font" and label.FontFace.Family == "rbxasset://fonts/families/Arimo.json")
        assert(label.FontFace.Weight == rbx.Enum.FontWeight.Bold and label.FontFace.Style == pair[2])
    end
    local particles = rbx.Instance.new("ParticleEmitter")
    particles.Size = config.exhaust
    local points = particles.Size.Keypoints
    assert(typeof(particles.Size) == "NumberSequence" and #points == 3)
    for i, tuple in {{0, 0.6, 0}, {0.3, 1, 0.25}, {1, 1.2, 0}} do
        local expected = rbx.NumberSequenceKeypoint.new(table.unpack(tuple))
        assert(points[i].Time == expected.Time and points[i].Value == expected.Value and points[i].Envelope == expected.Envelope)
    end
    table.clear(config.keys)
    assert(api.newDefaults().keys[1] == rbx.Enum.KeyCode.W)
    print("Native UI and particle defaults passed at O" .. level)
end
