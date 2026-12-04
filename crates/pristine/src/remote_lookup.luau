local function wire_lookup(name: string): any
    local storage = game:GetService("ReplicatedStorage")
    local folder = assert(storage:FindFirstChild("Remotes"), "missing ReplicatedStorage.Remotes")
    local event = assert(folder:FindFirstChild(name), "missing remote event " .. name)
    assert(event:IsA("RemoteEvent"), "expected RemoteEvent " .. name)
    return event
end
