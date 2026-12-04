return {
    step = function(library: any, label: string, ready: () -> boolean): number
        assert(ready())
        library.observe(library, label)
        return library.counter(function(previous: number) return previous + 1 end)
    end,
}
