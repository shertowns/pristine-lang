-- Pinned one-key adapter. Only UpdateAsync and the trusted codec cross this boundary.
type StoreResult<R> = {status: "Confirmed", outcome: R} | {status: "Pending"} | {status: "NewerSchema"} | {status: "Invalid"}
type StoreUpdate = (string, (any, any?) -> (any, {number}?, any?)) -> any
type StoreCodec<S> = {
    schema: string, version: number, initial: () -> S,
    decode: (number, any) -> S, encode: (S, any) -> any,
}
type StorePolicy<R> = {
    prior: (any) -> (boolean, R?),
    decide: (any?, R) -> (any?, R),
}
local function store_bind<S, Q, R>(update: StoreUpdate, codec: StoreCodec<S>, transition: (S, Q) -> (S?, R), policy: StorePolicy<R>?): (string, Q) -> StoreResult<R>
    return function(key: string, request: Q): StoreResult<R>
        local last: StoreResult<R> = {status="Pending"}
        local writing = false
        local ok, committed = pcall(update, key, function(raw: any, info: any?): (any, {number}?, any?)
            last = {status="Pending"}
            writing = false
            local success, nextValue, outcome = pcall(function(): (any, R?)
                local previous: S
                if raw == nil then
                    previous = codec.initial()
                else
                    assert(type(raw) == "table" and raw.schema == codec.schema, "invalid schema")
                    local version = raw.version
                    assert(type(version) == "number" and version >= 1 and version % 1 == 0, "invalid version")
                    if version > codec.version then
                        last = {status="NewerSchema"}
                        return nil, nil
                    end
                    previous = codec.decode(version, raw.fields)
                end
                if policy then
                    local found, prior = policy.prior(raw)
                    if found then return nil, prior end
                end
                local replacement, result = transition(previous, request)
                if replacement == nil then
                    if policy then return policy.decide(nil, result) end
                    return nil, result
                end
                local envelope: any = if raw then table.clone(raw) else {}
                envelope.schema, envelope.version = codec.schema, codec.version
                envelope.fields = codec.encode(replacement, if raw then raw.fields else nil)
                if policy then return policy.decide(envelope, result) end
                return envelope, result
            end)
            if not success then last = {status="Invalid"}; return nil, nil, nil end
            if last.status == "NewerSchema" then return nil, nil, nil end
            last = {status="Confirmed", outcome=outcome :: R}
            writing = nextValue ~= nil
            if writing and info then return nextValue, info:GetUserIds(), info:GetMetadata() end
            return nextValue, nil, nil
        end)
        if not ok or (writing and committed == nil) then return {status="Pending"} end
        return last
    end
end
