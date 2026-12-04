--!strict
-- The server owns the campaign catalog and obtains the buyer from its authenticated request.
type Module = {
    reserve: (string) -> any, grant: (string) -> any, settle: (string, boolean) -> any,
    head: () -> any, inspect: (string) -> any, status: (any) -> {tag: string},
    previous: (any) -> string,
}
type Update = (string, any) -> {status: string, outcome: any?}
local function open(api: Module, update: Update, code: string)
    assert(#code >= 1 and #code <= 40 and string.match(code, "^[%w_%-]+$"), "invalid campaign ID")
    local campaign = "campaign:" .. code
    local function step(key: string, cmd: any): (string, string)
        local reply = update(key, cmd)
        if reply.status ~= "Confirmed" then return reply.status, "" end
        return api.status(reply.outcome).tag, api.previous(reply.outcome)
    end
    local function complete(user: string): string
        local grant = step("player:" .. user, api.grant(code))
        if grant ~= "Granted" and grant ~= "Refused" then return grant end
        local result = step(campaign, api.settle(user, grant == "Granted"))
        return result
    end
    local function redeem(userId: number): string
        assert(userId >= 1 and userId <= 9007199254740991 and userId % 1 == 0, "invalid player ID")
        local user = string.format("%.0f", userId)
        local status = step(campaign, api.reserve(user))
        return if status == "Held" then complete(user) else status
    end
    -- A bounded scan can resume at the returned cursor. Each completed scan starts again
    -- at the head so reservations inserted during a previous scan are eventually visited.
    type Deferred = {user: string, reason: string}
    local function reconcile(cursor: string?, budget: number): (string, string?, {Deferred})
        assert(budget >= 1 and budget <= 1024 and budget % 1 == 0, "invalid batch size")
        local deferred: {Deferred} = {}
        local current = cursor
        if current == nil then
            local status, first = step(campaign, api.head())
            if status ~= "Absent" then return status, nil, deferred end
            current = first
        end
        for _ = 1, budget do
            if current == "" then break end
            local user = assert(current)
            local state, previous = step(campaign, api.inspect(user))
            if state == "Held" then
                local result = complete(user)
                if result ~= "Granted" and result ~= "Refused" then
                    table.insert(deferred, {user = user, reason = result})
                end
            elseif state ~= "Granted" and state ~= "Refused" then
                return state, user, deferred
            end
            current = previous
        end
        if current == "" then
            return if #deferred == 0 then "Complete" else "Retry", nil, deferred
        end
        return "Continue", current, deferred
    end
    return {redeem = redeem, reconcile = reconcile}
end
return {open = open}
