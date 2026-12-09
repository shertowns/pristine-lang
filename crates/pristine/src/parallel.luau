local function new_parallel_ops(
    parallel_workers: {[string]: (any, any) -> any},
    parallel_codecs: {[string]: any}?
): any
    local parallel_ops = {}
    local MAX_WORKERS = 8
    local DEFAULT_MIN_ITEMS = 16
    local pool_config: any = nil
    local in_worker = false
    local next_job_id = 0

    function parallel_ops.configure(pool: any)
        pool_config = pool
    end

    function parallel_ops.decodeShared(workerId: string, shared: any): any
        if shared == nil or parallel_codecs == nil then return shared end
        local codec = parallel_codecs[workerId]
        if codec ~= nil and codec.inShared ~= nil then
            return codec.inShared(shared)
        end
        return shared
    end

    function parallel_ops.runChunk(
        workerId: string,
        mode: string,
        items: any,
        inMask: {boolean}?,
        shared: any,
        startIdx: number,
        endIdx: number,
        hasOutSentinel: boolean
    ): ({any}, {boolean}?)
        local worker = parallel_workers[workerId]
        assert(worker ~= nil, "E0301: unknown parallel worker " .. tostring(workerId))
        local codec = if parallel_codecs ~= nil then parallel_codecs[workerId] else nil
        local inItem = if codec ~= nil then codec.inItem else nil
        local outPack = if codec ~= nil then codec.outPack else nil
        local count = math.max(0, endIdx - startIdx + 1)
        local out: {any} = table.create(count)
        local outMask: {boolean}? = if hasOutSentinel then table.create(count) else nil
        local prev = in_worker
        in_worker = true
        local ok, err = pcall(function()
            if mode == "map" then
                for j = 1, count do
                    local raw = if inMask ~= nil and not inMask[j] then nil else items[j]
                    if raw ~= nil and inItem ~= nil then
                        raw = inItem(raw)
                    end
                    local res = worker(raw, shared)
                    if outMask ~= nil then
                        if res == nil then
                            outMask[j] = false
                            out[j] = false
                        else
                            outMask[j] = true
                            out[j] = if outPack ~= nil then outPack(res) else res
                        end
                    else
                        out[j] = if res ~= nil and outPack ~= nil then outPack(res) else res
                    end
                end
            else
                for j = 1, count do
                    local res = worker(startIdx + j - 2, shared)
                    if outMask ~= nil then
                        if res == nil then
                            outMask[j] = false
                            out[j] = false
                        else
                            outMask[j] = true
                            out[j] = if outPack ~= nil then outPack(res) else res
                        end
                    else
                        out[j] = if res ~= nil and outPack ~= nil then outPack(res) else res
                    end
                end
            end
        end)
        in_worker = prev
        if not ok then
            error(err, 0)
        end
        return out, outMask
    end

    local function dispatch_pool(
        pool: any,
        workerId: string,
        mode: string,
        items: any,
        shared: any,
        n: number,
        inSentinel: any,
        outSentinel: any,
        restamp: ((any) -> any)?,
        packItem: ((any) -> any)?,
        packShared: ((any) -> any)?
    ): {any}?
        if in_worker or type(pool) ~= "table" or type(pool.actors) ~= "table" then
            return nil
        end
        local moduleScript = pool.moduleScript
        if moduleScript == nil then return nil end
        local makeBindable = pool.makeBindable
        local resume = pool.resume
        if type(makeBindable) ~= "function" or type(resume) ~= "function" then
            return nil
        end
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
        local nextStart = 1
        local inFlight = 0
        local firstErrIdx: number? = nil
        local firstErrMsg: any = nil
        local waiter = coroutine.running()
        local yielded = false
        local resumed = false
        local hasInSentinel = inSentinel ~= nil
        local hasOutSentinel = outSentinel ~= nil
        local sentShared: {[number]: boolean} = {}

        local function record_err(s: number, err: any)
            if firstErrIdx == nil or s < (firstErrIdx :: number) then
                firstErrIdx = s
                firstErrMsg = err
            end
        end

        local function send_next(actorIdx: number)
            if firstErrIdx ~= nil or nextStart > n then return end
            local s = nextStart
            local e = math.min(n, s + chunkSize - 1)
            nextStart = e + 1
            local sliceItems: any = nil
            local inMask: {boolean}? = nil
            if mode == "map" then
                local packOk, packErr = pcall(function()
                    local len = e - s + 1
                    sliceItems = table.create(len)
                    if hasInSentinel then
                        inMask = table.create(len)
                        for j = 1, len do
                            local raw = items[s + j - 1]
                            if raw == inSentinel then
                                (inMask :: {boolean})[j] = false
                                sliceItems[j] = false
                            else
                                (inMask :: {boolean})[j] = true
                                sliceItems[j] = if packItem ~= nil then packItem(raw) else raw
                            end
                        end
                    else
                        for j = 1, len do
                            local raw = items[s + j - 1]
                            sliceItems[j] = if packItem ~= nil and raw ~= nil then packItem(raw) else raw
                        end
                    end
                end)
                if not packOk then
                    record_err(s, packErr)
                    return
                end
            end
            local hasShared = false
            local sharedPayload: any = nil
            if wireShared ~= nil and not sentShared[actorIdx] then
                sentShared[actorIdx] = true
                hasShared = true
                sharedPayload = wireShared
            end
            inFlight += 1
            local sendOk, sendErr = pcall(function()
                actors[actorIdx]:SendMessage(
                    "pristine_parallel_chunk",
                    moduleScript,
                    actorIdx,
                    workerId,
                    mode,
                    sliceItems,
                    inMask,
                    sharedPayload,
                    s,
                    e,
                    reply,
                    jobId,
                    hasOutSentinel,
                    hasShared
                )
            end)
            if not sendOk then
                inFlight -= 1
                if hasShared then
                    sentShared[actorIdx] = nil
                end
                record_err(s, sendErr)
            end
        end

        local conn = reply.Event:Connect(function(
            evJobId: number,
            actorIdx: number,
            s: number,
            e: number,
            ok: boolean,
            chunkOut: any,
            outMask: {boolean}?
        )
            if evJobId ~= jobId then return end
            inFlight -= 1
            if ok then
                local unpackOk, unpackErr = pcall(function()
                    for j = 0, e - s do
                        local v: any
                        if hasOutSentinel and outMask ~= nil and not outMask[j + 1] then
                            v = outSentinel
                        else
                            v = chunkOut[j + 1]
                            if restamp ~= nil and v ~= nil then
                                v = restamp(v)
                            end
                        end
                        out[s + j] = v
                    end
                end)
                if not unpackOk then
                    record_err(s, unpackErr)
                end
            else
                record_err(s, chunkOut)
            end
            if nextStart <= n and firstErrIdx == nil then
                send_next(actorIdx)
            end
            if inFlight == 0 and yielded and not resumed then
                resumed = true
                resume(waiter)
            end
        end)

        for w = 1, workerCount do
            if nextStart > n or firstErrIdx ~= nil then break end
            send_next(w)
        end
        if inFlight > 0 then
            yielded = true
            coroutine.yield()
        end
        pcall(function() conn:Disconnect() end)
        if type(reply.Destroy) == "function" then
            pcall(function() reply:Destroy() end)
        end
        for actorIdx in sentShared do
            pcall(function()
                actors[actorIdx]:SendMessage("pristine_parallel_release", moduleScript, jobId)
            end)
        end
        if firstErrIdx ~= nil then
            error(firstErrMsg, 0)
        end
        return table.freeze(out)
    end

    function parallel_ops.map(
        workerId: string?,
        worker: (any, any) -> any,
        items: any,
        shared: any,
        inSentinel: any,
        outSentinel: any,
        restamp: ((any) -> any)?,
        packItem: ((any) -> any)?,
        packShared: ((any) -> any)?
    ): {any}
        local n = #items
        if n == 0 then return table.freeze({}) end
        if workerId ~= nil and pool_config ~= nil then
            local parallelOut = dispatch_pool(
                pool_config,
                workerId,
                "map",
                items,
                shared,
                n,
                inSentinel,
                outSentinel,
                restamp,
                packItem,
                packShared
            )
            if parallelOut ~= nil then return parallelOut end
        end
        local out: {any} = table.create(n)
        for i = 1, n do
            local raw = items[i]
            if inSentinel ~= nil and raw == inSentinel then raw = nil end
            local res = worker(raw, shared)
            out[i] = if res == nil and outSentinel ~= nil then outSentinel else res
        end
        return table.freeze(out)
    end

    function parallel_ops.range(
        workerId: string?,
        worker: (any, any) -> any,
        count: number,
        shared: any,
        outSentinel: any,
        restamp: ((any) -> any)?,
        packShared: ((any) -> any)?
    ): {any}
        local n = math.max(0, count)
        if n == 0 then return table.freeze({}) end
        if workerId ~= nil and pool_config ~= nil then
            local parallelOut = dispatch_pool(
                pool_config,
                workerId,
                "range",
                nil,
                shared,
                n,
                nil,
                outSentinel,
                restamp,
                nil,
                packShared
            )
            if parallelOut ~= nil then return parallelOut end
        end
        local out: {any} = table.create(n)
        for i = 1, n do
            local res = worker(i - 1, shared)
            out[i] = if res == nil and outSentinel ~= nil then outSentinel else res
        end
        return table.freeze(out)
    end
    return parallel_ops
end
