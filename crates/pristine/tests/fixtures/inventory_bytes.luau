local fs = require("@lune/fs")
local luau = require("@lune/luau")
local source = fs.readFile("module.luau")
local modules = {}
for level = 0, 2 do
    table.insert(modules, luau.load(luau.compile(source, {optimizationLevel = level}))())
end

-- Feed the same binary inputs and native Luau results to the reference runner.
local rows = {}
local function encode(value)
    if type(value) == "boolean" then return tostring(value) end
    return "0x" .. string.gsub(value, ".", function(c)
        return string.format("%02x", string.byte(c))
    end)
end

local function check(name, expected, ...)
    local row = {name, encode(expected)}
    for _, arg in {...} do table.insert(row, encode(arg)) end
    local line = table.concat(row, "\t")
    for _, api in modules do
        assert(api[name](...) == expected, line)
    end
    table.insert(rows, line)
end

local function trim(value)
    return string.match(value, "^%s*(.-)%s*$") or ""
end

local function pair(a, b)
    check("lt", a < b, a, b)
    check("le", a <= b, a, b)
    check("gt", a > b, a, b)
    check("ge", a >= b, a, b)
    check("contains", string.find(a, b, 1, true) ~= nil, a, b)
end

local all = {}
for i = 0, 255 do table.insert(all, string.char(i)) end
local alphabet = table.concat(all)
check("lower", string.lower(alphabet), alphabet)
for i = 0, 255 do
    local c = string.char(i)
    for _, value in {c, c .. "A" .. c, "A" .. c .. "B"} do
        check("trim", trim(value), value)
    end
    check("contains", string.find(alphabet, c, 1, true) ~= nil, alphabet, c)
    pair("k\0" .. c, "k\0" .. string.char((i + 1) % 256))
end
for _, value in {"", "\t\n\011\012\r ", "\t \255A\0 B\r\n"} do check("trim", trim(value), value) end
check("lower", "", "")
for _, case in {
    {"", ""}, {"", "x"}, {"x", ""}, {"a\0", "a\0"}, {"a", "a\0"}, {"a\0", "a"},
    {"plain", "."}, {"plain", "%a"}, {"plain", "["}, {"a[%.*]b", "[%.*]"},
    {"\255\0x", "\255\0"}, {"\255\0x", "\0x"}, {"aaab", "aab"},
} do pair(case[1], case[2]) end

for _, query in {" \tGEM.\011", "\012M. g\r", "[", "%s", "\011 \012", "\255"} do
    local name, gain = "Gem.", "Gold\255"
    local hit = string.find(string.lower(name .. " " .. gain), string.lower(trim(query)), 1, true)
    check("matches_query", hit ~= nil, name, gain, query)
end
for _, keys in {
    {"a", "z", "B", "a"}, {"A", "k\0", "a", "k\0\255"},
    {"Gem", "\255", "gEM", "\127"}, {"Gem", "same", "GEM", "same"},
} do
    local a, b = string.lower(keys[1]), string.lower(keys[3])
    check("sorts_before", if a == b then keys[2] < keys[4] else a < b, table.unpack(keys))
end
fs.writeFile("cases.tsv", table.concat(rows, "\n"))
