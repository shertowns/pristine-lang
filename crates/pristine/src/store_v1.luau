-- Pinned one-key adapter. Only UpdateAsync and the trusted codec cross this boundary.
type StoreResult<R> = {status: "Confirmed", outcome: R} | {status: "Pending"} | {status: "NewerSchema"} | {status: "Invalid"}
type StoreUpdate = (string, (any, any?) -> (any, {number}?, any?)) -> any
type StoreCodec<S> = {
    schema: string, version: number, initial: () -> S,
    decode: (number, any) -> S, encode: (S, any) -> any,
}
local function store_bind<S, Q, R>(update: StoreUpdate, codec: StoreCodec<S>, transition: (S, Q) -> (S?, R)): (string, Q) -> StoreResult<R>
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
                local replacement, result = transition(previous, request)
                if replacement == nil then return nil, result end
                local envelope: any = if raw then table.clone(raw) else {}
                envelope.schema, envelope.version = codec.schema, codec.version
                envelope.fields = codec.encode(replacement, if raw then raw.fields else nil)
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
