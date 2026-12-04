local eligible = require("./eligible")
return {
    submit = function(item: number, id: number, send: () -> ())
        if eligible(item, id) then send() end
    end,
}
