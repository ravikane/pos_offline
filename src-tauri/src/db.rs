//! All business logic for the POS lives here, on top of a local SQLite file.
//!
//! The rules that keep the data safe:
//! - Money is stored as integers in the currency's smallest unit, never floats.
//!   For Myanmar kyat that is whole kyats (no decimals), so 1,500 Ks is stored as 1500.
//! - IDs are UUIDs, so several offline tills can never create clashing IDs.
//! - Sales are never edited or deleted. A refund is a new record pointing at the original.
//! - Every change writes an `outbox` row in the same transaction; a background
//!   worker sends the outbox to a server whenever the internet is available.

use chrono::Local;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct PosError(pub String);

impl fmt::Display for PosError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PosError {}

impl From<rusqlite::Error> for PosError {
    fn from(e: rusqlite::Error) -> Self {
        PosError(format!("Database error: {e}"))
    }
}

impl From<serde_json::Error> for PosError {
    fn from(e: serde_json::Error) -> Self {
        PosError(format!("Data error: {e}"))
    }
}

impl From<&str> for PosError {
    fn from(s: &str) -> Self {
        PosError(s.to_string())
    }
}

impl From<String> for PosError {
    fn from(s: String) -> Self {
        PosError(s)
    }
}

// Tauri sends command errors to the frontend as plain strings.
impl Serialize for PosError {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

pub type Res<T> = Result<T, PosError>;

fn fail<T>(msg: impl Into<String>) -> Res<T> {
    Err(PosError(msg.into()))
}

// ---------------------------------------------------------------------------
// Data types shared with the frontend (camelCase JSON)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub device_id: String,
    pub shop_name: String,
    pub shop_address: String,
    pub tax_id: String,
    pub receipt_prefix: String,
    pub receipt_footer: String,
    /// Shown after amounts, e.g. "Ks".
    pub currency_symbol: String,
    /// Digits after the decimal point. Fixed when the database is created
    /// (0 for kyat) because every stored amount depends on it.
    pub currency_decimals: i64,
    /// Name printed on receipts, e.g. "Commercial tax".
    pub tax_label: String,
    /// Tax rate in basis points: 500 = 5%.
    pub tax_rate_bp: i64,
    /// true: shelf prices already include tax. false: tax is added at the till.
    pub tax_inclusive: bool,
    pub server_url: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsInput {
    pub shop_name: String,
    pub shop_address: String,
    pub tax_id: String,
    pub receipt_prefix: String,
    pub receipt_footer: String,
    pub currency_symbol: String,
    pub tax_label: String,
    pub tax_rate_bp: i64,
    pub tax_inclusive: bool,
    pub server_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Product {
    pub id: String,
    pub barcode: Option<String>,
    pub name: String,
    pub price: i64,
    pub stock: i64,
    pub category: Option<String>,
    pub active: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductInput {
    pub id: Option<String>,
    pub barcode: Option<String>,
    pub name: String,
    pub price: i64,
    /// Only used when creating a product. Use `adjust_stock` afterwards.
    pub initial_stock: Option<i64>,
    pub category: Option<String>,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shift {
    pub id: String,
    pub cashier: String,
    pub opened_at: String,
    pub opening_cash: i64,
    pub closed_at: Option<String>,
    pub counted_cash: Option<i64>,
    pub expected_cash: Option<i64>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CartLine {
    pub product_id: String,
    pub qty: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentInput {
    /// "cash", "qr" or "card"
    pub method: String,
    /// Cash handed over by the customer. Ignored for non-cash.
    pub tendered: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaleItem {
    pub id: String,
    pub product_id: String,
    pub name: String,
    pub barcode: Option<String>,
    /// Negative on refund records.
    pub qty: i64,
    pub unit_price: i64,
    pub line_total: i64,
    pub refund_of_item_id: Option<String>,
    /// How many of this line have already been refunded (sales only).
    pub refunded_qty: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Payment {
    pub method: String,
    pub amount: i64,
    pub tendered: Option<i64>,
    pub change: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sale {
    pub id: String,
    pub receipt_no: String,
    /// "sale" or "refund"
    pub kind: String,
    pub original_sale_id: Option<String>,
    pub original_receipt_no: Option<String>,
    pub shift_id: String,
    pub cashier: String,
    pub subtotal: i64,
    pub discount: i64,
    pub total: i64,
    pub tax_amount: i64,
    /// Tax rules in force when this sale was made (settings may change later).
    pub tax_rate_bp: i64,
    pub tax_inclusive: bool,
    pub reason: Option<String>,
    pub created_at: String,
    pub items: Vec<SaleItem>,
    pub payments: Vec<Payment>,
    /// Absolute amount already refunded against this sale (sales only).
    pub refunded_total: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaleSummary {
    pub id: String,
    pub receipt_no: String,
    pub kind: String,
    pub total: i64,
    pub item_count: i64,
    pub method: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefundLine {
    pub sale_item_id: String,
    pub qty: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MethodTotal {
    pub method: String,
    pub amount: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopItem {
    pub name: String,
    pub qty: i64,
    pub amount: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShiftReport {
    pub shift: Shift,
    pub sale_count: i64,
    pub refund_count: i64,
    pub gross_sales: i64,
    pub discounts: i64,
    pub refunds_total: i64,
    /// Money actually taken: all sale totals minus all refunds.
    pub net_sales: i64,
    pub tax_amount: i64,
    pub by_method: Vec<MethodTotal>,
    pub expected_cash: i64,
    pub counted_cash: Option<i64>,
    pub difference: Option<i64>,
    pub top_items: Vec<TopItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxEvent {
    pub id: i64,
    pub entity: String,
    pub entity_id: String,
    pub payload: serde_json::Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub server_url: String,
    pub pending: i64,
    pub sent: i64,
    pub last_attempt_at: Option<String>,
    pub last_success_at: Option<String>,
    pub last_error: Option<String>,
    /// When the shared product list and stock were last downloaded.
    pub last_pull_at: Option<String>,
    /// true once this till uses the server's shared product list.
    pub catalog_shared: bool,
}

/// A product as the server sends it, with the shared stock count.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteProduct {
    pub id: String,
    pub barcode: Option<String>,
    pub name: String,
    pub price: i64,
    pub stock: i64,
    pub category: Option<String>,
    pub active: bool,
}

// ---------------------------------------------------------------------------
// Setup
// ---------------------------------------------------------------------------

pub fn now() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn open(path: &std::path::Path) -> Res<Connection> {
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    init(conn)
}

#[cfg(test)]
pub fn open_in_memory() -> Res<Connection> {
    init(Connection::open_in_memory()?)
}

fn init(conn: Connection) -> Res<Connection> {
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    migrate(&conn)?;
    Ok(conn)
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS products (
    id         TEXT PRIMARY KEY,
    barcode    TEXT UNIQUE,
    name       TEXT NOT NULL,
    price      INTEGER NOT NULL CHECK (price >= 0),
    stock      INTEGER NOT NULL DEFAULT 0,
    category   TEXT,
    active     INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS shifts (
    id            TEXT PRIMARY KEY,
    cashier       TEXT NOT NULL,
    opened_at     TEXT NOT NULL,
    opening_cash  INTEGER NOT NULL,
    closed_at     TEXT,
    counted_cash  INTEGER,
    expected_cash INTEGER,
    note          TEXT
);

CREATE TABLE IF NOT EXISTS sales (
    id               TEXT PRIMARY KEY,
    receipt_no       TEXT NOT NULL UNIQUE,
    kind             TEXT NOT NULL CHECK (kind IN ('sale', 'refund')),
    original_sale_id TEXT REFERENCES sales(id),
    shift_id         TEXT NOT NULL REFERENCES shifts(id),
    cashier          TEXT NOT NULL,
    subtotal         INTEGER NOT NULL,
    discount         INTEGER NOT NULL DEFAULT 0,
    total            INTEGER NOT NULL,
    tax_amount       INTEGER NOT NULL DEFAULT 0,
    tax_rate_bp      INTEGER NOT NULL DEFAULT 0,
    tax_inclusive    INTEGER NOT NULL DEFAULT 1,
    reason           TEXT,
    created_at       TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sale_items (
    id                TEXT PRIMARY KEY,
    sale_id           TEXT NOT NULL REFERENCES sales(id),
    product_id        TEXT NOT NULL REFERENCES products(id),
    name              TEXT NOT NULL,
    barcode           TEXT,
    qty               INTEGER NOT NULL,
    unit_price        INTEGER NOT NULL,
    line_total        INTEGER NOT NULL,
    refund_of_item_id TEXT REFERENCES sale_items(id)
);

CREATE TABLE IF NOT EXISTS payments (
    id       TEXT PRIMARY KEY,
    sale_id  TEXT NOT NULL REFERENCES sales(id),
    method   TEXT NOT NULL CHECK (method IN ('cash', 'qr', 'card')),
    amount   INTEGER NOT NULL,
    tendered INTEGER,
    change   INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS stock_movements (
    id         TEXT PRIMARY KEY,
    product_id TEXT NOT NULL REFERENCES products(id),
    change     INTEGER NOT NULL,
    reason     TEXT NOT NULL,
    ref_id     TEXT,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS outbox (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    entity     TEXT NOT NULL,
    entity_id  TEXT NOT NULL,
    payload    TEXT NOT NULL,
    created_at TEXT NOT NULL,
    sent_at    TEXT,
    attempts   INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
);

CREATE INDEX IF NOT EXISTS idx_sales_shift      ON sales(shift_id);
CREATE INDEX IF NOT EXISTS idx_sales_original   ON sales(original_sale_id);
CREATE INDEX IF NOT EXISTS idx_items_sale       ON sale_items(sale_id);
CREATE INDEX IF NOT EXISTS idx_items_refund_of  ON sale_items(refund_of_item_id);
CREATE INDEX IF NOT EXISTS idx_payments_sale    ON payments(sale_id);
CREATE INDEX IF NOT EXISTS idx_outbox_unsent    ON outbox(sent_at, id);
CREATE INDEX IF NOT EXISTS idx_products_name    ON products(name);
"#;

fn migrate(conn: &Connection) -> Res<()> {
    conn.execute_batch(SCHEMA)?;
    let fresh: bool = get_setting(conn, "device_id")?.is_none();
    if fresh {
        let defaults = [
            ("device_id", new_id()),
            ("shop_name", "My Mini Mart".to_string()),
            ("shop_address", "".to_string()),
            ("tax_id", "".to_string()),
            ("receipt_prefix", "T1".to_string()),
            ("receipt_footer", "ဝယ်ယူအားပေးမှုအတွက် ကျေးဇူးတင်ပါသည်။".to_string()),
            ("receipt_seq", "0".to_string()),
            ("currency_symbol", "Ks".to_string()),
            ("currency_decimals", "0".to_string()),
            ("tax_label", "Commercial tax".to_string()),
            ("tax_rate_bp", "500".to_string()),
            ("tax_inclusive", "1".to_string()),
            ("server_url", "".to_string()),
        ];
        for (k, v) in defaults {
            set_setting(conn, k, &v)?;
        }
        seed_demo_products(conn)?;
    } else {
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 2 {
            upgrade_v1_to_v2(conn)?;
        }
    }
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

const SCHEMA_VERSION: i64 = 2;

fn has_column(conn: &Connection, table: &str, column: &str) -> Res<bool> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names = stmt.query_map([], |r| r.get::<_, String>(1))?.collect::<Result<Vec<_>, _>>()?;
    Ok(names.iter().any(|n| n == column))
}

/// Version 1 (the first release) used Thai baht and VAT. Version 2 adds a
/// configurable currency and tax. Old data keeps its meaning: amounts were
/// stored in satang, so the database stays on baht with 2 decimals.
fn upgrade_v1_to_v2(conn: &Connection) -> Res<()> {
    let old_rate: i64 = get_setting(conn, "vat_rate_bp")?.and_then(|v| v.parse().ok()).unwrap_or(700);
    conn.execute_batch("BEGIN")?;
    let result = (|| -> Res<()> {
        if has_column(conn, "sales", "vat_amount")? && !has_column(conn, "sales", "tax_amount")? {
            conn.execute_batch("ALTER TABLE sales RENAME COLUMN vat_amount TO tax_amount")?;
        }
        if !has_column(conn, "sales", "tax_rate_bp")? {
            conn.execute_batch(&format!("ALTER TABLE sales ADD COLUMN tax_rate_bp INTEGER NOT NULL DEFAULT {old_rate}"))?;
        }
        if !has_column(conn, "sales", "tax_inclusive")? {
            conn.execute_batch("ALTER TABLE sales ADD COLUMN tax_inclusive INTEGER NOT NULL DEFAULT 1")?;
        }
        let keep = [
            ("currency_symbol", "฿".to_string()),
            ("currency_decimals", "2".to_string()),
            ("tax_label", "VAT".to_string()),
            ("tax_rate_bp", old_rate.to_string()),
            ("tax_inclusive", "1".to_string()),
        ];
        for (k, v) in keep {
            if get_setting(conn, k)?.is_none() {
                set_setting(conn, k, &v)?;
            }
        }
        conn.execute("DELETE FROM settings WHERE key = 'vat_rate_bp'", [])?;
        Ok(())
    })();
    match result {
        Ok(()) => conn.execute_batch("COMMIT")?,
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(e);
        }
    }
    Ok(())
}

/// A few typical mini-mart items so the till can be tried right away.
/// Barcodes are made up; edit or deactivate them on the Products screen.
fn seed_demo_products(conn: &Connection) -> Res<()> {
    // Prices in whole kyats.
    let items: [(&str, &str, i64, i64, &str); 10] = [
        ("8830000000011", "Drinking water 1L", 500, 48, "Drinks"),
        ("8830000000028", "Cola can 325ml", 1500, 36, "Drinks"),
        ("8830000000035", "Green tea bottle 500ml", 1800, 24, "Drinks"),
        ("8830000000042", "Instant noodles", 800, 60, "Food"),
        ("8830000000059", "Potato chips 50g", 1500, 30, "Snacks"),
        ("8830000000066", "Tea mix 3-in-1 (30 sachets)", 6500, 20, "Drinks"),
        ("8830000000073", "Condensed milk can", 2200, 36, "Dairy"),
        ("8830000000080", "Bread loaf", 2500, 12, "Bakery"),
        ("8830000000097", "Toothpaste 160g", 4500, 10, "Personal care"),
        ("8830000000103", "Tissue pack", 2000, 20, "Household"),
    ];
    let mut demo_ids = Vec::new();
    for (barcode, name, price, stock, category) in items {
        let id = new_id();
        let ts = now();
        conn.execute(
            "INSERT INTO products (id, barcode, name, price, stock, category, active, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, 1, ?6, ?6)",
            params![id, barcode, name, price, category, ts],
        )?;
        move_stock(conn, &id, stock, "initial", None)?;
        enqueue(conn, "product", &id, &get_product(conn, &id)?)?;
        demo_ids.push(id);
    }
    // Remembered so a till joining a shop that already has a product list
    // can drop these unused samples instead of uploading them.
    set_setting(conn, "demo_product_ids", &demo_ids.join(","))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

fn get_setting(conn: &Connection, key: &str) -> Res<Option<String>> {
    Ok(conn
        .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
        .optional()?)
}

fn setting(conn: &Connection, key: &str) -> Res<String> {
    Ok(get_setting(conn, key)?.unwrap_or_default())
}

fn set_setting(conn: &Connection, key: &str, value: &str) -> Res<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn get_settings(conn: &Connection) -> Res<Settings> {
    Ok(Settings {
        device_id: setting(conn, "device_id")?,
        shop_name: setting(conn, "shop_name")?,
        shop_address: setting(conn, "shop_address")?,
        tax_id: setting(conn, "tax_id")?,
        receipt_prefix: setting(conn, "receipt_prefix")?,
        receipt_footer: setting(conn, "receipt_footer")?,
        currency_symbol: setting(conn, "currency_symbol")?,
        currency_decimals: setting(conn, "currency_decimals")?.parse().unwrap_or(0),
        tax_label: setting(conn, "tax_label")?,
        tax_rate_bp: setting(conn, "tax_rate_bp")?.parse().unwrap_or(0),
        tax_inclusive: setting(conn, "tax_inclusive")? != "0",
        server_url: setting(conn, "server_url")?,
    })
}

pub fn save_settings(conn: &Connection, input: &SettingsInput) -> Res<Settings> {
    let prefix = input.receipt_prefix.trim();
    if prefix.is_empty() || prefix.len() > 8 || !prefix.chars().all(|c| c.is_ascii_alphanumeric()) {
        return fail("Receipt prefix must be 1-8 letters or digits, e.g. T1");
    }
    if !(0..=3000).contains(&input.tax_rate_bp) {
        return fail("Tax rate must be between 0% and 30%");
    }
    let symbol = input.currency_symbol.trim();
    if symbol.is_empty() || symbol.chars().count() > 5 {
        return fail("Currency symbol must be 1-5 characters, e.g. Ks");
    }
    let tax_label = input.tax_label.trim();
    if tax_label.is_empty() {
        return fail("Enter a tax name, e.g. Commercial tax");
    }
    let url = input.server_url.trim();
    if !url.is_empty() && !(url.starts_with("http://") || url.starts_with("https://")) {
        return fail("Server URL must start with http:// or https://");
    }
    set_setting(conn, "shop_name", input.shop_name.trim())?;
    set_setting(conn, "shop_address", input.shop_address.trim())?;
    set_setting(conn, "tax_id", input.tax_id.trim())?;
    set_setting(conn, "receipt_prefix", &prefix.to_uppercase())?;
    set_setting(conn, "receipt_footer", input.receipt_footer.trim())?;
    set_setting(conn, "currency_symbol", symbol)?;
    set_setting(conn, "tax_label", tax_label)?;
    set_setting(conn, "tax_rate_bp", &input.tax_rate_bp.to_string())?;
    set_setting(conn, "tax_inclusive", if input.tax_inclusive { "1" } else { "0" })?;
    if setting(conn, "server_url")? != url {
        set_setting(conn, "catalog_joined", "0")?;
    }
    set_setting(conn, "server_url", url)?;
    get_settings(conn)
}

/// Receipt numbers look like T1-000042. The prefix is per till so two
/// offline tills never print the same number.
fn next_receipt_no(tx: &Transaction) -> Res<String> {
    let seq: i64 = setting(tx, "receipt_seq")?.parse().unwrap_or(0) + 1;
    set_setting(tx, "receipt_seq", &seq.to_string())?;
    Ok(format!("{}-{:06}", setting(tx, "receipt_prefix")?, seq))
}

/// Tax on an amount, rounded to the nearest unit.
/// Inclusive: the tax already inside `amount` (1,050 Ks at 5% holds 50 Ks).
/// Exclusive: the tax to add on top of `amount` (1,000 Ks at 5% adds 50 Ks).
pub fn tax_for(amount: i64, rate_bp: i64, inclusive: bool) -> i64 {
    if rate_bp <= 0 || amount == 0 {
        return 0;
    }
    let denom = if inclusive { 10_000 + rate_bp } else { 10_000 };
    let sign = amount.signum();
    sign * ((amount.abs() * rate_bp + denom / 2) / denom)
}

// ---------------------------------------------------------------------------
// Outbox
// ---------------------------------------------------------------------------

fn enqueue(conn: &Connection, entity: &str, entity_id: &str, payload: &impl Serialize) -> Res<()> {
    conn.execute(
        "INSERT INTO outbox (entity, entity_id, payload, created_at) VALUES (?1, ?2, ?3, ?4)",
        params![entity, entity_id, serde_json::to_string(payload)?, now()],
    )?;
    Ok(())
}

pub fn pending_events(conn: &Connection, limit: i64) -> Res<Vec<OutboxEvent>> {
    let mut stmt = conn.prepare(
        "SELECT id, entity, entity_id, payload, created_at FROM outbox
         WHERE sent_at IS NULL ORDER BY id LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, entity, entity_id, payload, created_at) = row?;
        out.push(OutboxEvent { id, entity, entity_id, payload: serde_json::from_str(&payload)?, created_at });
    }
    Ok(out)
}

pub fn mark_sent(conn: &mut Connection, ids: &[i64]) -> Res<()> {
    let ts = now();
    let tx = conn.transaction()?;
    for id in ids {
        tx.execute("UPDATE outbox SET sent_at = ?1, last_error = NULL WHERE id = ?2", params![ts, id])?;
    }
    set_setting(&tx, "sync_last_attempt_at", &ts)?;
    set_setting(&tx, "sync_last_success_at", &ts)?;
    set_setting(&tx, "sync_last_error", "")?;
    tx.commit()?;
    Ok(())
}

pub fn mark_failed(conn: &mut Connection, ids: &[i64], error: &str) -> Res<()> {
    let tx = conn.transaction()?;
    for id in ids {
        tx.execute(
            "UPDATE outbox SET attempts = attempts + 1, last_error = ?1 WHERE id = ?2",
            params![error, id],
        )?;
    }
    set_setting(&tx, "sync_last_attempt_at", &now())?;
    set_setting(&tx, "sync_last_error", error)?;
    tx.commit()?;
    Ok(())
}

pub fn sync_status(conn: &Connection) -> Res<SyncStatus> {
    let pending = conn.query_row("SELECT COUNT(*) FROM outbox WHERE sent_at IS NULL", [], |r| r.get(0))?;
    let sent = conn.query_row("SELECT COUNT(*) FROM outbox WHERE sent_at IS NOT NULL", [], |r| r.get(0))?;
    let opt = |k: &str| -> Res<Option<String>> { Ok(get_setting(conn, k)?.filter(|v| !v.is_empty())) };
    Ok(SyncStatus {
        server_url: setting(conn, "server_url")?,
        pending,
        sent,
        last_attempt_at: opt("sync_last_attempt_at")?,
        last_success_at: opt("sync_last_success_at")?,
        last_error: opt("sync_last_error")?,
        last_pull_at: opt("catalog_last_pull_at")?,
        catalog_shared: setting(conn, "catalog_joined")? == "1",
    })
}

pub fn catalog_joined(conn: &Connection) -> Res<bool> {
    Ok(setting(conn, "catalog_joined")? == "1")
}

/// Stock changes this till has made that the server hasn't received yet,
/// per product. Read from the unsent outbox events.
pub fn pending_stock_deltas(conn: &Connection) -> Res<HashMap<String, i64>> {
    let mut deltas: HashMap<String, i64> = HashMap::new();
    let mut stmt = conn.prepare("SELECT entity, payload FROM outbox WHERE sent_at IS NULL")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (entity, payload) = row?;
        let v: serde_json::Value = serde_json::from_str(&payload)?;
        match entity.as_str() {
            "sale" | "refund" => {
                for item in v["items"].as_array().into_iter().flatten() {
                    if let (Some(id), Some(qty)) = (item["productId"].as_str(), item["qty"].as_i64()) {
                        *deltas.entry(id.to_string()).or_default() -= qty;
                    }
                }
            }
            "stock_adjustment" => {
                if let (Some(id), Some(change)) = (v["product"]["id"].as_str(), v["change"].as_i64()) {
                    *deltas.entry(id.to_string()).or_default() += change;
                }
            }
            _ => {}
        }
    }
    Ok(deltas)
}

/// Brings this till's products and stock in line with the server.
///
/// local stock = server stock + this till's changes the server hasn't seen yet,
/// so sales made while offline (or during the download) are never lost.
///
/// The first time a till connects to a server that already has products, its
/// unused sample products (and duplicates of shared barcodes) are removed
/// instead of being uploaded. Returns how many products changed.
pub fn apply_catalog(conn: &mut Connection, remote: &[RemoteProduct]) -> Res<usize> {
    let tx = conn.transaction()?;
    let remote_ids: HashSet<&str> = remote.iter().map(|r| r.id.as_str()).collect();

    if setting(&tx, "catalog_joined")? != "1" {
        if !remote.is_empty() {
            let demo: HashSet<String> = setting(&tx, "demo_product_ids")?
                .split(',')
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect();
            let remote_barcodes: HashSet<&str> = remote.iter().filter_map(|r| r.barcode.as_deref()).collect();
            let local: Vec<(String, Option<String>)> = {
                let mut stmt = tx.prepare(
                    "SELECT id, barcode FROM products p
                     WHERE NOT EXISTS (SELECT 1 FROM sale_items i WHERE i.product_id = p.id)",
                )?;
                let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<Result<Vec<_>, _>>()?
            };
            for (id, barcode) in local {
                let duplicate = barcode.as_deref().is_some_and(|b| remote_barcodes.contains(b));
                if remote_ids.contains(id.as_str()) || !(demo.contains(&id) || duplicate) {
                    continue; // the shop's own product, it will be uploaded
                }
                tx.execute(
                    "DELETE FROM outbox WHERE sent_at IS NULL AND entity IN ('product', 'stock_adjustment') AND entity_id = ?1",
                    [&id],
                )?;
                tx.execute("DELETE FROM stock_movements WHERE product_id = ?1", [&id])?;
                tx.execute("DELETE FROM products WHERE id = ?1", [&id])?;
            }
        } else {
            // This is the first till on an empty server: share the whole product
            // list with today's stock (it may have been sent before the server
            // kept a shared list, so send it again; the server ignores repeats).
            let all = list_products(&tx, "", true)?;
            for p in &all {
                enqueue(&tx, "product", &p.id, p)?;
            }
        }
        set_setting(&tx, "catalog_joined", "1")?;
    }

    let pending = pending_stock_deltas(&tx)?;
    // Products edited here but not uploaded yet keep their local details.
    let edited_here: HashSet<String> = {
        let mut stmt = tx.prepare("SELECT DISTINCT entity_id FROM outbox WHERE sent_at IS NULL AND entity = 'product'")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<Result<HashSet<_>, _>>()?
    };
    let ts = now();
    let mut changed = 0;
    for r in remote {
        let local: Option<Product> = tx
            .query_row(&format!("SELECT {PRODUCT_COLS} FROM products WHERE id = ?1"), [&r.id], row_to_product)
            .optional()?;
        if local.is_none() && !r.active {
            continue; // deleted elsewhere and never on this till
        }
        let stock = r.stock + pending.get(&r.id).copied().unwrap_or(0);
        if let Some(p) = local.as_ref().filter(|_| edited_here.contains(&r.id)) {
            if p.stock != stock {
                tx.execute("UPDATE products SET stock = ?2, updated_at = ?3 WHERE id = ?1", params![r.id, stock, ts])?;
                tx.execute(
                    "INSERT INTO stock_movements (id, product_id, change, reason, ref_id, created_at) VALUES (?1, ?2, ?3, 'sync', NULL, ?4)",
                    params![new_id(), r.id, stock - p.stock, ts],
                )?;
                changed += 1;
            }
            continue;
        }
        let barcode = r.barcode.as_deref().map(str::trim).filter(|b| !b.is_empty());
        if let Some(b) = barcode {
            // Another local product holding this barcode loses it; the shared list wins.
            tx.execute("UPDATE products SET barcode = NULL WHERE barcode = ?1 AND id != ?2", params![b, r.id])?;
        }
        let wanted = Product {
            id: r.id.clone(),
            barcode: barcode.map(String::from),
            name: r.name.clone(),
            price: r.price,
            stock,
            category: r.category.clone().filter(|c| !c.is_empty()),
            active: r.active,
        };
        match local {
            Some(p) if p == wanted => {}
            Some(p) => {
                tx.execute(
                    "UPDATE products SET barcode = ?2, name = ?3, price = ?4, stock = ?5, category = ?6, active = ?7, updated_at = ?8
                     WHERE id = ?1",
                    params![wanted.id, wanted.barcode, wanted.name, wanted.price, wanted.stock, wanted.category, wanted.active, ts],
                )?;
                if p.stock != stock {
                    // Recorded locally for the stock history; not sent back to the server.
                    tx.execute(
                        "INSERT INTO stock_movements (id, product_id, change, reason, ref_id, created_at) VALUES (?1, ?2, ?3, 'sync', NULL, ?4)",
                        params![new_id(), wanted.id, stock - p.stock, ts],
                    )?;
                }
                changed += 1;
            }
            None => {
                tx.execute(
                    "INSERT INTO products (id, barcode, name, price, stock, category, active, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
                    params![wanted.id, wanted.barcode, wanted.name, wanted.price, wanted.stock, wanted.category, wanted.active, ts],
                )?;
                changed += 1;
            }
        }
    }
    set_setting(&tx, "catalog_last_pull_at", &ts)?;
    tx.commit()?;
    Ok(changed)
}

// ---------------------------------------------------------------------------
// Products and stock
// ---------------------------------------------------------------------------

fn row_to_product(r: &rusqlite::Row) -> rusqlite::Result<Product> {
    Ok(Product {
        id: r.get(0)?,
        barcode: r.get(1)?,
        name: r.get(2)?,
        price: r.get(3)?,
        stock: r.get(4)?,
        category: r.get(5)?,
        active: r.get::<_, i64>(6)? == 1,
    })
}

const PRODUCT_COLS: &str = "id, barcode, name, price, stock, category, active";

pub fn get_product(conn: &Connection, id: &str) -> Res<Product> {
    conn.query_row(&format!("SELECT {PRODUCT_COLS} FROM products WHERE id = ?1"), [id], row_to_product)
        .optional()?
        .ok_or_else(|| PosError("Product not found".into()))
}

pub fn find_by_barcode(conn: &Connection, barcode: &str) -> Res<Option<Product>> {
    Ok(conn
        .query_row(
            &format!("SELECT {PRODUCT_COLS} FROM products WHERE barcode = ?1 AND active = 1"),
            [barcode.trim()],
            row_to_product,
        )
        .optional()?)
}

pub fn list_products(conn: &Connection, search: &str, include_inactive: bool) -> Res<Vec<Product>> {
    let pattern = format!("%{}%", search.trim());
    let mut stmt = conn.prepare(&format!(
        "SELECT {PRODUCT_COLS} FROM products
         WHERE (name LIKE ?1 OR IFNULL(barcode, '') LIKE ?1 OR IFNULL(category, '') LIKE ?1)
           AND (?2 OR active = 1)
         ORDER BY name COLLATE NOCASE LIMIT 500"
    ))?;
    let rows = stmt.query_map(params![pattern, include_inactive], row_to_product)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn save_product(conn: &mut Connection, input: &ProductInput) -> Res<Product> {
    let name = input.name.trim();
    if name.is_empty() {
        return fail("Product name is required");
    }
    if input.price < 0 {
        return fail("Price cannot be negative");
    }
    let barcode = input.barcode.as_deref().map(str::trim).filter(|b| !b.is_empty());
    let category = input.category.as_deref().map(str::trim).filter(|c| !c.is_empty());
    if let Some(b) = barcode {
        let clash: Option<String> = conn
            .query_row("SELECT name FROM products WHERE barcode = ?1 AND id != ?2", params![b, input.id.as_deref().unwrap_or("")], |r| r.get(0))
            .optional()?;
        if let Some(other) = clash {
            return fail(format!("Barcode {b} is already used by \"{other}\""));
        }
    }

    let ts = now();
    let tx = conn.transaction()?;
    let id = match &input.id {
        Some(id) => {
            let n = tx.execute(
                "UPDATE products SET barcode = ?2, name = ?3, price = ?4, category = ?5, active = ?6, updated_at = ?7 WHERE id = ?1",
                params![id, barcode, name, input.price, category, input.active, ts],
            )?;
            if n == 0 {
                return fail("Product not found");
            }
            id.clone()
        }
        None => {
            let id = new_id();
            tx.execute(
                "INSERT INTO products (id, barcode, name, price, stock, category, active, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7, ?7)",
                params![id, barcode, name, input.price, category, input.active, ts],
            )?;
            let initial = input.initial_stock.unwrap_or(0);
            if initial != 0 {
                move_stock(&tx, &id, initial, "initial", None)?;
            }
            id
        }
    };
    let product = get_product(&tx, &id)?;
    enqueue(&tx, "product", &id, &product)?;
    tx.commit()?;
    Ok(product)
}

/// Removes a product. A product that appears on any receipt can't be erased,
/// because old receipts and refunds still point to it, so it is hidden instead
/// (it disappears from the till but history stays correct).
/// Returns "deleted" or "hidden".
pub fn delete_product(conn: &mut Connection, product_id: &str) -> Res<String> {
    let tx = conn.transaction()?;
    let product = get_product(&tx, product_id)?;
    let sold: i64 = tx.query_row("SELECT COUNT(*) FROM sale_items WHERE product_id = ?1", [product_id], |r| r.get(0))?;
    let outcome = if sold > 0 {
        tx.execute("UPDATE products SET active = 0, updated_at = ?2 WHERE id = ?1", params![product_id, now()])?;
        enqueue(&tx, "product", product_id, &get_product(&tx, product_id)?)?;
        "hidden"
    } else {
        tx.execute("DELETE FROM stock_movements WHERE product_id = ?1", [product_id])?;
        tx.execute("DELETE FROM products WHERE id = ?1", [product_id])?;
        enqueue(&tx, "product_delete", product_id, &product)?;
        "deleted"
    };
    tx.commit()?;
    Ok(outcome.to_string())
}

fn move_stock(conn: &Connection, product_id: &str, change: i64, reason: &str, ref_id: Option<&str>) -> Res<()> {
    conn.execute("UPDATE products SET stock = stock + ?1, updated_at = ?2 WHERE id = ?3", params![change, now(), product_id])?;
    conn.execute(
        "INSERT INTO stock_movements (id, product_id, change, reason, ref_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![new_id(), product_id, change, reason, ref_id, now()],
    )?;
    Ok(())
}

/// Restock (+) or write off (-) items, e.g. a delivery arrived or something broke.
pub fn adjust_stock(conn: &mut Connection, product_id: &str, change: i64, reason: &str) -> Res<Product> {
    if change == 0 {
        return fail("Enter a quantity to add or remove");
    }
    let reason = reason.trim();
    let reason = if reason.is_empty() { if change > 0 { "restock" } else { "adjustment" } } else { reason };
    let tx = conn.transaction()?;
    get_product(&tx, product_id)?;
    move_stock(&tx, product_id, change, reason, None)?;
    let product = get_product(&tx, product_id)?;
    enqueue(&tx, "stock_adjustment", product_id, &serde_json::json!({ "product": product, "change": change, "reason": reason }))?;
    tx.commit()?;
    Ok(product)
}

// ---------------------------------------------------------------------------
// Shifts
// ---------------------------------------------------------------------------

fn row_to_shift(r: &rusqlite::Row) -> rusqlite::Result<Shift> {
    Ok(Shift {
        id: r.get(0)?,
        cashier: r.get(1)?,
        opened_at: r.get(2)?,
        opening_cash: r.get(3)?,
        closed_at: r.get(4)?,
        counted_cash: r.get(5)?,
        expected_cash: r.get(6)?,
        note: r.get(7)?,
    })
}

const SHIFT_COLS: &str = "id, cashier, opened_at, opening_cash, closed_at, counted_cash, expected_cash, note";

pub fn current_shift(conn: &Connection) -> Res<Option<Shift>> {
    Ok(conn
        .query_row(
            &format!("SELECT {SHIFT_COLS} FROM shifts WHERE closed_at IS NULL ORDER BY opened_at DESC LIMIT 1"),
            [],
            row_to_shift,
        )
        .optional()?)
}

pub fn get_shift(conn: &Connection, id: &str) -> Res<Shift> {
    conn.query_row(&format!("SELECT {SHIFT_COLS} FROM shifts WHERE id = ?1"), [id], row_to_shift)
        .optional()?
        .ok_or_else(|| PosError("Shift not found".into()))
}

pub fn list_shifts(conn: &Connection, limit: i64) -> Res<Vec<Shift>> {
    let mut stmt = conn.prepare(&format!("SELECT {SHIFT_COLS} FROM shifts ORDER BY opened_at DESC LIMIT ?1"))?;
    let rows = stmt.query_map([limit], row_to_shift)?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

pub fn open_shift(conn: &mut Connection, cashier: &str, opening_cash: i64) -> Res<Shift> {
    let cashier = cashier.trim();
    if cashier.is_empty() {
        return fail("Enter the cashier's name");
    }
    if opening_cash < 0 {
        return fail("Opening cash cannot be negative");
    }
    let tx = conn.transaction()?;
    if current_shift(&tx)?.is_some() {
        return fail("A shift is already open. Close it first.");
    }
    let id = new_id();
    tx.execute(
        "INSERT INTO shifts (id, cashier, opened_at, opening_cash) VALUES (?1, ?2, ?3, ?4)",
        params![id, cashier, now(), opening_cash],
    )?;
    let shift = get_shift(&tx, &id)?;
    enqueue(&tx, "shift_open", &id, &shift)?;
    tx.commit()?;
    Ok(shift)
}

pub fn close_shift(conn: &mut Connection, counted_cash: i64, note: &str) -> Res<ShiftReport> {
    if counted_cash < 0 {
        return fail("Counted cash cannot be negative");
    }
    let tx = conn.transaction()?;
    let shift = current_shift(&tx)?.ok_or_else(|| PosError("No shift is open".into()))?;
    let expected = expected_cash(&tx, &shift)?;
    let note = note.trim();
    tx.execute(
        "UPDATE shifts SET closed_at = ?2, counted_cash = ?3, expected_cash = ?4, note = ?5 WHERE id = ?1",
        params![shift.id, now(), counted_cash, expected, if note.is_empty() { None } else { Some(note) }],
    )?;
    let report = shift_report(&tx, &shift.id)?;
    enqueue(&tx, "shift_close", &shift.id, &report)?;
    tx.commit()?;
    Ok(report)
}

fn expected_cash(conn: &Connection, shift: &Shift) -> Res<i64> {
    let cash: i64 = conn.query_row(
        "SELECT IFNULL(SUM(p.amount), 0) FROM payments p JOIN sales s ON s.id = p.sale_id
         WHERE s.shift_id = ?1 AND p.method = 'cash'",
        [&shift.id],
        |r| r.get(0),
    )?;
    Ok(shift.opening_cash + cash)
}

pub fn shift_report(conn: &Connection, shift_id: &str) -> Res<ShiftReport> {
    let shift = get_shift(conn, shift_id)?;
    let (sale_count, gross_sales, discounts, sales_total, sale_tax): (i64, i64, i64, i64, i64) = conn.query_row(
        "SELECT COUNT(*), IFNULL(SUM(subtotal), 0), IFNULL(SUM(discount), 0), IFNULL(SUM(total), 0), IFNULL(SUM(tax_amount), 0)
         FROM sales WHERE shift_id = ?1 AND kind = 'sale'",
        [shift_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    let (refund_count, refunds_total, refund_tax): (i64, i64, i64) = conn.query_row(
        "SELECT COUNT(*), IFNULL(-SUM(total), 0), IFNULL(SUM(tax_amount), 0)
         FROM sales WHERE shift_id = ?1 AND kind = 'refund'",
        [shift_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;

    let mut by_method = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT p.method, SUM(p.amount) FROM payments p JOIN sales s ON s.id = p.sale_id
             WHERE s.shift_id = ?1 GROUP BY p.method ORDER BY p.method",
        )?;
        let rows = stmt.query_map([shift_id], |r| Ok(MethodTotal { method: r.get(0)?, amount: r.get(1)? }))?;
        for row in rows {
            by_method.push(row?);
        }
    }

    let mut top_items = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT i.name, SUM(i.qty) AS q, SUM(i.line_total) FROM sale_items i JOIN sales s ON s.id = i.sale_id
             WHERE s.shift_id = ?1 GROUP BY i.product_id, i.name HAVING q > 0 ORDER BY q DESC, i.name LIMIT 5",
        )?;
        let rows = stmt.query_map([shift_id], |r| Ok(TopItem { name: r.get(0)?, qty: r.get(1)?, amount: r.get(2)? }))?;
        for row in rows {
            top_items.push(row?);
        }
    }

    let expected = match shift.expected_cash {
        Some(e) => e,
        None => expected_cash(conn, &shift)?,
    };
    let counted = shift.counted_cash;
    Ok(ShiftReport {
        sale_count,
        refund_count,
        gross_sales,
        discounts,
        refunds_total,
        net_sales: sales_total - refunds_total,
        tax_amount: sale_tax + refund_tax,
        by_method,
        expected_cash: expected,
        counted_cash: counted,
        difference: counted.map(|c| c - expected),
        top_items,
        shift,
    })
}

// ---------------------------------------------------------------------------
// Sales and refunds
// ---------------------------------------------------------------------------

fn validate_method(method: &str) -> Res<()> {
    match method {
        "cash" | "qr" | "card" => Ok(()),
        _ => fail("Payment method must be cash, qr or card"),
    }
}

pub fn create_sale(conn: &mut Connection, lines: &[CartLine], discount: i64, payment: &PaymentInput) -> Res<Sale> {
    validate_method(&payment.method)?;
    if lines.is_empty() {
        return fail("The cart is empty");
    }
    // Merge repeated scans of the same product into one line, keeping scan order.
    let mut merged: Vec<(String, i64)> = Vec::new();
    for l in lines {
        if l.qty <= 0 {
            return fail("Quantities must be at least 1");
        }
        match merged.iter_mut().find(|(id, _)| *id == l.product_id) {
            Some((_, q)) => *q += l.qty,
            None => merged.push((l.product_id.clone(), l.qty)),
        }
    }

    let tx = conn.transaction()?;
    let shift = current_shift(&tx)?.ok_or_else(|| PosError("Open a shift before selling".into()))?;
    let settings = get_settings(&tx)?;

    // Prices always come from the database, never from the screen.
    let mut priced = Vec::new();
    let mut subtotal = 0i64;
    for (product_id, qty) in &merged {
        let p = get_product(&tx, product_id)?;
        if !p.active {
            return fail(format!("\"{}\" is no longer for sale", p.name));
        }
        let line_total = p.price.checked_mul(*qty).ok_or("Quantity too large")?;
        subtotal += line_total;
        priced.push((p, *qty, line_total));
    }
    if discount < 0 || discount > subtotal {
        return fail("Discount must be between 0 and the subtotal");
    }
    // Tax rules are copied onto the sale so old receipts stay correct if settings change.
    let (rate, inclusive) = (settings.tax_rate_bp, settings.tax_inclusive);
    let net = subtotal - discount;
    let tax = tax_for(net, rate, inclusive);
    let total = if inclusive { net } else { net + tax };
    let (tendered, change) = if payment.method == "cash" {
        let t = payment.tendered.unwrap_or(total);
        if t < total {
            return fail("Cash received is less than the total");
        }
        (Some(t), t - total)
    } else {
        (None, 0)
    };

    let sale_id = new_id();
    let receipt_no = next_receipt_no(&tx)?;
    tx.execute(
        "INSERT INTO sales (id, receipt_no, kind, shift_id, cashier, subtotal, discount, total, tax_amount, tax_rate_bp, tax_inclusive, created_at)
         VALUES (?1, ?2, 'sale', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![sale_id, receipt_no, shift.id, shift.cashier, subtotal, discount, total, tax, rate, inclusive, now()],
    )?;
    for (p, qty, line_total) in &priced {
        tx.execute(
            "INSERT INTO sale_items (id, sale_id, product_id, name, barcode, qty, unit_price, line_total)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![new_id(), sale_id, p.id, p.name, p.barcode, qty, p.price, line_total],
        )?;
        move_stock(&tx, &p.id, -qty, "sale", Some(&sale_id))?;
    }
    tx.execute(
        "INSERT INTO payments (id, sale_id, method, amount, tendered, change) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![new_id(), sale_id, payment.method, total, tendered, change],
    )?;
    let sale = get_sale(&tx, &sale_id)?;
    enqueue(&tx, "sale", &sale_id, &sale)?;
    tx.commit()?;
    Ok(sale)
}

pub fn refund_sale(conn: &mut Connection, sale_id: &str, lines: &[RefundLine], reason: &str) -> Res<Sale> {
    if lines.iter().all(|l| l.qty == 0) {
        return fail("Choose at least one item to refund");
    }
    let reason = reason.trim();
    if reason.is_empty() {
        return fail("Enter a reason for the refund");
    }
    let tx = conn.transaction()?;
    let shift = current_shift(&tx)?.ok_or_else(|| PosError("Open a shift before refunding".into()))?;
    let original = get_sale(&tx, sale_id)?;
    if original.kind != "sale" {
        return fail("Only sales can be refunded");
    }

    let mut chosen = Vec::new();
    let mut gross = 0i64;
    for l in lines.iter().filter(|l| l.qty != 0) {
        if l.qty < 0 {
            return fail("Refund quantities must be positive");
        }
        let item = original
            .items
            .iter()
            .find(|i| i.id == l.sale_item_id)
            .ok_or("That item is not on this receipt")?;
        let left = item.qty - item.refunded_qty;
        if l.qty > left {
            return fail(format!("Only {left} of \"{}\" can still be refunded", item.name));
        }
        gross += item.unit_price * l.qty;
        chosen.push((item.clone(), l.qty));
    }

    // Spread the original bill discount over the refunded items and use the
    // original sale's tax rules. If this refund empties the receipt, refund exactly
    // what is left so the refunds always add up to what was paid.
    let fully_refunded = original
        .items
        .iter()
        .all(|i| i.qty - i.refunded_qty == chosen.iter().find(|(c, _)| c.id == i.id).map(|(_, q)| *q).unwrap_or(0));
    let (discount_part, tax, amount) = if fully_refunded {
        let (r_discount, r_tax, r_total): (i64, i64, i64) = tx.query_row(
            "SELECT IFNULL(-SUM(discount), 0), IFNULL(-SUM(tax_amount), 0), IFNULL(-SUM(total), 0)
             FROM sales WHERE original_sale_id = ?1",
            [&original.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        (original.discount - r_discount, original.tax_amount - r_tax, original.total - r_total)
    } else {
        let discount_part = if original.subtotal > 0 {
            (gross * original.discount + original.subtotal / 2) / original.subtotal
        } else {
            0
        };
        let net = gross - discount_part;
        let tax = tax_for(net, original.tax_rate_bp, original.tax_inclusive);
        (discount_part, tax, if original.tax_inclusive { net } else { net + tax })
    };

    let refund_id = new_id();
    let receipt_no = next_receipt_no(&tx)?;
    tx.execute(
        "INSERT INTO sales (id, receipt_no, kind, original_sale_id, shift_id, cashier, subtotal, discount, total,
                            tax_amount, tax_rate_bp, tax_inclusive, reason, created_at)
         VALUES (?1, ?2, 'refund', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            refund_id, receipt_no, original.id, shift.id, shift.cashier,
            -gross, -discount_part, -amount, -tax, original.tax_rate_bp, original.tax_inclusive, reason, now()
        ],
    )?;
    for (item, qty) in &chosen {
        tx.execute(
            "INSERT INTO sale_items (id, sale_id, product_id, name, barcode, qty, unit_price, line_total, refund_of_item_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![new_id(), refund_id, item.product_id, item.name, item.barcode, -qty, item.unit_price, -(item.unit_price * qty), item.id],
        )?;
        move_stock(&tx, &item.product_id, *qty, "refund", Some(&refund_id))?;
    }
    // Money goes back the way it came in.
    let method = original.payments.first().map(|p| p.method.clone()).unwrap_or_else(|| "cash".into());
    tx.execute(
        "INSERT INTO payments (id, sale_id, method, amount, tendered, change) VALUES (?1, ?2, ?3, ?4, NULL, 0)",
        params![new_id(), refund_id, method, -amount],
    )?;
    let refund = get_sale(&tx, &refund_id)?;
    enqueue(&tx, "refund", &refund_id, &refund)?;
    tx.commit()?;
    Ok(refund)
}

pub fn get_sale(conn: &Connection, id: &str) -> Res<Sale> {
    let mut sale = conn
        .query_row(
            "SELECT s.id, s.receipt_no, s.kind, s.original_sale_id, o.receipt_no, s.shift_id, s.cashier,
                    s.subtotal, s.discount, s.total, s.tax_amount, s.tax_rate_bp, s.tax_inclusive, s.reason, s.created_at
             FROM sales s LEFT JOIN sales o ON o.id = s.original_sale_id WHERE s.id = ?1",
            [id],
            |r| {
                Ok(Sale {
                    id: r.get(0)?,
                    receipt_no: r.get(1)?,
                    kind: r.get(2)?,
                    original_sale_id: r.get(3)?,
                    original_receipt_no: r.get(4)?,
                    shift_id: r.get(5)?,
                    cashier: r.get(6)?,
                    subtotal: r.get(7)?,
                    discount: r.get(8)?,
                    total: r.get(9)?,
                    tax_amount: r.get(10)?,
                    tax_rate_bp: r.get(11)?,
                    tax_inclusive: r.get::<_, i64>(12)? == 1,
                    reason: r.get(13)?,
                    created_at: r.get(14)?,
                    items: vec![],
                    payments: vec![],
                    refunded_total: 0,
                })
            },
        )
        .optional()?
        .ok_or_else(|| PosError("Receipt not found".into()))?;

    let mut stmt = conn.prepare(
        "SELECT i.id, i.product_id, i.name, i.barcode, i.qty, i.unit_price, i.line_total, i.refund_of_item_id,
                IFNULL((SELECT -SUM(r.qty) FROM sale_items r WHERE r.refund_of_item_id = i.id), 0)
         FROM sale_items i WHERE i.sale_id = ?1 ORDER BY i.rowid",
    )?;
    let items = stmt.query_map([id], |r| {
        Ok(SaleItem {
            id: r.get(0)?,
            product_id: r.get(1)?,
            name: r.get(2)?,
            barcode: r.get(3)?,
            qty: r.get(4)?,
            unit_price: r.get(5)?,
            line_total: r.get(6)?,
            refund_of_item_id: r.get(7)?,
            refunded_qty: r.get(8)?,
        })
    })?;
    sale.items = items.collect::<Result<Vec<_>, _>>()?;

    let mut stmt = conn.prepare("SELECT method, amount, tendered, change FROM payments WHERE sale_id = ?1 ORDER BY rowid")?;
    let pays = stmt.query_map([id], |r| Ok(Payment { method: r.get(0)?, amount: r.get(1)?, tendered: r.get(2)?, change: r.get(3)? }))?;
    sale.payments = pays.collect::<Result<Vec<_>, _>>()?;

    if sale.kind == "sale" {
        sale.refunded_total = conn.query_row(
            "SELECT IFNULL(-SUM(total), 0) FROM sales WHERE original_sale_id = ?1",
            [id],
            |r| r.get(0),
        )?;
    }
    Ok(sale)
}

pub fn list_sales(conn: &Connection, shift_id: Option<&str>, search: &str, limit: i64) -> Res<Vec<SaleSummary>> {
    let pattern = format!("%{}%", search.trim());
    let mut stmt = conn.prepare(
        "SELECT s.id, s.receipt_no, s.kind, s.total,
                (SELECT IFNULL(SUM(ABS(qty)), 0) FROM sale_items WHERE sale_id = s.id),
                IFNULL((SELECT method FROM payments WHERE sale_id = s.id LIMIT 1), ''),
                s.created_at
         FROM sales s
         WHERE (?1 IS NULL OR s.shift_id = ?1) AND s.receipt_no LIKE ?2
         ORDER BY s.created_at DESC, s.receipt_no DESC LIMIT ?3",
    )?;
    let rows = stmt.query_map(params![shift_id, pattern, limit], |r| {
        Ok(SaleSummary {
            id: r.get(0)?,
            receipt_no: r.get(1)?,
            kind: r.get(2)?,
            total: r.get(3)?,
            item_count: r.get(4)?,
            method: r.get(5)?,
            created_at: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// Copies the whole database to `dest` while the app keeps running.
pub fn backup(conn: &Connection, dest: &std::path::Path) -> Res<()> {
    if dest.exists() {
        std::fs::remove_file(dest).map_err(|e| PosError(format!("Backup failed: {e}")))?;
    }
    conn.execute("VACUUM INTO ?1", [dest.to_string_lossy()])?;
    Ok(())
}

/// Summary counts used by the status bar.
pub fn stock_alerts(conn: &Connection, threshold: i64) -> Res<BTreeMap<String, i64>> {
    let mut stmt = conn.prepare("SELECT name, stock FROM products WHERE active = 1 AND stock <= ?1 ORDER BY stock, name LIMIT 20")?;
    let rows = stmt.query_map([threshold], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    Ok(rows.collect::<Result<BTreeMap<_, _>, _>>()?)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (Connection, Vec<Product>) {
        let mut conn = open_in_memory().unwrap();
        open_shift(&mut conn, "Naing", 100_000).unwrap();
        let products = list_products(&conn, "", false).unwrap();
        (conn, products)
    }

    fn by_name<'a>(ps: &'a [Product], name: &str) -> &'a Product {
        ps.iter().find(|p| p.name.starts_with(name)).unwrap()
    }

    fn cash(t: i64) -> PaymentInput {
        PaymentInput { method: "cash".into(), tendered: Some(t) }
    }

    fn set_tax(conn: &Connection, rate_bp: i64, inclusive: bool) {
        let s = get_settings(conn).unwrap();
        save_settings(
            conn,
            &SettingsInput {
                shop_name: s.shop_name,
                shop_address: s.shop_address,
                tax_id: s.tax_id,
                receipt_prefix: s.receipt_prefix,
                receipt_footer: s.receipt_footer,
                currency_symbol: s.currency_symbol,
                tax_label: s.tax_label,
                tax_rate_bp: rate_bp,
                tax_inclusive: inclusive,
                server_url: s.server_url,
            },
        )
        .unwrap();
    }

    #[test]
    fn seeds_myanmar_defaults_and_products_once() {
        let conn = open_in_memory().unwrap();
        assert_eq!(list_products(&conn, "", false).unwrap().len(), 10);
        let s = get_settings(&conn).unwrap();
        assert_eq!(s.receipt_prefix, "T1");
        assert_eq!((s.currency_symbol.as_str(), s.currency_decimals), ("Ks", 0));
        assert_eq!((s.tax_label.as_str(), s.tax_rate_bp, s.tax_inclusive), ("Commercial tax", 500, true));
        migrate(&conn).unwrap();
        assert_eq!(list_products(&conn, "", false).unwrap().len(), 10, "re-running migrate must not reseed");
    }

    #[test]
    fn sale_updates_stock_receipt_and_outbox() {
        let (mut conn, ps) = setup();
        let water = by_name(&ps, "Drinking water");
        let chips = by_name(&ps, "Potato chips");
        let lines = vec![
            CartLine { product_id: water.id.clone(), qty: 2 },
            CartLine { product_id: chips.id.clone(), qty: 1 },
            CartLine { product_id: water.id.clone(), qty: 1 },
        ];
        let sale = create_sale(&mut conn, &lines, 0, &cash(5000)).unwrap();
        assert_eq!(sale.receipt_no, "T1-000001");
        assert_eq!(sale.items.len(), 2, "repeated scans merge into one line");
        assert_eq!(sale.subtotal, 3 * 500 + 1500);
        assert_eq!(sale.total, 3000);
        assert_eq!(sale.payments[0].change, 2000);
        assert_eq!(sale.tax_amount, 143); // 3000 * 5 / 105 = 142.86, tax already inside the price
        assert_eq!(get_product(&conn, &water.id).unwrap().stock, water.stock - 3);
        let events = pending_events(&conn, 100).unwrap();
        assert_eq!(events.last().unwrap().entity, "sale");
        assert_eq!(events.last().unwrap().payload["receiptNo"], "T1-000001");
    }

    #[test]
    fn rejects_bad_sales_without_side_effects() {
        let (mut conn, ps) = setup();
        let water = by_name(&ps, "Drinking water");
        let line = vec![CartLine { product_id: water.id.clone(), qty: 1 }];
        assert!(create_sale(&mut conn, &line, 0, &cash(100)).is_err(), "not enough cash");
        assert!(create_sale(&mut conn, &line, 800, &cash(1000)).is_err(), "discount above subtotal");
        assert!(create_sale(&mut conn, &[], 0, &cash(0)).is_err(), "empty cart");
        assert!(create_sale(&mut conn, &line, 0, &PaymentInput { method: "bitcoin".into(), tendered: None }).is_err());
        assert_eq!(get_product(&conn, &water.id).unwrap().stock, water.stock);
        // The failed attempts must not burn receipt numbers.
        let sale = create_sale(&mut conn, &line, 0, &cash(500)).unwrap();
        assert_eq!(sale.receipt_no, "T1-000001");
    }

    #[test]
    fn selling_requires_open_shift() {
        let mut conn = open_in_memory().unwrap();
        let p = list_products(&conn, "", false).unwrap().remove(0);
        let err = create_sale(&mut conn, &[CartLine { product_id: p.id, qty: 1 }], 0, &cash(10_000)).unwrap_err();
        assert!(err.0.contains("Open a shift"));
    }

    #[test]
    fn partial_then_full_refund_matches_original_total() {
        let (mut conn, ps) = setup();
        let cola = by_name(&ps, "Cola");
        let bread = by_name(&ps, "Bread");
        let lines = vec![
            CartLine { product_id: cola.id.clone(), qty: 3 },
            CartLine { product_id: bread.id.clone(), qty: 1 },
        ];
        // 3 x 1,500 + 2,500 = 7,000 Ks, minus 100 Ks discount = 6,900 Ks.
        let sale = create_sale(&mut conn, &lines, 100, &cash(6900)).unwrap();
        assert_eq!(sale.total, 6900);
        let cola_item = sale.items.iter().find(|i| i.product_id == cola.id).unwrap().clone();
        let bread_item = sale.items.iter().find(|i| i.product_id == bread.id).unwrap().clone();

        let r1 = refund_sale(&mut conn, &sale.id, &[RefundLine { sale_item_id: cola_item.id.clone(), qty: 1 }], "Damaged").unwrap();
        assert_eq!(r1.kind, "refund");
        assert_eq!(r1.receipt_no, "T1-000002");
        assert_eq!(r1.original_receipt_no.as_deref(), Some("T1-000001"));
        // 1,500 Ks minus its share of the 100 Ks discount (1500/7000 = 21 Ks)
        assert_eq!(r1.total, -(1500 - 21));
        assert_eq!(get_product(&conn, &cola.id).unwrap().stock, cola.stock - 2);

        let too_many = refund_sale(&mut conn, &sale.id, &[RefundLine { sale_item_id: cola_item.id.clone(), qty: 3 }], "x");
        assert!(too_many.unwrap_err().0.contains("Only 2"));

        let r2 = refund_sale(
            &mut conn,
            &sale.id,
            &[
                RefundLine { sale_item_id: cola_item.id.clone(), qty: 2 },
                RefundLine { sale_item_id: bread_item.id.clone(), qty: 1 },
            ],
            "Customer changed mind",
        )
        .unwrap();
        assert_eq!(-(r1.total + r2.total), sale.total, "refunds add up to exactly what was paid");
        assert_eq!(-(r1.tax_amount + r2.tax_amount), sale.tax_amount, "and so does the tax");
        let after = get_sale(&conn, &sale.id).unwrap();
        assert_eq!(after.refunded_total, sale.total);
        assert!(after.items.iter().all(|i| i.refunded_qty == i.qty));
        assert!(refund_sale(&mut conn, &r2.id, &[RefundLine { sale_item_id: r2.items[0].id.clone(), qty: 1 }], "x").is_err());
    }

    #[test]
    fn tax_added_on_top_when_prices_exclude_it() {
        let (mut conn, ps) = setup();
        set_tax(&conn, 500, false);
        let cola = by_name(&ps, "Cola");
        let sale = create_sale(&mut conn, &[CartLine { product_id: cola.id.clone(), qty: 2 }], 0, &cash(3150)).unwrap();
        assert_eq!((sale.subtotal, sale.tax_amount, sale.total), (3000, 150, 3150));
        assert!(!sale.tax_inclusive);

        let r1 = refund_sale(&mut conn, &sale.id, &[RefundLine { sale_item_id: sale.items[0].id.clone(), qty: 1 }], "x").unwrap();
        assert_eq!((r1.tax_amount, r1.total), (-75, -1575));

        // Changing the setting later must not change how old receipts are refunded.
        set_tax(&conn, 500, true);
        let r2 = refund_sale(&mut conn, &sale.id, &[RefundLine { sale_item_id: sale.items[0].id.clone(), qty: 1 }], "x").unwrap();
        assert_eq!((r2.tax_amount, r2.total), (-75, -1575));

        let shift = current_shift(&conn).unwrap().unwrap();
        let rep = shift_report(&conn, &shift.id).unwrap();
        assert_eq!((rep.net_sales, rep.tax_amount), (0, 0));
    }

    #[test]
    fn shift_report_and_cash_count() {
        let (mut conn, ps) = setup();
        let milk = by_name(&ps, "Condensed milk");
        let tea = by_name(&ps, "Green tea");
        let s1 = create_sale(&mut conn, &[CartLine { product_id: milk.id.clone(), qty: 2 }], 0, &cash(5000)).unwrap();
        create_sale(&mut conn, &[CartLine { product_id: tea.id.clone(), qty: 1 }], 0, &PaymentInput { method: "qr".into(), tendered: None }).unwrap();
        refund_sale(&mut conn, &s1.id, &[RefundLine { sale_item_id: s1.items[0].id.clone(), qty: 1 }], "Dented").unwrap();

        let open = current_shift(&conn).unwrap().unwrap();
        let live = shift_report(&conn, &open.id).unwrap();
        assert_eq!(live.sale_count, 2);
        assert_eq!(live.refund_count, 1);
        assert_eq!(live.gross_sales, 4400 + 1800);
        assert_eq!(live.refunds_total, 2200);
        assert_eq!(live.net_sales, 4000);
        // Opening 100,000 Ks + 4,400 cash sale - 2,200 cash refund. The mobile-pay sale is not in the drawer.
        assert_eq!(live.expected_cash, 100_000 + 4400 - 2200);

        let closed = close_shift(&mut conn, 102_100, "Short 100").unwrap();
        assert_eq!(closed.difference, Some(-100));
        assert!(current_shift(&conn).unwrap().is_none());
        let qr = closed.by_method.iter().find(|m| m.method == "qr").unwrap();
        assert_eq!(qr.amount, 1800);
        let milk_top = closed.top_items.iter().find(|t| t.name == "Condensed milk can").unwrap();
        assert_eq!((milk_top.qty, milk_top.amount), (1, 2200), "refunded units are netted out");
    }

    #[test]
    fn products_barcodes_unique_and_stock_adjustments() {
        let (mut conn, ps) = setup();
        let dup = ProductInput {
            id: None,
            barcode: ps[0].barcode.clone(),
            name: "Clash".into(),
            price: 100,
            initial_stock: None,
            category: None,
            active: true,
        };
        assert!(save_product(&mut conn, &dup).unwrap_err().0.contains("already used"));
        let ok = save_product(&mut conn, &ProductInput { barcode: Some("123".into()), initial_stock: Some(5), ..dup }).unwrap();
        assert_eq!(ok.stock, 5);
        assert_eq!(find_by_barcode(&conn, " 123 ").unwrap().unwrap().id, ok.id);
        let after = adjust_stock(&mut conn, &ok.id, 7, "Delivery").unwrap();
        assert_eq!(after.stock, 12);
    }

    #[test]
    fn delete_erases_unsold_products_and_hides_sold_ones() {
        let (mut conn, ps) = setup();
        let tissue = by_name(&ps, "Tissue");
        let cola = by_name(&ps, "Cola");
        create_sale(&mut conn, &[CartLine { product_id: cola.id.clone(), qty: 1 }], 0, &cash(1500)).unwrap();

        assert_eq!(delete_product(&mut conn, &tissue.id).unwrap(), "deleted");
        assert!(get_product(&conn, &tissue.id).is_err());

        assert_eq!(delete_product(&mut conn, &cola.id).unwrap(), "hidden");
        assert!(!get_product(&conn, &cola.id).unwrap().active);
        assert!(list_products(&conn, "Cola", false).unwrap().is_empty(), "hidden from the till");
        let receipt = list_sales(&conn, None, "", 10).unwrap();
        assert_eq!(get_sale(&conn, &receipt[0].id).unwrap().items[0].name, "Cola can 325ml", "old receipt intact");
    }

    #[test]
    fn price_change_does_not_touch_old_receipts() {
        let (mut conn, ps) = setup();
        let water = by_name(&ps, "Drinking water");
        let sale = create_sale(&mut conn, &[CartLine { product_id: water.id.clone(), qty: 1 }], 0, &cash(500)).unwrap();
        save_product(
            &mut conn,
            &ProductInput {
                id: Some(water.id.clone()),
                barcode: water.barcode.clone(),
                name: water.name.clone(),
                price: 600,
                initial_stock: None,
                category: water.category.clone(),
                active: true,
            },
        )
        .unwrap();
        assert_eq!(get_product(&conn, &water.id).unwrap().price, 600);
        assert_eq!(get_sale(&conn, &sale.id).unwrap().items[0].unit_price, 500);
        let next = create_sale(&mut conn, &[CartLine { product_id: water.id.clone(), qty: 1 }], 0, &cash(600)).unwrap();
        assert_eq!(next.total, 600);
    }

    #[test]
    fn outbox_marking() {
        let (mut conn, _) = setup();
        let ids: Vec<i64> = pending_events(&conn, 100).unwrap().iter().map(|e| e.id).collect();
        assert!(!ids.is_empty());
        mark_failed(&mut conn, &ids, "offline").unwrap();
        assert_eq!(sync_status(&conn).unwrap().last_error.as_deref(), Some("offline"));
        mark_sent(&mut conn, &ids).unwrap();
        let st = sync_status(&conn).unwrap();
        assert_eq!(st.pending, 0);
        assert!(st.last_error.is_none());
    }

    #[test]
    fn upgrades_a_first_version_database() {
        // Build a database exactly as version 1 left it.
        let conn = Connection::open_in_memory().unwrap();
        let v1 = SCHEMA.replace(
            "tax_amount       INTEGER NOT NULL DEFAULT 0,\n    tax_rate_bp      INTEGER NOT NULL DEFAULT 0,\n    tax_inclusive    INTEGER NOT NULL DEFAULT 1,",
            "vat_amount       INTEGER NOT NULL DEFAULT 0,",
        );
        assert!(v1.contains("vat_amount"), "test must really build the old layout");
        conn.execute_batch(&v1).unwrap();
        for (k, v) in [("device_id", "dev-1"), ("shop_name", "Old Shop"), ("receipt_prefix", "T1"), ("receipt_seq", "0"), ("vat_rate_bp", "700")] {
            set_setting(&conn, k, v).unwrap();
        }
        conn.execute(
            "INSERT INTO products (id, barcode, name, price, stock, category, active, created_at, updated_at)
             VALUES ('p1', '111', 'Old item', 1000, 5, NULL, 1, 'x', 'x')",
            [],
        )
        .unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();

        let mut conn = init(conn).unwrap();
        let s = get_settings(&conn).unwrap();
        assert_eq!((s.currency_symbol.as_str(), s.currency_decimals, s.tax_rate_bp), ("฿", 2, 700));
        assert_eq!(s.shop_name, "Old Shop", "existing settings are kept");
        assert_eq!(list_products(&conn, "", false).unwrap().len(), 1, "no demo products added to an existing shop");
        open_shift(&mut conn, "A", 0).unwrap();
        let sale = create_sale(&mut conn, &[CartLine { product_id: "p1".into(), qty: 1 }], 0, &cash(1000)).unwrap();
        assert_eq!((sale.tax_amount, sale.tax_rate_bp), (65, 700));
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(version, 2);
        init(conn).unwrap(); // running the upgrade check again is harmless
    }

    #[test]
    fn tax_rounding() {
        assert_eq!(tax_for(10_500, 500, true), 500);
        assert_eq!(tax_for(-10_500, 500, true), -500);
        assert_eq!(tax_for(10_000, 500, false), 500);
        assert_eq!(tax_for(10_000, 0, false), 0);
    }
}
