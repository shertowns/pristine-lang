local fs, luau, process = require("@lune/fs"), require("@lune/luau"), require("@lune/process")
local rbx = require("@lune/roblox")
local bytecode = luau.compile(fs.readFile(process.args[1]), {optimizationLevel = tonumber(process.args[2])})
local game = rbx.Instance.new("DataModel")
local env = {game = game}
for k, v in rbx do env[k] = v end

-- Lune implements the instance tree and datatypes but does not supply these
-- signals, callbacks or the engine's model geometry computation.
local mocks = {}
local function fake(class)
    local obj = {ClassName = class}
    function obj:IsA(kind) return class == kind or kind == "Instance" end
    mocks[obj] = "Instance"
    return obj
end
env.typeof = function(v)
    return mocks[v] or typeof(v)
end
local api = luau.load(bytecode, {environment = env, injectGlobals = true})()
local part = rbx.Instance.new("Part")
local folder = rbx.Instance.new("Folder")
assert(api.color(part)[1] == rbx.Enum.Material.Neon.Value and part.Material == rbx.Enum.Material.Neon)
assert(not pcall(api.color, folder) and not pcall(api.color, {ClassName = "Part"}))
assert(api.spot(folder) == nil)
local item = api.make(folder)
assert(item.Value == "water" and item.Parent == folder)
assert(api.spot(folder) == item and api.count(folder) == 1)
assert(api.narrow(part) == nil and api.narrow(item) == item)
api.clear(item)
assert(item.Parent == nil and api.count(folder) == 0)
folder.Name = "Tree"
assert(api.bridge(api["$engineHandle"](folder)) == "Tree")
assert(api.scopedInstances(folder) == 0)
local function rejects(reason, fn, ...)
    local ok, err = pcall(fn, ...)
    local cause = if type(err) == "table" then err.cause else err
    assert(not ok and string.find(tostring(cause), reason, 1, true), tostring(cause))
end
rejects("native Roblox instance was destroyed", api.staleNative, folder)
rejects("requires a live owner", api.endedNative)
assert(not pcall(api.unwindScoped, folder))
assert(api.count(folder) == 0)
local holder, child = rbx.Instance.new("Folder"), rbx.Instance.new("Folder")
child.Parent = holder
local parentHandle, childHandle = api["$engineHandle"](holder), api["$engineHandle"](child)
rejects("cloneIn", api.borrowedCopy, parentHandle)
rejects("cloneIn", api.copyLegacy, parentHandle)
assert(api.scopedCopy(parentHandle))
api.destroyBridge(parentHandle)
assert(not pcall(api.bridge, parentHandle) and not pcall(api.bridge, childHandle))
local character = rbx.Instance.new("Model")
character.Parent = folder
rejects("protected Engine handle", api.removeModel, api["$engineHandle"](character))
rejects("protected Engine handle", api.removeLegacy, api["$engineHandle"](character))
assert(character.Parent == folder)
local protectedTree = api["$engineHandle"](folder)
local sibling = rbx.Instance.new("Folder")
sibling.Parent = folder
rejects("protected Engine handle", api.disposeTree, api["$engineHandle"](character), folder)
local subtree = character.Parent
assert(subtree and subtree.Parent == folder)
for _, destroy in {api.clearTree, api.destroyBridge, api.destroyEngine} do
    rejects("protected Engine handle", destroy, protectedTree)
    assert(character.Parent == subtree and sibling.Parent == folder and api.count(folder) == 2)
end
character.Parent = nil
api.clearTree(protectedTree)
assert(api.count(folder) == 0)
character:Destroy()
local branch = rbx.Instance.new("Folder")
branch.Parent = folder
local leaf = rbx.Instance.new("Folder")
leaf.Parent = branch
local tree, descendant = api["$engineHandle"](folder), api["$engineHandle"](leaf)
api.clearTree(tree)
assert(api.count(folder) == 0 and api.bridge(tree) == "Tree")
assert(not pcall(api.bridge, descendant))
assert(api.change(part) == "Changed" and part.Name == "Changed")
assert(api.attrs(part) == false and part:GetAttribute("armed") == false)
assert(api.collections() == 42)
game:GetService("Lighting").ClockTime = 13.5
assert(api.env() == 13.5)
assert(api.root() == game)
assert(api.fruit()[1] == rbx.Enum.Font.Gotham.Value)
assert(api.mood()[1] == rbx.Enum.PlaybackState.Completed.Value)
assert(api.axis()[1] == rbx.Enum.Axis.X.Value)

local model = fake("Model")
local boundsFrame = rbx.CFrame.new(2, 3, 5)
function model:GetBoundingBox() return boundsFrame, rbx.Vector3.new(10, 4, 8) end
local bounds = api.modelBounds(model)
assert(table.isfrozen(bounds) and bounds.f_0[2] == 3 and bounds.f_1[3] == 8)

-- A real CFrame with a rotation row outside the rigidity tolerance.
boundsFrame = rbx.CFrame.new(0,0,0, 0.9999,0,0, 0,1,0, 0,0,1)
local drifted = rbx.Instance.new("Part")
drifted.CFrame = boundsFrame
local imported = table.pack(api["$fromCFrame"](drifted.CFrame))
assert(imported.n == 1 and imported[1] == nil)
rejects("R0001: invalid CFrame rotation", api.partFrame, drifted)
rejects("R0001: invalid CFrame rotation", api.modelBounds, model)
boundsFrame = rbx.CFrame.new(0, math.huge, 0)
rejects("R0001: nonfinite spatial component", api.modelBounds, model)
boundsFrame = rbx.Vector3.zero
rejects("expected CFrame, got Vector3", api.modelBounds, model)

local signal = fake("BindableEvent")
local invoke, removed = nil, 0
signal.Event = {Connect = function(_, fn)
    invoke = fn
    return {Disconnect = function() removed += 1 end}
end}
local connection = api.triggered(signal)
invoke(false)
assert(not pcall(invoke, 1, 2))
connection.close()
assert(removed == 1)
invoke(1, 2) -- queued notifications are ignored following disconnect
local handler = fake("BindableFunction")
function handler:Invoke(...) return self.OnInvoke(...) end
local older = api.reply(handler)
local newer = api.reply(handler)
older.close()
local packed = table.pack(handler:Invoke(false, nil, "tail", nil))
assert(packed.n == 4 and packed[1] == false and packed[3] == "tail" and packed[4] == nil)
local values = api.invoke(handler)
assert(values.n == 3 and values[1] == 1 and values[2] == false and values[3] == "ok")
newer.close()
assert(handler.OnInvoke == nil)
local echo = table.pack(api.echo()(nil, 12, false, nil))
assert(echo.n == 4 and echo[2] == 12 and echo[3] == false)
local raw = fake("Part")
local changes = signal.Event
mocks[changes] = "RBXScriptSignal"
function changes:Wait() return 7, nil end
function raw:GetPropertyChangedSignal(key) assert(key == "Name") return changes end
local watch = api.watch(raw)
invoke()
assert(not pcall(invoke, true))
watch.close()
local payload = api.awaitSignal(changes)
assert(payload[1] == 7 and payload.n == 2 and removed == 2)
local rawConnection = {Connected = true}
mocks[rawConnection] = "RBXScriptConnection"
function rawConnection:Disconnect() assert(self.Connected) self.Connected = false end
api.releaseNative(rawConnection)
api.releaseNative(rawConnection)
assert(not rawConnection.Connected)
local drag, constraints = fake("DragDetector"), 0
function drag:AddConstraintFunction(priority, callback)
    assert(priority == 3 and callback(42) == 42)
    constraints += 1
    local link = {Connected = true}
    mocks[link] = "RBXScriptConnection"
    function link:Disconnect()
        assert(self.Connected)
        self.Connected = false
        constraints -= 1
    end
    return link
end
local constraint = api.constrain(drag)
assert(constraints == 1)
api.scopedConstraint(drag)
assert(constraints == 1)
constraint.close()
assert(constraints == 0)
local container = fake("Folder")
function container:WaitForChild(...)
    assert(select("#", ...) == 1 and (...) == "Name")
    return item
end
assert(api.waitDefault(container) == item)
raw.AncestryChanged = changes
local sub = api.ancestry(raw)
invoke(raw, nil)
assert(not pcall(invoke, raw, container))
sub.close()
local physical = rbx.PhysicalProperties.new
local function checkPhysics(actual, expected)
    assert(typeof(actual) == "PhysicalProperties")
    for _, field in {"Density", "Friction", "Elasticity", "FrictionWeight", "ElasticityWeight", "AcousticAbsorption"} do
        assert(actual[field] == expected[field], field)
    end
end
checkPhysics(api.materialPhysics(), physical(rbx.Enum.Material.Neon))
checkPhysics(api.basicPhysics(), physical(2, 0.25, 0.5))
checkPhysics(api.weightedPhysics(), physical(2, 0.25, 0.5, 3, 4))
raw.CurrentPhysicalProperties = physical(2, 0.25, 0.5, 3, 4, 0.125)
local adjusted = api.adjustPhysics(raw, 0.75)
checkPhysics(adjusted, physical(2, 0.75, 0.5, 3, 4, 0.125))
assert(raw.CustomPhysicalProperties == adjusted and api.checkFriction(adjusted) == 0.75)
assert(raw.CurrentPhysicalProperties.Friction == 0.25)
assert(api.resetPhysics(raw) == nil and raw.CustomPhysicalProperties == nil)
local invalid = {Friction = math.huge}
mocks[invalid] = "PhysicalProperties"
rejects("nonfinite number", api.checkFriction, invalid)
local tint = api.tint(part)
assert(tint[1] == 12 and tint[2] == 34 and tint[3] == 56)
local move = api.motion(part)
assert(move[1] == 1 and move[2] == 3 and move[3] == 5)
local text = rbx.Instance.new("TextLabel")
assert(api.fontChoice(text)[1] == rbx.Enum.Font.Gotham.Value)
local source, target = rbx.Instance.new("Beam"), rbx.Instance.new("Beam")
source.Transparency = rbx.NumberSequence.new(0, 1)
api.fade(source, target)
assert(target.Transparency.Keypoints[2].Value == 1)
local frame = rbx.Instance.new("Frame")
api.batch(folder, frame)
assert(folder.Parent == frame)
print("passed")
