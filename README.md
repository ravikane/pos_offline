# Offline POS

A point-of-sale app for a small retail shop or mini-mart in Myanmar that keeps working with no internet.
Amounts are in **Myanmar kyat (Ks)**, and receipts show the **5% commercial tax**.
It's built with **Tauri 2 + React + TypeScript**, and the data lives in **SQLite** on the shop's own computer.

The core rule: **selling never waits for the network.** Every sale is saved to the local database first.
If a sync server is set up, a background worker sends copies to it whenever the internet is available.

## What it does

| Screen | Key | What you can do |
|---|---|---|
| Sell | F1 | Scan barcodes (or `3*barcode` for 3 items), search and tap products, change quantities, give a bill discount, take Cash / Mobile pay (KBZPay, Wave Pay, AYA Pay…) / Card, show change due with quick buttons for 1,000 / 5,000 / 10,000 / 50,000 Ks, print a receipt. **F12** = pay |
| Receipts | F2 | Browse receipts for this shift or all shifts, reprint, make partial or full refunds |
| Products | F3 | Add products, edit name/price/barcode, delete (products already sold are hidden instead, so old receipts stay correct), restock or write off stock with a reason |
| Shift | F4 | Open a shift with the starting cash, view live totals, close with a cash count (shows over/short), print the end-of-day report, view past shifts |
| Settings | F5 | Shop name, address, tax ID, currency symbol, tax name and %, whether prices include tax, till prefix, receipt footer (Burmese works), sync server, sync status, backup now |

The first run creates 10 demo products in kyat (made-up barcodes `8830000000011`, `...028` up to `...103`) so you can try the till right away.

## Run it

### 1. One-time setup

- **Node.js 20+**
- **Rust:** https://rustup.rs
- **System libraries for Tauri:** https://v2.tauri.app/start/prerequisites/
  - Ubuntu/Debian:
    `sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev`
  - Windows: Microsoft C++ Build Tools and WebView2 (already installed on Windows 10/11)
  - macOS: `xcode-select --install`

### 2. Develop

```bash
npm install
npm run tauri dev
```

The first build compiles the Rust dependencies, which takes a few minutes. Later builds take seconds.

### 3. Build an installer

```bash
npm run tauri build
```

Installers are written to `src-tauri/target/release/bundle/`: `.deb`/`.AppImage` on Linux, `.msi`/`.exe` on Windows, `.dmg` on macOS.
Build on the same operating system the shop computer uses.

### 4. Run the tests

```bash
cd src-tauri && cargo test
```

There are 14 tests. They cover sales, merging repeat scans, validation, partial and full refunds with a bill discount, tax included and tax added on top, shift cash counts, barcodes, stock moves, deleting products, price changes, upgrading an older database, tax rounding, and offline-then-online sync.

## How it works

```
React screens  ──invoke──▶  Rust commands (lib.rs)  ──▶  db.rs  ──▶  pos.db (SQLite)
                                                           │
                                                           └─ outbox table ──▶ sync.rs ──(when online)──▶ your server
```

- **`src-tauri/src/db.rs`** holds all the business logic, plus the tests. Every sale, refund, stock change and shift is one SQLite transaction. It also writes an `outbox` row in that same transaction, so the data and its "to be sent" note can never get out of step.
- **`src-tauri/src/sync.rs`** is the background worker. Every 20 seconds it posts pending outbox rows to the server. The database lock is never held during the network call, so a slow connection can't freeze the till.
- **`src/`** contains the React screens. Prices and totals shown on screen are just a preview: the Rust side always recalculates from database prices.

### Design rules

1. **Money is an integer in whole kyats** (1,500 Ks is stored as `1500`). Floating-point maths can't be trusted with money. The number of decimals is fixed when the database is first created (`currency_decimals` = 0 for kyat), because every stored amount depends on it.
2. **IDs are UUIDs.** Two offline tills can never create the same ID.
3. **Receipt numbers carry a till prefix** (`T1-000042`). Give each till its own prefix in Settings.
4. **Sales are never edited or deleted.** A refund is a new record (`kind = 'refund'`, negative amounts) that points to the original. Refunds are checked against what's left on the receipt. When the last item on a receipt is refunded, the refunds add up to exactly what was paid, discount included.
5. **Commercial tax, two ways** (Settings):
   - *Prices include tax* (default): a 1,050 Ks item holds 50 Ks of tax. The receipt shows "Commercial tax 5% included".
   - *Tax added at the till*: a 1,000 Ks item becomes 1,050 Ks, and the tax shows as its own line above the total.

   Each sale stores the rate and mode it was made with, so changing the setting later never changes old receipts or how they're refunded. Set the rate to 0 if the shop isn't registered for commercial tax. Some goods, such as basic foods, are exempt, and others have different rates: check with the shop's accountant or the IRD. Per-product tax rates would be a good next feature.

### Where the data is

`pos.db` is in the app data folder:

- Linux: `~/.local/share/com.nainglinn.offlinepos/`
- Windows: `%APPDATA%\com.nainglinn.offlinepos\`
- macOS: `~/Library/Application Support/com.nainglinn.offlinepos/`

A copy goes into `backups/` next to it every time a shift closes, and the newest 30 are kept. **Settings → Back up now** makes an extra copy at any time. Copy that folder to a USB drive regularly: if the disk dies, the backups are all you have.

## Sync (optional)

Leave the server URL empty and the app stays fully offline. To try syncing:

```bash
npm run sync-server            # starts http://localhost:8787
```

In **Settings**, set the URL to `http://localhost:8787/sync` (or `http://<server-ip>:8787/sync` from another machine), then press **Sync now**.
Open http://localhost:8787 to see what arrived. Unplug the network and keep selling: the pill in the top bar shows how many events are waiting, and they go out once the connection is back.

The protocol is simple enough to put on any backend, such as Express, FastAPI or Supabase:

```
POST <server url>
{ "deviceId": "uuid-of-this-till",
  "events": [ { "id": 17, "entity": "sale", "entityId": "uuid", "payload": { ...full sale... }, "createdAt": "..." } ] }
```

Any 2xx reply means the batch was stored. **The server must ignore duplicates** (the same `deviceId` + `id`), because a till re-sends a batch if the reply gets lost.
The entity types are `product`, `stock_adjustment`, `shift_open`, `shift_close`, `sale` and `refund`.

## Hardware

- **Barcode scanner:** a normal USB scanner works out of the box, because it types like a keyboard and presses Enter.
- **Burmese text:** install a Unicode Myanmar font so receipts and names show correctly. On Ubuntu: `sudo apt install fonts-noto-core`. Windows already has Myanmar Text. Use Unicode, not Zawgyi.
- **Receipt printer:** receipts print through the normal print dialog, sized for 80 mm paper. Install your thermal printer's driver, set it as the default printer, and choose 80 mm paper.
- **Cash drawer:** most drawers plug into the receipt printer. Turn on "open drawer on print" in the printer driver's settings.

## Ideas for later

- Print straight to the printer with ESC/POS (silent printing, auto drawer kick) using an ESC/POS library on the Rust side.
- Show the shop's KBZPay or Wave Pay QR on screen with the amount to pay
- Burmese interface (the screens are in English, but product names and receipts already handle Burmese text)
- Per-product tax rates, for exempt items
- Staff PIN login and per-cashier permissions (for example, only managers can refund)
- Sales reports by day and by product, and CSV export
- Import products from a CSV file
- Two-way sync, so price changes from head office reach every till
