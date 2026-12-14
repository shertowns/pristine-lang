local function run(ctx)
    local server, a, b = ctx.server, ctx.clients[1], ctx.clients[2]
    local shop = server.open_shop()
    local before = server.snapshot(shop)
    local rollback = server.discarded(shop)
    assert(rollback.tag == "Err" and rollback.p_0.tag == "Duplicate")
    assert(server.snapshot(shop) == before, "failed transaction published its draft")
    server.attach(server["$realm"].app, shop)
    local first, second = a.track(a["$realm"].app), b.track(b["$realm"].app)
    local function expect(api, stream, item, id, accepted, coins, count)
        api.submit(item, id)
        local result = api.current(stream)
        assert(result.f_id == id and result.f_accepted == accepted)
        assert(result.f_coins == coins and result.f_count == count)
        return result
    end

    expect(a, first, 10, 5, true, 6, 1)
    assert(not b.current(second), "receipt sent to another player")
    local once = server.snapshot(shop)
    local duplicate = expect(a, first, 10, 5, false, 6, 1)
    assert(server.snapshot(shop) == once, "duplicate was published")
    expect(b, second, 11, 5, true, 20, 1)
    assert(a.current(first) == duplicate, "second receipt leaked to first player")
    expect(a, first, 10, 6, true, 2, 2)
    local final = server.snapshot(shop)
    expect(a, first, 10, 5, false, 2, 2)
    expect(a, first, 10, 7, false, 2, 2)
    expect(a, first, 99, 8, false, 2, 0)
    expect(b, second, 10, 9, false, 20, 9007199254740991)
    assert(server.snapshot(shop) == final, "a denial modified state")
    assert(before.f_coins[1] == 10 and once.f_coins[1] == 6 and final.f_coins[1] == 2)
    assert(final.f_inventory[1][10] == 2 and final.f_inventory[2][11] == 1)
    local last = a.current(first)
    ctx:send(1, "BuyItem", buffer.create(1))
    assert(a.current(first) == last)
    ctx:shutdown()
    a.submit(11, 10)
    assert(a.current(first) == last and server.snapshot(shop) == final)
    return {balance = final.f_coins[1], purchased = final.f_inventory[1][10], otherBalance = final.f_coins[2]}
end

return {name = "purchase", run = run}
