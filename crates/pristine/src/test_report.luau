-- Machine records use the original test ordinal and escaped display name.
-- A property carries one-based generator indices, independent of value labels.
local function __pr_report(index: number, name: string, ok: boolean, err: any, row: string, schedule: string?)
    local message = if ok then "" else tostring(err)
    local code = string.match(message, "^([ER]%d%d%d%d)") or string.match(message, "^[^\n]-:%d+: ([ER]%d%d%d%d)") or ""
    local fields = {"__PRISTINE_TEST_V1__", tostring(index), __pr_escape(name), if ok then "passed" else "failed", code, row, __pr_escape(message)}
    if schedule then table.insert(fields,schedule) end
    print(table.concat(fields, "\t"))
end
