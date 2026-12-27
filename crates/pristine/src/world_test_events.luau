-- Only the isolated host synthesizes native signals. Every listener still
-- passes through the production subscription and disconnect guards.
local function connectedPlayer(_raw: any): boolean return true end
local function inGame(raw: any): boolean
    if disposed[raw] then return false end
    local workspace = engineService("Workspace")
    return raw == workspace or raw:IsDescendantOf(workspace)
end

-- Each signal connection gets a turn, even when an earlier listener fails.
-- Return the primary report and retain failures from other nodes and tags.
local function notifyWorld(first: any, action: any, value: any): any
    local ok, err = xpcall(function() action(value); return true end, task_state.capture)
    if ok then return first end
    if not first or task_state.isCancelled(first) then return err end
    if not task_state.isCancelled(err) then table.insert(first.attached,err) end
    return first
end

local function eventFor(registry: any, key: any): any
    if not registry[key] then
        local listeners: {any} = {}
        registry[key] = {
            Connect = function(_signal: any, fn: any)
                table.insert(listeners, fn)
                return {Disconnect = function()
                    local i = table.find(listeners, fn)
                    if i then table.remove(listeners, i) end
                end}
            end,
            fire = function(value: any)
                local failure: any = nil
                for _, notify in table.clone(listeners) do
                    failure = notifyWorld(failure,notify,value)
                end
                if failure then error(failure,0) end
            end,
        }
    end
    return registry[key]
end
local destroying: any = setmetatable({}, {__mode="k"})
local function destroyingSignal(raw: any): any return eventFor(destroying, raw) end
local worldService = engineService("CollectionService")
local added, removed = {}, {}
function worldService:GetInstanceAddedSignal(tag: string) return eventFor(added, tag) end
function worldService:GetInstanceRemovedSignal(tag: string) return eventFor(removed, tag) end
function worldService:AddTag(raw: any, tag: string)
    if raw:HasTag(tag) then return end
    raw:AddTag(tag)
    if inGame(raw) and added[tag] then added[tag].fire(raw) end
end
function worldService:RemoveTag(raw: any, tag: string)
    if not raw:HasTag(tag) then return end
    raw:RemoveTag(tag)
    if inGame(raw) and removed[tag] then removed[tag].fire(raw) end
end
local function subtree(raw: any): {any}
    local nodes = raw:GetDescendants()
    table.insert(nodes, 1, raw)
    return nodes
end
local function testParent(raw: any)
    local failure: any = nil
    for _, node in subtree(raw) do
        if inGame(node) then
            local tags = node:GetTags()
            table.sort(tags)
            for _, tag in tags do
                if added[tag] and inGame(node) and node:HasTag(tag) then
                    failure = notifyWorld(failure,added[tag].fire,node)
                end
            end
        end
    end
    if failure then error(failure,0) end
end
local function testDestroy(raw: any)
    if disposing[raw] or disposed[raw] then return end
    local nodes: {any} = {}
    local failure: any = nil
    local function notify(signal: any, value: any)
        if signal then failure = notifyWorld(failure,signal.fire,value) end
    end
    for _, node in subtree(raw) do
        if not disposing[node] and not disposed[node] then
            disposing[node] = true
            table.insert(nodes,node)
        end
    end
    for _, node in nodes do notify(destroying[node],nil) end
    local removals: {any} = {}
    for _, node in nodes do
        if inGame(node) then
            local tags = node:GetTags()
            table.sort(tags)
            for _, tag in tags do table.insert(removals,{node,tag}) end
        end
    end
    raw.Parent = nil
    for _, node in nodes do disposed[node], disposing[node] = true, nil end
    for _, item in removals do notify(removed[item[2]], item[1]) end
    raw:Destroy()
    if failure then error(failure,0) end
end
if testWorld then testWorld.destroyCharacter = testDestroy end
