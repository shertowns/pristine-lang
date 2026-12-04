local function lookupScene(path: {string}, class: string): EngineHandle?
    if sceneRoot == nil then return nil end
    local current: any = sceneRoot:FindService(path[1])
    if current == nil then return nil end
    for i = 2, #path do
        local found: any = nil
        for _, child in current:GetChildren() do
            if child.Name == path[i] then
                if found ~= nil then return nil end
                found = child
            end
        end
        if found == nil then return nil end
        if i < #path and found.ClassName ~= "Folder" and found.ClassName ~= "Model" then return nil end
        current = found
    end
    if current.ClassName ~= class then return nil end
    return engine.wrap(current)
end
