local function receiptEnums(): any
    return {
        ReceiptType = {DeveloperProduct = "developer"},
        ProductPurchaseDecision = {NotProcessedYet = "pending", PurchaseGranted = "granted"},
        ReceiptDecision = {NotProcessedYet = "retry", Processed = "processed"},
    }
end
do
    local market = engineService("MarketplaceService")
    type Handler = (unknown) -> string
    local bound: Handler? = nil
    function market:BindReceiptHandler(kind: string, handler: Handler)
        assert(kind == "developer" and bound == nil)
        bound = handler
        return {Disconnect = function() bound = nil end}
    end
    if testWorld ~= nil then
        function testWorld.deliverReceipt(info: unknown)
            if bound ~= nil then return bound(info) == "processed" end
            local legacy: Handler? = market.ProcessReceipt
            return legacy ~= nil and legacy(info) == "granted"
        end
    end
end
