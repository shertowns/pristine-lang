-- ReplicatedFirst can run before ReplicatedStorage has arrived. Wait at
-- module load, never inside a no_yield sender, listener or transaction.
local function wire_ready(names: {string})
    local deadline = os.clock() + 30
    local function child(parent: any, name: string): any
        local found = parent:FindFirstChild(name)
        if found then return found end
        local remaining = deadline - os.clock()
        if remaining <= 0 then return nil end
        return parent:WaitForChild(name, remaining)
    end
    local storage = game:GetService("ReplicatedStorage")
    local folder = assert(child(storage, "Remotes"), "missing ReplicatedStorage.Remotes")
    assert(folder:IsA("Folder"), "expected Folder ReplicatedStorage.Remotes")
    for _, name in names do
        local event = assert(child(folder, name), "missing remote event " .. name)
        assert(event:IsA("RemoteEvent"), "expected RemoteEvent " .. name)
    end
end
