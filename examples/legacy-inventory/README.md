# Migrating legacy inventory dictionaries

[migration.pr](migration.pr) accepts two historical layouts. V1 maps each asset to a positive count. V2 maps an old key to a record with `asset` and `count`. Two V2 records can name the same asset. The migration combines their counts up to the exact integer limit, assigns base tier zero, and records the old keys as aliases.

Both decoders use `bytes` for the native Luau strings that must round-trip exactly. They preserve embedded NUL, invalid UTF-8, and distinct byte spellings of a name. The 100-byte asset-name limit applies to the original bytes. If your store requires UTF-8 names, declare `Map<string,int>` instead.

From the repository root:

```sh
pristine emit examples/legacy-inventory/migration.pr -o inventory.luau
cargo test --locked --test legacy_inventory
```

The host chooses the version and handles an absent inventory according to its schema. In this example, a missing dictionary means empty. A malformed present dictionary, an invalid count or an invalid asset rejects the whole migration.

```luau
local function planInventory(api, raw, version)
    if raw == nil then raw = {} end
    if version == 1 then
        local input = api.decodeV1(raw)
        if input then return api.migrate_v1(input) end
    elseif version == 2 then
        local input = api.decodeV2(raw)
        if input then return api.migrate_v2(input) end
    end
    return nil
end
```

A successful plan exposes frozen `plan.f_stacks` and `plan.f_aliases` dictionaries. A stack's compiled fields are `f_asset`, `f_tier`, and `f_count`. To persist the game's original field names, construct ordinary save records at the host boundary:

```luau
local stacks = {}
for key, s in plan.f_stacks do
    stacks[key] = {asset = s.f_asset, tier = s.f_tier, count = s.f_count}
end
```

Each example decoder admits **up to 2,000 source entries**. A historical V2 save with 2,001 old keys that all merge into one final stack exceeds this limit. Choose an explicit higher `max_entries` if those saves must qualify, or keep the historical reader for them. The host can resolve equipped slots through the alias dictionary and publish the inventory, slots, and new schema version together after all validation succeeds.
