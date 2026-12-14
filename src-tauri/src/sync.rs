//! Keeps a till in step with the shop's server whenever the internet is available.
//!
//! 1. Upload: POST <server_url>
//!    { "deviceId": "...", "events": [ { "id": 1, "entity": "sale", "entityId": "...", "payload": {...}, "createdAt": "..." } ] }
//!    Any 2xx reply means "stored". The server must ignore events it has already
//!    seen (same deviceId + id), because a lost reply makes the till send them again.
//!
//! 2. Download: GET <server_url>  ->  { "products": [ { "id", "barcode", "name", "price", "stock", "category", "active" } ] }
//!    The shared product list with the shop-wide stock. Servers that don't
//!    offer this (no "products" in the reply) simply skip this step.

use crate::db::{self, PosError, RemoteProduct, Res};
use rusqlite::Connection;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BATCH: i64 = 100;

pub fn lock(db: &Arc<Mutex<Connection>>) -> Res<std::sync::MutexGuard<'_, Connection>> {
    db.lock().map_err(|_| PosError("Database is busy, please retry".into()))
}

fn describe(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let detail = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v["error"].as_str().map(String::from))
                .unwrap_or_default();
            if detail.is_empty() { format!("Server replied with error {code}") } else { format!("Server replied with error {code}: {detail}") }
        }
        ureq::Error::Transport(t) => format!("Could not reach server: {t}"),
    }
}

fn record_error(db: &Arc<Mutex<Connection>>, msg: &str) -> PosError {
    if let Ok(mut conn) = lock(db) {
        let _ = db::mark_failed(&mut conn, &[], msg);
    }
    PosError(msg.to_string())
}

/// Downloads the shared product list. `Ok(None)` = this server doesn't share stock.
fn fetch_catalog(url: &str) -> Result<Option<Vec<RemoteProduct>>, String> {
    match ureq::get(url).timeout(Duration::from_secs(20)).call() {
        Ok(resp) => {
            let body = resp.into_string().map_err(|e| format!("Could not read server reply: {e}"))?;
            let v: serde_json::Value = serde_json::from_str(&body).map_err(|_| "Server reply is not JSON".to_string())?;
            match v.get("products") {
                Some(list) => serde_json::from_value(list.clone())
                    .map(Some)
                    .map_err(|e| format!("Server sent an unexpected product list: {e}")),
                None => Ok(None),
            }
        }
        Err(ureq::Error::Status(404 | 405, _)) => Ok(None),
        Err(e) => Err(describe(e)),
    }
}

fn download(db: &Arc<Mutex<Connection>>, url: &str) -> Res<()> {
    match fetch_catalog(url) {
        Ok(Some(remote)) => {
            let mut conn = lock(db)?;
            db::apply_catalog(&mut conn, &remote)?;
            Ok(())
        }
        Ok(None) => Ok(()),
        Err(msg) => Err(record_error(db, &msg)),
    }
}

/// Uploads every pending event, then downloads the shared stock.
/// Returns how many events were uploaded.
pub fn sync_once(db: &Arc<Mutex<Connection>>) -> Res<usize> {
    let (url, joined) = {
        let conn = lock(db)?;
        (db::get_settings(&conn)?.server_url, db::catalog_joined(&conn)?)
    };
    if url.is_empty() {
        return Err("Set a sync server URL in Settings first".into());
    }

    // First contact with a shop that already has a product list: take that list
    // before uploading, so this till's sample products don't get uploaded as duplicates.
    if !joined {
        download(db, &url)?;
    }

    let mut delivered = 0;
    loop {
        // Hold the lock only while reading, never during the network call,
        // so the cashier is never blocked by a slow connection.
        let (device_id, events) = {
            let conn = lock(db)?;
            (db::get_settings(&conn)?.device_id, db::pending_events(&conn, BATCH)?)
        };
        if events.is_empty() {
            break;
        }
        let ids: Vec<i64> = events.iter().map(|e| e.id).collect();
        let body = serde_json::json!({ "deviceId": device_id, "events": events }).to_string();

        let result = ureq::post(&url)
            .timeout(Duration::from_secs(15))
            .set("Content-Type", "application/json")
            .send_string(&body);

        let mut conn = lock(db)?;
        match result {
            Ok(_) => {
                db::mark_sent(&mut conn, &ids)?;
                delivered += ids.len();
            }
            Err(e) => {
                let msg = describe(e);
                db::mark_failed(&mut conn, &ids, &msg)?;
                return Err(msg.into());
            }
        }
    }

    // Now the server has everything from this till: take the shop-wide stock.
    download(db, &url)?;
    {
        let mut conn = lock(db)?;
        db::mark_sent(&mut conn, &[])?; // records a successful sync
    }
    Ok(delivered)
}

/// Runs forever in a background thread, trying every `every` seconds.
pub fn spawn_worker(db: Arc<Mutex<Connection>>, every: Duration) {
    std::thread::spawn(move || loop {
        std::thread::sleep(every);
        let should_try = lock(&db)
            .and_then(|c| db::sync_status(&c))
            .map(|s| !s.server_url.is_empty())
            .unwrap_or(false);
        if should_try {
            // Errors are already recorded in the database for the status screen.
            let _ = sync_once(&db);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    fn set_url(db: &Arc<Mutex<Connection>>, url: &str) {
        let c = lock(db).unwrap();
        let s = db::get_settings(&c).unwrap();
        db::save_settings(
            &c,
            &db::SettingsInput {
                shop_name: s.shop_name,
                shop_address: s.shop_address,
                tax_id: s.tax_id,
                receipt_prefix: s.receipt_prefix,
                receipt_footer: s.receipt_footer,
                currency_symbol: s.currency_symbol,
                tax_label: s.tax_label,
                tax_rate_bp: s.tax_rate_bp,
                tax_inclusive: s.tax_inclusive,
                server_url: url.into(),
            },
        )
        .unwrap();
    }

    /// A tiny shop server that behaves like supabase/02_shared_stock.sql:
    /// applies each (device, event id) once and serves the shared stock.
    #[derive(Default)]
    struct Shop {
        seen: HashSet<(String, i64)>,
        products: HashMap<String, serde_json::Value>,
        posts: usize,
    }

    impl Shop {
        fn apply(&mut self, body: &serde_json::Value) {
            let device = body["deviceId"].as_str().unwrap().to_string();
            for e in body["events"].as_array().unwrap() {
                if !self.seen.insert((device.clone(), e["id"].as_i64().unwrap())) {
                    continue;
                }
                let p = &e["payload"];
                match e["entity"].as_str().unwrap() {
                    "product" => {
                        let id = p["id"].as_str().unwrap().to_string();
                        let stock = self.products.get(&id).map(|x| x["stock"].clone()).unwrap_or(p["stock"].clone());
                        let mut v = p.clone();
                        v["stock"] = stock;
                        self.products.insert(id, v);
                    }
                    "product_delete" => {
                        if let Some(v) = self.products.get_mut(e["entityId"].as_str().unwrap()) {
                            v["active"] = false.into();
                        }
                    }
                    "stock_adjustment" => {
                        if let Some(v) = self.products.get_mut(p["product"]["id"].as_str().unwrap()) {
                            v["stock"] = (v["stock"].as_i64().unwrap() + p["change"].as_i64().unwrap()).into();
                        }
                    }
                    "sale" | "refund" => {
                        for item in p["items"].as_array().unwrap() {
                            if let Some(v) = self.products.get_mut(item["productId"].as_str().unwrap()) {
                                v["stock"] = (v["stock"].as_i64().unwrap() - item["qty"].as_i64().unwrap()).into();
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// Starts the fake shop server; `online` false makes it refuse with 503.
    fn start_shop() -> (String, Arc<Mutex<Shop>>, Arc<Mutex<bool>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/sync", listener.local_addr().unwrap());
        let shop = Arc::new(Mutex::new(Shop::default()));
        let online = Arc::new(Mutex::new(true));
        let (shop2, online2) = (shop.clone(), online.clone());
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let mut sock = conn.unwrap();
                let mut reader = BufReader::new(sock.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut len = 0usize;
                loop {
                    let mut h = String::new();
                    reader.read_line(&mut h).unwrap();
                    if h == "\r\n" || h.is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0u8; len];
                reader.read_exact(&mut body).unwrap();
                let (status, reply) = if !*online2.lock().unwrap() {
                    ("503 Service Unavailable", "{\"error\":\"down\"}".to_string())
                } else if first.starts_with("POST") {
                    let mut s = shop2.lock().unwrap();
                    s.posts += 1;
                    s.apply(&serde_json::from_slice(&body).unwrap());
                    ("200 OK", "{\"ok\":true}".to_string())
                } else {
                    let s = shop2.lock().unwrap();
                    let list: Vec<_> = s.products.values().cloned().collect();
                    ("200 OK", serde_json::json!({ "products": list }).to_string())
                };
                let _ = write!(sock, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            }
        });
        (url, shop, online)
    }

    fn till() -> Arc<Mutex<Connection>> {
        Arc::new(Mutex::new(db::open_in_memory().unwrap()))
    }

    fn stock_of(db: &Arc<Mutex<Connection>>, barcode: &str) -> i64 {
        db::find_by_barcode(&lock(db).unwrap(), barcode).unwrap().unwrap().stock
    }

    fn sell(db: &Arc<Mutex<Connection>>, barcode: &str, qty: i64) -> db::Sale {
        let mut c = lock(db).unwrap();
        if db::current_shift(&c).unwrap().is_none() {
            db::open_shift(&mut c, "Test", 0).unwrap();
        }
        let p = db::find_by_barcode(&c, barcode).unwrap().unwrap();
        db::create_sale(
            &mut c,
            &[db::CartLine { product_id: p.id, qty }],
            0,
            &db::PaymentInput { method: "cash".into(), tendered: None },
        )
        .unwrap()
    }

    const WATER: &str = "8830000000011";
    const COLA: &str = "8830000000028";

    #[test]
    fn offline_keeps_events_then_delivers_when_online() {
        let db = till();
        let pending_before = db::sync_status(&lock(&db).unwrap()).unwrap().pending;
        assert!(pending_before > 0, "seed products are queued");

        // Nothing listens on this port: the sync must fail but lose nothing.
        set_url(&db, "http://127.0.0.1:9/sync");
        assert!(sync_once(&db).is_err());
        let st = db::sync_status(&lock(&db).unwrap()).unwrap();
        assert_eq!(st.pending, pending_before);
        assert!(st.last_error.unwrap().contains("Could not reach"));

        let (url, shop, _) = start_shop();
        set_url(&db, &url);
        // Everything queued, plus the full product list shared once with the empty shop.
        assert_eq!(sync_once(&db).unwrap() as i64, pending_before + 10);
        assert_eq!(shop.lock().unwrap().products.len(), 10, "first till shares its product list");
        let st = db::sync_status(&lock(&db).unwrap()).unwrap();
        assert_eq!(st.pending, 0);
        assert!(st.last_error.is_none());
        assert!(st.catalog_shared && st.last_pull_at.is_some());
    }

    #[test]
    fn two_tills_share_one_stock_count() {
        let (url, shop, online) = start_shop();
        let a = till();
        let b = till();
        set_url(&a, &url);
        set_url(&b, &url);

        // Till A connects first: its products become the shop's list (water 48, cola 36).
        sync_once(&a).unwrap();
        // Till B joins: it drops its own sample products and takes the shop's list.
        sync_once(&b).unwrap();
        assert_eq!(shop.lock().unwrap().products.len(), 10, "no duplicate products from till B");
        let a_water_id = db::find_by_barcode(&lock(&a).unwrap(), WATER).unwrap().unwrap().id;
        let b_water_id = db::find_by_barcode(&lock(&b).unwrap(), WATER).unwrap().unwrap().id;
        assert_eq!(a_water_id, b_water_id, "both tills use the same product ids");
        assert_eq!(stock_of(&b, WATER), 48);

        // A sells 5 water, B sells 3 water; after syncing both see 40.
        sell(&a, WATER, 5);
        sell(&b, WATER, 3);
        assert_eq!(stock_of(&a, WATER), 43, "A's own sale shows at once");
        sync_once(&a).unwrap();
        sync_once(&b).unwrap();
        sync_once(&a).unwrap();
        assert_eq!(stock_of(&a, WATER), 40);
        assert_eq!(stock_of(&b, WATER), 40);
        assert_eq!(shop.lock().unwrap().products.values().find(|p| p["barcode"] == WATER).unwrap()["stock"], 40);

        // B goes offline and keeps selling; its sales are not lost when A's news arrives.
        *online.lock().unwrap() = false;
        sell(&b, COLA, 2);
        assert!(sync_once(&b).is_err());
        assert_eq!(stock_of(&b, COLA), 34);
        *online.lock().unwrap() = true;
        sell(&a, COLA, 1);
        {
            let mut c = lock(&a).unwrap();
            let cola = db::find_by_barcode(&c, COLA).unwrap().unwrap();
            db::adjust_stock(&mut c, &cola.id, 24, "Delivery").unwrap();
        }
        sync_once(&a).unwrap(); // shop now: 36 - 1 + 24 = 59
        sync_once(&b).unwrap(); // B uploads its 2, then downloads
        assert_eq!(stock_of(&b, COLA), 57);
        sync_once(&a).unwrap();
        assert_eq!(stock_of(&a, COLA), 57);

        // A price change on A reaches B.
        {
            let mut c = lock(&a).unwrap();
            let w = db::find_by_barcode(&c, WATER).unwrap().unwrap();
            db::save_product(
                &mut c,
                &db::ProductInput {
                    id: Some(w.id),
                    barcode: w.barcode,
                    name: w.name,
                    price: 600,
                    initial_stock: None,
                    category: w.category,
                    active: true,
                },
            )
            .unwrap();
        }
        sync_once(&a).unwrap();
        sync_once(&b).unwrap();
        let bw = db::find_by_barcode(&lock(&b).unwrap(), WATER).unwrap().unwrap();
        assert_eq!((bw.price, bw.stock), (600, 40), "price updated, stock untouched");

        // Re-sending is harmless: the shop counted every sale exactly once.
        let posts_before = shop.lock().unwrap().posts;
        sync_once(&a).unwrap();
        assert_eq!(shop.lock().unwrap().posts, posts_before, "nothing left to send");
    }

    #[test]
    fn till_that_synced_before_shares_products_with_a_new_empty_server() {
        let (old_url, _old, _) = start_shop();
        let a = till();
        set_url(&a, &old_url);
        sync_once(&a).unwrap();
        sell(&a, WATER, 3);
        sync_once(&a).unwrap(); // everything already sent to the old server

        let (url, shop, _) = start_shop(); // fresh server with no products
        set_url(&a, &url);
        sync_once(&a).unwrap();
        let s = shop.lock().unwrap();
        assert_eq!(s.products.len(), 10, "product list shared again");
        assert_eq!(s.products.values().find(|p| p["barcode"] == WATER).unwrap()["stock"], 45, "with today's stock");
    }

    #[test]
    fn download_keeps_unsent_local_sales() {
        let (url, _shop, online) = start_shop();
        let a = till();
        set_url(&a, &url);
        sync_once(&a).unwrap();
        // Offline sale, then a download that knows nothing about it.
        *online.lock().unwrap() = false;
        sell(&a, WATER, 4);
        *online.lock().unwrap() = true;
        let remote: Vec<RemoteProduct> = {
            let c = lock(&a).unwrap();
            db::list_products(&c, "", true)
                .unwrap()
                .into_iter()
                .map(|p| RemoteProduct {
                    stock: if p.barcode.as_deref() == Some(WATER) { 48 } else { p.stock },
                    id: p.id,
                    barcode: p.barcode,
                    name: p.name,
                    price: p.price,
                    category: p.category,
                    active: p.active,
                })
                .collect()
        };
        db::apply_catalog(&mut lock(&a).unwrap(), &remote).unwrap();
        assert_eq!(stock_of(&a, WATER), 44, "server 48 minus the 4 not yet uploaded");
    }
}
