local function scoreValue(value: any): number
    if type(value) ~= "number" or math.abs(value) > 9007199254740991 or value % 1 ~= 0 then
        error("invalid ordered score", 0)
    end
    return value
end

local function orderedBest(name: string, key: string, score: number, low: boolean, id: number, sealValue: any): any
    local ok, best = pcall(function(): number
        if #name == 0 or #name > 50 or #key == 0 or #key > 50 then error("invalid ordered store or key", 0) end
        local store = engineService("DataStoreService"):GetOrderedDataStore(text(name))
        local retained: number? = nil
        local committed = store:UpdateAsync(text(key), function(old: any): number?
            retained = nil
            if old ~= nil then
                local previous = scoreValue(old)
                if (low and previous <= score) or (not low and previous >= score) then
                    retained = previous
                    return nil
                end
            end
            return score
        end)
        return scoreValue(if committed == nil then retained else committed)
    end)
    return wrapResult(ok, best, id, sealValue)
end

local function orderedTop(name: string, low: boolean, limit: number, row: number, id: number, sealValue: <T>(number, T) -> T): any
    type OrderedRow = {f_0: string, f_1: number}
    local ok, rows = pcall(function(): {OrderedRow}
        if #name == 0 or #name > 50 or limit < 1 or limit > 100 then error("invalid ordered store or page size", 0) end
        local store = engineService("DataStoreService"):GetOrderedDataStore(text(name))
        local page = store:GetSortedAsync(low, limit):GetCurrentPage()
        local result: {OrderedRow} = {}
        local seen: {[string]: boolean} = {}
        for _, entry in page do
            local key = text(entry.key)
            assert(#key > 0 and #key <= 50 and not seen[key] and #result < limit, "invalid ordered page")
            seen[key] = true
            table.insert(result, sealValue(row, {f_0 = key, f_1 = scoreValue(entry.value)}))
        end
        return table.freeze(result)
    end)
    return wrapResult(ok, rows, id, sealValue)
end
