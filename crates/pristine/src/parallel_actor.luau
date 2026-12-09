--!strict
-- Reusable Roblox Parallel Luau Actor worker script.
-- Place inside each Actor in a fixed pool (recommended: 4..8 Actors).
local actor = script:GetActor()
assert(actor ~= nil, "Pristine parallel worker script must be parented under an Actor")

local moduleCache: {[ModuleScript]: any} = {}
local jobShared: {[ModuleScript]: {[number]: any}} = {}

actor:BindToMessage("pristine_parallel_release", function(moduleScript: ModuleScript, jobId: number)
    local byMod = jobShared[moduleScript]
    if byMod ~= nil then
        byMod[jobId] = nil
        if next(byMod) == nil then
            jobShared[moduleScript] = nil
        end
    end
end)

actor:BindToMessageParallel("pristine_parallel_chunk", function(
    moduleScript: ModuleScript,
    actorIdx: number,
    workerId: string,
    mode: string,
    items: any,
    inMask: any,
    shared: any,
    startIdx: number,
    endIdx: number,
    reply: BindableEvent,
    jobId: number,
    hasOutSentinel: boolean,
    hasShared: boolean?
)
    local ok, chunkOut, outMask = pcall(function()
        local mod = moduleCache[moduleScript]
        if mod == nil then
            task.synchronize()
            local g: any = _G
            local prevActor = g.__pristine_actor_vm
            g.__pristine_actor_vm = true
            local reqOk, reqRes = pcall(require, moduleScript)
            g.__pristine_actor_vm = prevActor
            if not reqOk then
                error(reqRes, 0)
            end
            mod = reqRes :: any
            moduleCache[moduleScript] = mod
            task.desynchronize()
        end
        local par = mod["$parallel"]
        local effectiveShared = shared
        if hasShared then
            if par.decodeShared ~= nil then
                effectiveShared = par.decodeShared(workerId, shared)
            end
            local byMod = jobShared[moduleScript]
            if byMod == nil then
                byMod = {}
                jobShared[moduleScript] = byMod
            end
            byMod[jobId] = effectiveShared
        elseif effectiveShared == nil then
            local byMod = jobShared[moduleScript]
            if byMod ~= nil then
                effectiveShared = byMod[jobId]
            end
        end
        return par.runChunk(
            workerId,
            mode,
            items,
            inMask,
            effectiveShared,
            startIdx,
            endIdx,
            hasOutSentinel
        )
    end)
    task.synchronize()
    reply:Fire(jobId, actorIdx, startIdx, endIdx, ok, chunkOut, outMask)
end)
