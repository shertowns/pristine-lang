type ParallelTransform = (unknown) -> unknown
type ParallelCodec = {
    read inItem: ParallelTransform?,
    read inShared: ParallelTransform?,
    read outPack: ParallelTransform?,
}
type ParallelActor = { read SendMessage: (ParallelActor, string, ...unknown) -> () }
type ParallelListener = (number, number, number, number, boolean, unknown, {boolean}?) -> ()
type ParallelConnection = { read Disconnect: (ParallelConnection) -> () }
type ParallelEvent = { read Connect: (ParallelEvent, ParallelListener) -> ParallelConnection }
type ParallelReply = { read Event: ParallelEvent, read Destroy: ((ParallelReply) -> ())? }
type ParallelPool = {
    read actors: {ParallelActor}?,
    read moduleScript: unknown,
    read makeBindable: (() -> ParallelReply?)?,
    read resume: ((thread) -> ())?,
    read minItems: number?,
}

local function new_parallel_ops(
    parallel_workers: {[string]: (any, any) -> any},
    parallel_codecs: {[string]: ParallelCodec?}?
)
    local parallel_ops = {}
    local MAX_WORKERS, DEFAULT_MIN_ITEMS = 8, 16
    local pool_config: ParallelPool? = nil
    local in_worker = false
    local next_job_id = 0

    function parallel_ops.configure(pool: ParallelPool?) pool_config = pool end

    function parallel_ops.decodeShared(workerId: string, shared: any): any
        if shared == nil then return shared end
        local codec = if parallel_codecs ~= nil then parallel_codecs[workerId] else nil
        return if codec ~= nil and codec.inShared ~= nil then codec.inShared(shared) else shared
    end

    function parallel_ops.runChunk(
        workerId: string, mode: string, items: any, inMask: {boolean}?,
        shared: any, startIdx: number, endIdx: number, hasOutSentinel: boolean
    ): ({any}, {boolean}?)
        local worker = parallel_workers[workerId]
        assert(worker ~= nil, "E0301: unknown parallel worker " .. tostring(workerId))
        local codec = if parallel_codecs ~= nil then parallel_codecs[workerId] else nil
        local decodeItem = if codec ~= nil then codec.inItem else nil
        local encodeResult = if codec ~= nil then codec.outPack else nil
        local count = math.max(0, endIdx - startIdx + 1)
        local out: {any} = table.create(count)
        local outMask = if hasOutSentinel then table.create(count) :: {boolean} else nil
        local prev = in_worker
        in_worker = true
        local ok, err = pcall(function()
            -- Solver V2 narrows optional callbacks and masks when they are local to the closure.
            local inItem, outPack = decodeItem, encodeResult
            local inputMask, outputMask = inMask, outMask
            local isMap = mode == "map"
            for j = 1, count do
                local arg: any
                if isMap then
                    arg = if inputMask ~= nil and not inputMask[j] then nil else items[j]
                    if arg ~= nil and inItem ~= nil then arg = inItem(arg) end
                else
                    arg = startIdx + j - 2
                end
                local res = worker(arg, shared)
                if outputMask ~= nil then
                    if res == nil then
                        outputMask[j] = false; out[j] = false
                    else
                        outputMask[j] = true
                        out[j] = if outPack ~= nil then outPack(res) else res
                    end
                else
                    out[j] = if res ~= nil and outPack ~= nil then outPack(res) else res
                end
            end
        end)
        in_worker = prev
        if not ok then error(err, 0) end
        return out, outMask
    end

    local function dispatch_pool(
        pool: ParallelPool, workerId: string, mode: string, items: any, shared: any, n: number,
        inSentinel: any, outSentinel: any, restamp: ParallelTransform?,
        packItem: ParallelTransform?, packShared: ParallelTransform?
    ): {any}?
        if in_worker or type(pool) ~= "table" or type(pool.actors) ~= "table" then return nil end
        local moduleScript = pool.moduleScript
        local makeBindable, resume = pool.makeBindable, pool.resume
        if moduleScript == nil or type(makeBindable) ~= "function" or type(resume) ~= "function" then return nil end
        local minItems = if type(pool.minItems) == "number" then pool.minItems else DEFAULT_MIN_ITEMS
        if n < minItems then return nil end
        local actors = pool.actors
        local workerCount = math.min(#actors, MAX_WORKERS)
        if workerCount < 2 then return nil end
        local wireShared = if shared ~= nil and packShared ~= nil then packShared(shared) else shared
        local reply = makeBindable()
        if reply == nil then return nil end
        next_job_id += 1
        local jobId = next_job_id
        local chunkSize = math.max(1, math.ceil(n / (workerCount * 4)))
        local out: {any} = table.create(n)
        local nextStart, inFlight = 1, 0
        local firstErrIdx: number?, firstErrMsg: any = nil, nil
        local waiter = coroutine.running()
        local yielded, resumed = false, false
        local hasInSentinel, hasOutSentinel = inSentinel ~= nil, outSentinel ~= nil
        local sentShared: {[number]: boolean} = {}

        local function record_err(s: number, err: any)
            if firstErrIdx == nil or s < (firstErrIdx :: number) then
                firstErrIdx, firstErrMsg = s, err
            end
        end

        local function send_next(actorIdx: number)
            if firstErrIdx ~= nil or nextStart > n then return end
            local s = nextStart
            local e = math.min(n, s + chunkSize - 1)
            nextStart = e + 1
            local sliceItems: any, inMask: {boolean}? = nil, nil
            if mode == "map" then
                local packOk, packErr = pcall(function()
                    local pack = packItem
                    local len = e - s + 1
                    sliceItems = table.create(len)
                    if hasInSentinel then
                        local mask = table.create(len) :: {boolean}
                        inMask = mask
                        for j = 1, len do
                            local raw = items[s + j - 1]
                            if raw == inSentinel then
                                mask[j] = false; sliceItems[j] = false
                            else
                                mask[j] = true
                                sliceItems[j] = if pack ~= nil then pack(raw) else raw
                            end
                        end
                    else
                        for j = 1, len do
                            local raw = items[s + j - 1]
                            sliceItems[j] = if pack ~= nil and raw ~= nil then pack(raw) else raw
                        end
                    end
                end)
                if not packOk then record_err(s, packErr); return end
            end
            local hasShared, sharedPayload: any = false, nil
            if wireShared ~= nil and not sentShared[actorIdx] then
                sentShared[actorIdx], hasShared, sharedPayload = true, true, wireShared
            end
            inFlight += 1
            local sendOk, sendErr = pcall(function()
                actors[actorIdx]:SendMessage(
                    "pristine_parallel_chunk", moduleScript, actorIdx, workerId, mode,
                    sliceItems, inMask, sharedPayload, s, e, reply, jobId, hasOutSentinel, hasShared
                )
            end)
            if not sendOk then
                inFlight -= 1
                if hasShared then sentShared[actorIdx] = nil end
                record_err(s, sendErr)
            end
        end

        local conn = reply.Event:Connect(function(
            evJobId: number, actorIdx: number, s: number, e: number,
            ok: boolean, chunkOut: any, outMask: {boolean}?
        )
            if evJobId ~= jobId then return end
            inFlight -= 1
            if ok then
                local unpackOk, unpackErr = pcall(function()
                    local mask, stamp = outMask, restamp
                    for j = 0, e - s do
                        local v: any
                        if hasOutSentinel and mask ~= nil and not mask[j + 1] then
                            v = outSentinel
                        else
                            v = chunkOut[j + 1]
                            if stamp ~= nil and v ~= nil then v = stamp(v) end
                        end
                        out[s + j] = v
                    end
                end)
                if not unpackOk then record_err(s, unpackErr) end
            else
                record_err(s, chunkOut)
            end
            if nextStart <= n and firstErrIdx == nil then send_next(actorIdx) end
            if inFlight == 0 and yielded and not resumed then
                resumed = true
                resume(waiter)
            end
        end)

        for w = 1, workerCount do
            if nextStart > n or firstErrIdx ~= nil then break end
            send_next(w)
        end
        if inFlight > 0 then yielded = true; coroutine.yield() end
        pcall(function() conn:Disconnect() end)
        if type(reply.Destroy) == "function" then pcall(function() reply:Destroy() end) end
        for actorIdx in sentShared do
            pcall(function() actors[actorIdx]:SendMessage("pristine_parallel_release", moduleScript, jobId) end)
        end
        if firstErrIdx ~= nil then error(firstErrMsg, 0) end
        return table.freeze(out)
    end

    local function runOp(
        mode: string, workerId: string?, worker: (any, any) -> any, items: any, n: number,
        shared: any, inSentinel: any, outSentinel: any, restamp: ParallelTransform?,
        packItem: ParallelTransform?, packShared: ParallelTransform?
    ): {any}
        if n <= 0 then return table.freeze({} :: {unknown}) end
        if workerId ~= nil and pool_config ~= nil then
            local parallelOut = dispatch_pool(
                pool_config, workerId, mode, items, shared, n,
                inSentinel, outSentinel, restamp, packItem, packShared
            )
            if parallelOut ~= nil then return parallelOut end
        end
        local out: {any} = table.create(n)
        local isMap = mode == "map"
        for i = 1, n do
            local arg: any
            if isMap then
                arg = items[i]
                if inSentinel ~= nil and arg == inSentinel then arg = nil end
            else
                arg = i - 1
            end
            local res = worker(arg, shared)
            out[i] = if res == nil and outSentinel ~= nil then outSentinel else res
        end
        return table.freeze(out)
    end

    function parallel_ops.map(
        workerId: string?, worker: (any, any) -> any, items: any, shared: any,
        inSentinel: any, outSentinel: any, restamp: ParallelTransform?,
        packItem: ParallelTransform?, packShared: ParallelTransform?
    ): {any}
        return runOp("map", workerId, worker, items, #items, shared, inSentinel, outSentinel, restamp, packItem, packShared)
    end

    function parallel_ops.range(
        workerId: string?, worker: (any, any) -> any, count: number, shared: any,
        outSentinel: any, restamp: ParallelTransform?, packShared: ParallelTransform?
    ): {any}
        if count > 16777216 then error("R0002: array size exceeds runtime limit", 0) end
        return runOp("range", workerId, worker, nil, math.max(0, count), shared, nil, outSentinel, restamp, nil, packShared)
    end
    return parallel_ops
end
