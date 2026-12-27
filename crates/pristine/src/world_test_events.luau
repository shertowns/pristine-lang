-- Only the isolated host synthesizes native signals. Every listener still
-- passes through the production subscription and disconnect guards.
local function connectedPlayer(_raw: any): boolean return true end
local function inGame(raw: any): boolean
    local workspace = engineService("Workspace")
    return raw == workspace or raw:IsDescendantOf(workspace)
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
                for _, notify in table.clone(listeners) do notify(value) end
            end,
        }
    end
    return registry[key]
end
local destroying: any = setmetatable({}, {__mode="k"})
local function destroyingSignal(raw: any): any return eventFor(destroying, raw) end
local worldTags: any = setmetatable({}, {__mode="k"})
local worldService = engineService("CollectionService")
do
    local added, removed = {}, {}
    local add, remove = worldService.AddTag, worldService.RemoveTag
    function worldService:GetInstanceAddedSignal(tag: string) return eventFor(added, tag) end
    function worldService:GetInstanceRemovedSignal(tag: string) return eventFor(removed, tag) end
    function worldService:AddTag(raw: any, tag: string)
        if self:HasTag(raw, tag) then return end
        add(self, raw, tag)
        if not worldTags[raw] then worldTags[raw] = {} end
        worldTags[raw][tag] = true
        if inGame(raw) and added[tag] then added[tag].fire(raw) end
    end
    function worldService:RemoveTag(raw: any, tag: string)
        if not self:HasTag(raw, tag) then return end
        remove(self, raw, tag)
        worldTags[raw][tag] = nil
        if inGame(raw) and removed[tag] then removed[tag].fire(raw) end
    end
end
local function testDestroy(raw: any)
    local nodes = raw:GetDescendants()
    table.insert(nodes, 1, raw)
    for _, node in nodes do
        if destroying[node] then destroying[node].fire(nil) end
        if worldTags[node] then
            local tags = {}
            for tag in worldTags[node] do table.insert(tags, tag) end
            table.sort(tags)
            for _, tag in tags do worldService:RemoveTag(node, tag) end
        end
    end
end
