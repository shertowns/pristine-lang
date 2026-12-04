local fs = require("@lune/fs")
local serde = require("@lune/serde")
local debit = require("./debit").debit
local cases = serde.decode("json", fs.readFile("cases.json"))

for _, case in cases do
    local actual = debit(case.balance, case.price)
    if actual ~= case.expected then
        local display = if type(actual) == "number" then string.format("%.17g", actual) else tostring(actual)
        print(string.format("%s: expected %.0f, got %s (%s)", case.name, case.expected, display, type(actual)))
    end
end
print(string.format("checked %d", #cases))
