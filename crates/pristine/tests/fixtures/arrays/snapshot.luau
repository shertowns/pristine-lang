local fs, luau = require("@lune/fs"), require("@lune/luau")
local tasks = require("./tasks")
local code = fs.readFile("array.luau")
for level=0,2 do
    local api = luau.load(luau.compile(code,{optimizationLevel=level}))()
    for _, packed in {false,true} do
        for _, frozen in {false,true} do
            local first,second = {1},{2}
            local rows = {first,second}
            if frozen then table.freeze(rows) end
            local releases = 0
            api["$setTaskHost"](tasks.host(function() error("unexpected yield") end, function(_,phase)
                if phase == "released" then
                    releases += 1
                    if not frozen then rows[2] = {8} end
                    first[1]=7
                    second[1]=9
                end
            end))
            local result
            if packed then
                local trail=api.pack(rows)
                first[1]=6
                result=api.walk(trail)
            else
                result=api.walk_raw(rows)
            end
            assert(result==12 and releases==2)
            assert(first[1]==7 and second[1]==9)
        end
    end
end
