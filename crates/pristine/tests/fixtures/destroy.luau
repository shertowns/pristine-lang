local fs, luau, process = require("@lune/fs"), require("@lune/luau"), require("@lune/process")
local Instance = require("@lune/roblox").Instance
local bytecode = luau.compile(fs.readFile(process.args[1]), {optimizationLevel = tonumber(process.args[2])})
local root, leaf = {ClassName="Folder"}, {ClassName="Part"}
local api = luau.load(bytecode,{injectGlobals=true,environment={
    _G={}, task={defer=error,delay=error}, game={GetService=function(_,n) assert(n=="CollectionService") return {} end,BindToClose=function() end},
    typeof=function(v) return if v==root or v==leaf then "Instance" else typeof(v) end,
}})()
local wrap = api["$engineHandle"]
local function tree()
    local parent = Instance.new("Folder")
    local middle = Instance.new("Folder")
    local child = Instance.new("Part")
    middle.Parent, child.Parent = parent, middle
    return wrap(parent), wrap(child)
end
assert(api.inspect(tree()))
local ok, err = pcall(api.tag_after_destroy, tree())
assert(not ok and string.find(tostring(err),"E0301",1,true),tostring(err))

-- Destruction can reenter through a signal or fail before changing the tree.
local attempts, childCalls = 0, 0
local r, c = wrap(root), wrap(leaf)
function root:GetDescendants() return {leaf} end
function leaf:GetDescendants() return {} end
function leaf:Destroy() childCalls+=1 end
function root:Destroy()
    attempts+=1
    api.remove(c)
    if attempts==1 then error("locked") end
end
local accepted, reason=pcall(api.remove,r)
assert(not accepted and string.find(tostring(reason),"locked",1,true))
assert(api.inspect(r,c))
assert(attempts==2 and childCalls==0)
print("confirmed")
