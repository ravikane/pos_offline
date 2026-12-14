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

There are 17 Rust tests, including two tills selling and syncing against a fake shop server. They cover sales, merging repeat scans, validation, partial and full refunds with a bill discount, tax included and tax added on top, shift cash counts, barcodes, stock moves, deleting products, price changes, upgrading an older database, tax rounding, and offline-then-online sync.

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

## Shared stock across tills

With a sync server, all tills share **one product list and one stock count**:

1. A till sells offline as usual. Its own stock goes down at once.
2. Every 20 seconds, when online, it **uploads** what happened ("sold 2 water", "refunded 1", "delivery +24"). The server applies each event to the shared stock **exactly once**.
3. It then **downloads** the shop-wide list and stock. Its local stock becomes *server stock − its own sales not uploaded yet*, so sales made offline are never lost or double-counted.

Tills send changes, never totals. Two tills both saying "48 left" would overwrite each other's sales, while "sold 2" and "sold 3" always add up correctly.

- **The first till** that connects to an empty server shares its product list.
- **Tills that join later** take the shop's list. Their unused sample products and duplicate barcodes are dropped, not uploaded.
- **Price and name changes** made on any till reach the others on their next sync.
- **Two tills offline at the same time** can both sell the last item. The shared stock then shows **−1**, which tells you to recount.

The server side is in `supabase/`: `01_setup.sql`, `02_shared_stock.sql` and `functions/pos-sync/index.ts`. The test server (`npm run sync-server`) follows the same rules.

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

## Publishing free on GitHub

`.github/workflows/release.yml` builds installers for Windows (`.msi`, `.exe`), Linux (`.deb`, `.AppImage`, `.rpm`) and macOS (`.dmg`) on GitHub's servers.

1. Push this project to a GitHub repository. GitHub Actions is free for public repositories; private ones get a monthly allowance of free minutes.
2. Go to **Settings → Actions → General → Workflow permissions** and choose **Read and write permissions**.
3. Go to **Actions → Release → Run workflow**. A full build takes about 15–25 minutes.
4. Go to **Releases**, open the draft, and press **Publish**. Anyone can now download the installer from that page.

To release a new version, raise `version` in `src-tauri/tauri.conf.json` (for example to `0.2.0`) and run the workflow again.

The installers aren't code-signed, so Windows shows a SmartScreen warning ("More info → Run anyway") and macOS needs right-click → Open the first time. Signing certificates cost money and can be added later.

## Android

The same app runs on Android phones and tablets (Android 7 or newer).

- **Same code:** Rust, SQLite and React, with a layout that fits phone screens.
- **Camera scanning:** on Android, a **Scan** button next to the search box opens the camera and reads EAN-13, EAN-8, UPC, Code 128, Code 39 and QR barcodes. Bluetooth barcode scanners also work, because they type like a keyboard.
- **Camera scanning:** the camera runs behind the app, with a frame to aim at and a big **Cancel** button. Android's back gesture also cancels the scan.
- **Printing:** receipts go straight to a **Bluetooth thermal printer** (58 mm or 80 mm, ESC/POS). Pair the printer in Android Settings → Bluetooth, then go to **Settings → Receipt printer → Find paired printers**, pick it, choose the paper width, and press **Test print**. You can also turn on printing after every sale and opening the cash drawer (for drawers plugged into the printer).
  - The receipt is sent as a picture rather than text, so Burmese product names and the Burmese footer print correctly even on printers without a Myanmar font.
  - The code is in `src-tauri/plugins/bt-printer` (Kotlin, Bluetooth SPP) and `src/escpos.ts` (drawing and printer commands).
- **Data:** stays on the device, in the app's private storage. Sync works the same way as on desktop.

### Get the APK

The **Release** workflow builds `Offline-POS_<version>_android.apk` and attaches it to the draft release, next to the desktop installers. It's also on the workflow run page, under **Artifacts → android-apk**.

To install it, open the APK on the phone and allow **Install unknown apps** for your browser or file manager when Android asks.

### Sign it with your own key (do this once)

Without a key, GitHub builds a **debug** APK (`_android-debug.apk`). It's fine for testing, but every build has a different signature, so a phone can't update from one version to the next without uninstalling first, and uninstalling deletes the shop's data. For real use, sign with one key that never changes:

1. Create the key on your computer (it needs Java; on Ubuntu run `sudo apt install openjdk-17-jdk-headless`):
   ```bash
   keytool -genkey -v -keystore ~/upload-keystore.jks -keyalg RSA -keysize 2048 -validity 10000 -alias upload
   ```
   Remember the password. **Back up `upload-keystore.jks`.** If you lose it, you can never ship an update that installs over the old app.
2. Turn it into text:
   ```bash
   base64 -w 0 ~/upload-keystore.jks > keystore-base64.txt
   ```
3. On GitHub, go to **Settings → Secrets and variables → Actions → New repository secret** and add three secrets:
   - `ANDROID_KEY_BASE64`: the contents of `keystore-base64.txt`
   - `ANDROID_KEY_ALIAS`: `upload`
   - `ANDROID_KEY_PASSWORD`: the password from step 1
4. Delete `keystore-base64.txt`, then run the Release workflow again. You'll now get `_android.apk`.

**Never commit the `.jks` file or its password to the repository.**

### Develop on your own Android phone (optional)

Install Android Studio (with the SDK, NDK and command-line tools), set `ANDROID_HOME` and `NDK_HOME` as described in https://v2.tauri.app/start/prerequisites/, and add the Rust targets:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi i686-linux-android x86_64-linux-android
npx tauri android init
npx tauri android dev      # runs on a phone connected with USB debugging, or on an emulator
```
