local fs = require("@lune/fs")
local luau = require("@lune/luau")
local process = require("@lune/process")
-- Only this native host can identify mock instances. Source cannot supply
-- its own class discriminator or receive a raw child.
local objects = {}
local env = {typeof = function(value) return if objects[value] then "Instance" else typeof(value) end}
local api = luau.load(fs.readFile(process.args[1]), {environment = env, injectGlobals = true})()
local destroyed = 0
local function instance(class, name)
    local obj = {ClassName = class, Name = name, children = {}, Archivable = true, IsPlaying = true}
    objects[obj] = true
    function obj:IsDescendantOf(root)
        local parent = self.Parent
        while parent do
            if parent == root then return true end
            parent = parent.Parent
        end
        return false
    end
    function obj:WaitForChild(child, seconds)
        assert(seconds > 0 and seconds < math.huge)
        return self.children[child]
    end
    function obj:Clone()
        if not self.Archivable then return nil end
        local copy = instance(self.ClassName, self.Name)
        function copy:Destroy() destroyed += 1 end
        return setmetatable(copy, {__newindex = function(t, key, value)
            if key == "Parent" then
                assert(not value.rejectChildren, "parent rejected child")
                value.children[t.Name] = t
            end
            rawset(t, key, value)
        end})
    end
    return obj
end
local root = instance("Folder", "root")
local audio = instance("AudioPlayer", "music")
local protected = instance("DataStore", "private")
root.children = {music = audio, private = protected, unknown = instance("FutureService", "unknown")}
local wrap = api["$engineHandle"]
local r = assert(wrap(root))
local child = api.lookup(r, "music", 1)
assert(child == wrap(audio) and child ~= audio and typeof(child) == "userdata")
assert(api.generalize(child) == child and api.playing(child) and not api.playing(r))
assert(api.title(child) == "music" and api.class(child) == "AudioPlayer")
api.rename(child, "renamed")
assert(audio.Name == "renamed" and api.title(child) == "renamed")
assert(not api.lookup(r, "missing", 1) and not api.lookup(r, "unknown", 1) and not api.lookup(r, "private", 1))
assert(not wrap(protected) and not wrap({ClassName = "AudioPlayer"}))
assert(not pcall(api.class, protected) and not pcall(api.generalize, r) and not pcall(api.lookup, child, "music", 1))
for _, timeout in {0, -1, math.huge, 0/0} do assert(not pcall(api.lookup, r, "music", timeout)) end
assert(api.cloneAndDispose(child) and destroyed == 1)
audio.Archivable = false
assert(not api.cloneAndDispose(child) and destroyed == 1)
audio.Clone = function() return protected end
assert(not api.cloneAndDispose(child) and destroyed == 1)
local function checkCounts(acquired, released, transferred)
    local counts = api["$engineCounts"]()
    assert(counts.acquired == acquired and counts.released == released and counts.transferred == transferred)
end
local template = instance("Folder", "copy")
local source = wrap(template)
local borrowed = api.cloneTo(source, r)
assert(borrowed ~= source and api.title(borrowed) == "copy")
assert(root.children.copy.Parent == root and api.lookup(r, "copy", 1) == borrowed)
checkCounts(2, 1, 1)
template.Archivable = false
assert(api.cloneTo(source, r) == r)
checkCounts(2, 1, 1)
template.Archivable = true
root.rejectChildren = true
local ok, failure = pcall(api.cloneTo, source, r)
assert(not ok and string.find(tostring(failure), "parent rejected child", 1, true))
assert(destroyed == 2 and wrap(root.children.copy) == borrowed)
checkCounts(3, 2, 1)
audio.IsPlaying = 1
assert(not pcall(api.playing, child))
local middle = instance("Folder", "middle")
middle.Parent = root
audio.Parent = middle
assert(not api.rebound(child, r))
assert(api.renameDescendant(child, r, "nested") and audio.Name == "nested")
audio.Parent = nil
assert(not api.renameDescendant(child, r, "detached") and audio.Name == "nested")
audio.IsDescendantOf = function() return 1 end
assert(not pcall(api.renameDescendant, child, r, "invalid"))
audio.ClassName = "DataStore"
assert(not pcall(api.title, child) and not pcall(api.generalize, child))

-- Exercise the ordinary Lune Instance discriminator and methods as well.
local nativeApi = luau.load(fs.readFile(process.args[1]))()
local rbx = require("@lune/roblox")
local folder = rbx.Instance.new("Folder")
local handle = assert(nativeApi["$engineHandle"](folder))
assert(nativeApi.class(handle) == "Folder")
nativeApi.rename(handle, "local fixture")
assert(folder.Name == "local fixture" and nativeApi.cloneAndDispose(handle))
assert(not pcall(api.title, handle))
local nativeChild = rbx.Instance.new("Folder")
nativeChild.Parent = folder
local ch = assert(nativeApi["$engineHandle"](nativeChild))
assert(nativeApi.renameDescendant(ch, handle, "nested") and nativeChild.Name == "nested")
nativeChild.Parent = nil
assert(not nativeApi.renameDescendant(ch, handle, "bad"))
nativeChild:Destroy()
folder:Destroy()
