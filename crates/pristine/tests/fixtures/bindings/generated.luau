local fs, luau, process = require("@lune/fs"), require("@lune/luau"), require("@lune/process")
local rbx = require("@lune/roblox")
local function load(path)
    local bytecode = luau.compile(fs.readFile(path), {optimizationLevel = tonumber(process.args[2])})
    return luau.load(bytecode)()
end
local function size(t)
    local n = 0
    for _ in t do n += 1 end
    return n
end
local api, plugin = load(process.args[1]), load(process.args[3])
local classes = api.classes
assert(size(classes) == tonumber(process.args[4]) and size(api.enums) == tonumber(process.args[5]))
assert(#api.api_sha256 == 64)
assert(classes.Plugin.call.CreateToolbar == nil and plugin.classes.Plugin.call.CreateToolbar)
assert(classes.Script.read.Source == nil and classes.Script.write.Source == nil)
assert(classes.AudioPlayer.read.IsPlaying and classes.AudioPlayer.write.IsPlaying == nil)
assert(classes.BasePart.new == nil and classes.Lighting.new == nil and classes.Lighting.getService)
assert(api.enums.Axis.Left == api.enums.Axis.X)
assert(api.enums.PlaybackState.Completed == rbx.Enum.PlaybackState.Completed.Value)
local cls = classes.StringValue
local folder = classes.Folder.new(rbx.Instance)
local item = cls.new(rbx.Instance)
cls.write.Parent(item, folder)
cls.write.Name(item, "Energy")
cls.write.Value(item, "full")
assert(cls.read.Value(item) == "full" and cls.read.Name(item) == "Energy")
assert(cls.write.ClassName == nil)
assert(classes.Folder.call.FindFirstChild(folder, "Energy") == item)
assert(classes.Folder.call.FindFirstChild(folder, "Energy", true) == item)
assert(not pcall(classes.Folder.call.FindFirstChild, folder))
assert(not pcall(classes.Folder.call.FindFirstChild, folder, "x", false, "extra"))
local model = {GetBoundingBox = function(self) return self, 42 end}
local a, b = classes.Model.call.GetBoundingBox(model)
assert(a == model and b == 42)
local event = {Event = {Connect = function(_, fn) return fn end}}
local fn = classes.BindableEvent.connect.Event(event, function(s) return s end)
assert(fn("ok") == "ok")
local callback = {}
classes.BindableFunction.install.OnInvoke(callback, function(...) return ... end)
local results = table.pack(callback.OnInvoke(1, nil, false, nil))
assert(results.n == 4 and results[3] == false)
classes.BindableFunction.install.OnInvoke(callback, nil)
assert(callback.OnInvoke == nil)
local echo = {Fire = function(_, ...) return ... end}
assert(select("#", classes.BindableEvent.call.Fire(echo, 1, 2, nil)) == 3)
local game = rbx.Instance.new("DataModel")
assert(classes.Lighting.getService(game) == game:GetService("Lighting"))
local stub = {}
function stub:GetAsync(...) return select("#", ...) end
function stub:PostAsync(...) return select("#", ...) end
function stub:WaitForChild(...) return select("#", ...) end
assert(classes.HttpService.call.GetAsync(stub, "url") == 1)
assert(classes.HttpService.call.PostAsync(stub, "url", "body") == 2)
assert(classes.Folder.call.WaitForChild(stub, "child") == 1)
assert(not pcall(classes.HttpService.call.PostAsync, stub, "url"))
assert(not pcall(classes.Folder.call.WaitForChild, stub))
print("passed")
