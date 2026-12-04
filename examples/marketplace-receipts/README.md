# Marketplace developer products

This server project installs one `MarketplaceService.ProcessReceipt` callback. Its checked Pristine transition grants 50 coins for product 123. Build the example from this directory:

```sh
cargo run --offline --locked -p pristine -- build . --rojo receipts.project.json -o /tmp/receipts.rbxlx
```

The optional `marketplace_receipts` object in the configured store schema names the Roblox DataStore and a pure `(string, int) -> Request` purchase ID / product ID constructor. The checked grant transition has the signature `(Wallet, Request) -> (Option<Wallet>, bool)`. A matching product returns a replacement and `true`. A declined grant returns `(None, false)`. The server root must declare `marketplace`, `datastore` and `yields`. Only one owner should install this singleton callback per place.

The adapter requires a present player at entry and uses the engine receipt's player ID as the account key. In one `UpdateAsync`, the winning transformation stores the wallet and a product ID indexed by purchase ID in the envelope's reserved `marketplaceReceipts` field. A duplicate with the same product returns `PurchaseGranted` after confirming the prior record. A different product for the same receipt returns `NotProcessedYet`. Unknown products, absent players, invalid/newer schemas and ambiguous writes also return `NotProcessedYet`. A retry on a new server can confirm a commit after its reply was lost. Root cancellation during a suspended write waits for its return and defers the receipt for redelivery.

Every writer of this account must preserve the envelope and its receipt ledger. The generated one-key adapter copies envelope fields on updates. Keep receipt IDs for as long as the platform may redeliver them. Games with large purchase histories must budget for the DataStore size limit. Delivery time and eventual redelivery are host responsibilities.

`cargo test --locked --offline -p pristine --test payments` builds the place and executes its bootstrap under Lune with a versioned store, simulated Players, and simulated MarketplaceService. It exercises duplicate callbacks on two servers, a lost commit reply and shutdown during a write.
