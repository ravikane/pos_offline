//! Sends the outbox to a server when the internet is available.
//!
//! The protocol is intentionally tiny so any backend can implement it:
//!   POST <server_url>
//!   { "deviceId": "...", "events": [ { "id": 1, "entity": "sale", "entityId": "...", "payload": {...}, "createdAt": "..." } ] }
//! Any 2xx reply means "stored". The server must ignore events it has already
//! seen (same deviceId + id), because a lost reply makes the till send them again.

use crate::db::{self, PosError, Res};
use rusqlite::Connection;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BATCH: i64 = 100;

pub fn lock(db: &Arc<Mutex<Connection>>) -> Res<std::sync::MutexGuard<'_, Connection>> {
    db.lock().map_err(|_| PosError("Database is busy, please retry".into()))
}

/// Sends every pending event. Returns how many were delivered.
pub fn sync_once(db: &Arc<Mutex<Connection>>) -> Res<usize> {
    let mut delivered = 0;
    loop {
        // Hold the lock only while reading, never during the network call,
        // so the cashier is never blocked by a slow connection.
        let (url, device_id, events) = {
            let conn = lock(db)?;
            let s = db::get_settings(&conn)?;
            (s.server_url, s.device_id, db::pending_events(&conn, BATCH)?)
        };
        if url.is_empty() {
            return Err("Set a sync server URL in Settings first".into());
        }
        if events.is_empty() {
            return Ok(delivered);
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
                let msg = match e {
                    ureq::Error::Status(code, _) => format!("Server replied with error {code}"),
                    ureq::Error::Transport(t) => format!("Could not reach server: {t}"),
                };
                db::mark_failed(&mut conn, &ids, &msg)?;
                return Err(msg.into());
            }
        }
    }
}

/// Runs forever in a background thread, trying every `every` seconds.
pub fn spawn_worker(db: Arc<Mutex<Connection>>, every: Duration) {
    std::thread::spawn(move || loop {
        std::thread::sleep(every);
        let should_try = lock(&db)
            .and_then(|c| db::sync_status(&c))
            .map(|s| !s.server_url.is_empty() && s.pending > 0)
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
    use std::io::{Read, Write};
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

    /// One-shot HTTP server that replies 200 and hands back the request body.
    fn fake_server() -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/sync", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 65536];
            loop {
                let n = sock.read(&mut chunk).unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).to_string();
                if let Some(split) = text.find("\r\n\r\n") {
                    let len: usize = text
                        .lines()
                        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
                        .unwrap_or(0);
                    if buf.len() >= split + 4 + len {
                        sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").unwrap();
                        return text[split + 4..].to_string();
                    }
                }
            }
        });
        (url, handle)
    }

    #[test]
    fn offline_keeps_events_then_delivers_when_online() {
        let db = Arc::new(Mutex::new(db::open_in_memory().unwrap()));
        let pending_before = db::sync_status(&lock(&db).unwrap()).unwrap().pending;
        assert!(pending_before > 0, "seed products are queued");

        // Nothing listens on this port: the sync must fail but lose nothing.
        set_url(&db, "http://127.0.0.1:9/sync");
        assert!(sync_once(&db).is_err());
        let st = db::sync_status(&lock(&db).unwrap()).unwrap();
        assert_eq!(st.pending, pending_before);
        assert!(st.last_error.unwrap().contains("Could not reach"));

        let (url, server) = fake_server();
        set_url(&db, &url);
        assert_eq!(sync_once(&db).unwrap() as i64, pending_before);
        let body: serde_json::Value = serde_json::from_str(&server.join().unwrap()).unwrap();
        assert_eq!(body["events"].as_array().unwrap().len() as i64, pending_before);
        assert_eq!(body["events"][0]["entity"], "product");
        let st = db::sync_status(&lock(&db).unwrap()).unwrap();
        assert_eq!(st.pending, 0);
        assert!(st.last_error.is_none());
    }
}
