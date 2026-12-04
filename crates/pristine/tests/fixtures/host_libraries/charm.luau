--!strict
-- Test double for @rbxts/charm 0.11.0 atom(initial)(updater) and atom reads.
-- Set PRISTINE_CHARM_DIR to the installed package to exercise its published Luau.
return {
    atom = function(initial: number)
        local value = initial
        return function(update: ((number) -> number)?): number
            if update then value = update(value) end
            return value
        end
    end,
}
