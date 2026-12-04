local released = require("./released")
local candidate = require("./candidate")

for _, module in {released, candidate} do
    for _, has99 in {true, false} do
        local committed
        local host = {UpdateAsync = function(_, key, transform)
            assert(key == "wallet")
            for attempt = 1, 2 do
                local fields = {["10"] = 14 + attempt, ["89"] = {attempt = attempt}}
                if has99 then fields["99"] = {carry = true} end
                local row = {schema = "game.account", version = 1, fields = fields, extra = attempt}
                local ids, metadata = {40 + attempt}, {attempt = attempt}
                local nextRow, outIds, outMetadata = transform(row, {
                    GetUserIds = function() return ids end,
                    GetMetadata = function() return metadata end,
                })
                if nextRow then
                    assert(ids == outIds and metadata == outMetadata)
                    assert(nextRow.extra == attempt and nextRow.fields["89"].attempt == attempt)
                    if has99 then assert(nextRow.fields["99"].carry) end
                end
                if attempt == 2 then committed = nextRow end
            end
            if committed then error("lost confirmation") end
        end}
        local function buy(store, item)
            return module["$robloxStore"](store)("wallet", module.request("same", item))
        end
        local result = buy(host, "potion")
        if module == candidate and not has99 then
            assert(result.status == "Invalid" and committed == nil)
        else
            assert(result.status == "Pending" and committed.version == 2)
            assert(committed.fields["10"] == 12 and committed.fields["20"].potion == 1)
            local replay = {UpdateAsync = function(_, key, transform)
                assert(key == "wallet" and transform(committed, nil) == nil)
            end}
            local reply = buy(replay, "potion")
            assert(reply.status == "Confirmed" and reply.outcome.tag == "Granted" and reply.outcome.p_0 == 12)
            assert(buy(replay, "other").outcome.tag == "Conflict")
        end
    end
end
