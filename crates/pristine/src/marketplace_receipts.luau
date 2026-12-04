-- Installed only by a checked server root. The host can redeliver across servers.
local function install_receipts(name: string, request: (string, number) -> any)
    local service = game:GetService("MarketplaceService")
    local players = game:GetService("Players")
    local disk = game:GetService("DataStoreService"):GetDataStore(name)
    local pending = Enum.ProductPurchaseDecision.NotProcessedYet
    local granted = Enum.ProductPurchaseDecision.PurchaseGranted
    local function valid_id(x: any): boolean
        return type(x) == "number" and x > 0 and x <= 9007199254740991 and x % 1 == 0
    end
    service.ProcessReceipt = function(info: any)
        if type(info) ~= "table" or type(info.PurchaseId) ~= "string" or #info.PurchaseId == 0
            or utf8.len(info.PurchaseId) == nil or not valid_id(info.PlayerId) or not valid_id(info.ProductId) then return pending end
        local buyer, product, purchase = info.PlayerId, info.ProductId, info.PurchaseId
        if not players:GetPlayerByUserId(buyer) then return pending end
        local admission = state.realm.app.spawn({
            drop = function() end,
            run = function(ctx: any): boolean
                local transact = store_factory(function(key, transform)
                    return disk:UpdateAsync(key, transform)
                end, {
                    prior = function(raw: any): (boolean, boolean?)
                        local ledger = if raw then raw.marketplaceReceipts else nil
                        if ledger == nil then return false, nil end
                        assert(type(ledger) == "table", "invalid marketplace receipt ledger")
                        local saved = ledger[purchase]
                        return saved ~= nil, saved == product
                    end,
                    decide = function(envelope: any?, accepted: boolean): (any?, boolean)
                        if not accepted or envelope == nil then return nil, false end
                        local ledger = table.clone(envelope.marketplaceReceipts or {})
                        ledger[purchase] = product
                        envelope.marketplaceReceipts = ledger
                        return envelope, true
                    end,
                })
                local answer = ctx.engine(function()
                    return transact(string.format("%.0f", buyer), request(purchase, product))
                end, function() end)
                return answer.status == "Confirmed" and answer.outcome == true
            end,
        })
        if admission.tag ~= "Ok" then
            admission.work.drop()
            return pending
        end
        local outcome = admission.completion.await()
        return if outcome.tag == "Done" and outcome.value == true then granted else pending
    end
end
