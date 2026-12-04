-- Each linked realm owns one override stack. Only its newest live session drives
-- the camera. The baseline belongs to the actual camera instance sampled that frame.
local function cameraOverrides(
    service: (string) -> any,
    register: (any, number?, (number) -> any) -> true,
    frame: (any) -> any
)
    type Session = {last: any?}
    type Baseline = {camera: any, kind: any, pose: any}
    local sessions: {Session} = {}
    local baseline: Baseline? = nil
    local function restore()
        local saved = baseline
        baseline = nil
        if saved then
            local ok, fault = pcall(function()
                saved.camera.CFrame = saved.pose
                saved.camera.CameraType = saved.kind
                return true
            end)
            -- Roblox may destroy the displaced CurrentCamera before the next render.
            if not ok and saved.camera.Parent ~= nil then error(fault, 0) end
        end
    end
    local function show(workspace: any, pose: any)
        local camera = workspace.CurrentCamera
        if baseline and baseline.camera ~= camera then restore() end
        if camera == nil or pose == nil then restore(); return end
        if not baseline then
            baseline = {camera=camera, kind=camera.CameraType, pose=camera.CFrame}
        end
        local env: any = getfenv()
        local active, saved = sessions[#sessions], baseline
        camera.CameraType = env.Enum.CameraType.Scriptable
        -- Setting a property can synchronously run game listeners.
        if sessions[#sessions] == active and baseline == saved then
            if workspace.CurrentCamera == camera then camera.CFrame = pose else restore() end
        end
    end
    return function(owner: any, priority: number, sample: (number) -> any): true
        local workspace = service("Workspace")
        local session: Session = {last=nil}
        local disconnect: () -> () = function() end
        register({own = function(drop: () -> ()) disconnect = drop end}, priority, function(dt: number): boolean
            if sessions[#sessions] ~= session then return true end
            local camera = workspace.CurrentCamera
            if baseline and baseline.camera ~= camera then restore() end
            if camera == nil then return true end
            local pose = frame(sample(dt))
            -- Game callbacks can re-enter the host and replace the session or the camera.
            if sessions[#sessions] == session and workspace.CurrentCamera == camera then
                session.last = pose
                show(workspace, pose)
            elseif baseline and baseline.camera ~= workspace.CurrentCamera then
                restore()
            end
            return true
        end)
        table.insert(sessions, session)
        owner.own(function()
            local at = table.find(sessions, session)
            if not at then return end
            local top = at == #sessions
            table.remove(sessions, at)
            local ok, fault = pcall(function() disconnect(); return true end)
            if top then
                local previous = sessions[#sessions]
                show(workspace, if previous then previous.last else nil)
            end
            if not ok then error(fault, 0) end
        end)
        return true
    end
end
