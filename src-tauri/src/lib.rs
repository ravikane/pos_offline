mod db;
mod sync;

use db::{
    CartLine, PaymentInput, PosError, Product, ProductInput, RefundLine, Res, Sale, SaleSummary, Settings,
    SettingsInput, Shift, ShiftReport, SyncStatus,
};
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{Manager, State};

pub struct AppState {
    db: Arc<Mutex<Connection>>,
    data_dir: PathBuf,
}

impl AppState {
    fn with<T>(&self, f: impl FnOnce(&mut Connection) -> Res<T>) -> Res<T> {
        let mut conn = sync::lock(&self.db)?;
        f(&mut conn)
    }

    /// Copies the database into <app data>/backups and keeps the newest 30 copies.
    fn backup(&self) -> Res<String> {
        let dir = self.data_dir.join("backups");
        std::fs::create_dir_all(&dir).map_err(|e| PosError(format!("Backup failed: {e}")))?;
        let file = dir.join(format!("pos-{}.db", chrono::Local::now().format("%Y%m%d-%H%M%S")));
        self.with(|c| db::backup(c, &file))?;

        if let Ok(entries) = std::fs::read_dir(&dir) {
            let mut old: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "db"))
                .collect();
            old.sort();
            let excess = old.len().saturating_sub(30);
            for p in old.into_iter().take(excess) {
                let _ = std::fs::remove_file(p);
            }
        }
        Ok(file.to_string_lossy().into_owned())
    }
}

// --- Settings -------------------------------------------------------------

#[tauri::command]
fn get_settings(state: State<AppState>) -> Res<Settings> {
    state.with(|c| db::get_settings(c))
}

#[tauri::command]
fn save_settings(state: State<AppState>, input: SettingsInput) -> Res<Settings> {
    state.with(|c| db::save_settings(c, &input))
}

// --- Products -------------------------------------------------------------

#[tauri::command]
fn list_products(state: State<AppState>, search: String, include_inactive: bool) -> Res<Vec<Product>> {
    state.with(|c| db::list_products(c, &search, include_inactive))
}

#[tauri::command]
fn find_product(state: State<AppState>, barcode: String) -> Res<Option<Product>> {
    state.with(|c| db::find_by_barcode(c, &barcode))
}

#[tauri::command]
fn save_product(state: State<AppState>, input: ProductInput) -> Res<Product> {
    state.with(|c| db::save_product(c, &input))
}

#[tauri::command]
fn adjust_stock(state: State<AppState>, product_id: String, change: i64, reason: String) -> Res<Product> {
    state.with(|c| db::adjust_stock(c, &product_id, change, &reason))
}

#[tauri::command]
fn delete_product(state: State<AppState>, product_id: String) -> Res<String> {
    state.with(|c| db::delete_product(c, &product_id))
}

#[tauri::command]
fn low_stock(state: State<AppState>, threshold: i64) -> Res<BTreeMap<String, i64>> {
    state.with(|c| db::stock_alerts(c, threshold))
}

// --- Shifts ---------------------------------------------------------------

#[tauri::command]
fn current_shift(state: State<AppState>) -> Res<Option<Shift>> {
    state.with(|c| db::current_shift(c))
}

#[tauri::command]
fn open_shift(state: State<AppState>, cashier: String, opening_cash: i64) -> Res<Shift> {
    state.with(|c| db::open_shift(c, &cashier, opening_cash))
}

#[tauri::command]
fn close_shift(state: State<AppState>, counted_cash: i64, note: String) -> Res<ShiftReport> {
    let report = state.with(|c| db::close_shift(c, counted_cash, &note))?;
    // Every closed shift leaves a backup copy behind, even if sync is never set up.
    let _ = state.backup();
    Ok(report)
}

#[tauri::command]
fn shift_report(state: State<AppState>, shift_id: String) -> Res<ShiftReport> {
    state.with(|c| db::shift_report(c, &shift_id))
}

#[tauri::command]
fn list_shifts(state: State<AppState>, limit: i64) -> Res<Vec<Shift>> {
    state.with(|c| db::list_shifts(c, limit))
}

// --- Sales ----------------------------------------------------------------

#[tauri::command]
fn create_sale(state: State<AppState>, lines: Vec<CartLine>, discount: i64, payment: PaymentInput) -> Res<Sale> {
    state.with(|c| db::create_sale(c, &lines, discount, &payment))
}

#[tauri::command]
fn refund_sale(state: State<AppState>, sale_id: String, lines: Vec<RefundLine>, reason: String) -> Res<Sale> {
    state.with(|c| db::refund_sale(c, &sale_id, &lines, &reason))
}

#[tauri::command]
fn get_sale(state: State<AppState>, id: String) -> Res<Sale> {
    state.with(|c| db::get_sale(c, &id))
}

#[tauri::command]
fn list_sales(state: State<AppState>, shift_id: Option<String>, search: String, limit: i64) -> Res<Vec<SaleSummary>> {
    state.with(|c| db::list_sales(c, shift_id.as_deref(), &search, limit))
}

// --- Sync and backup ------------------------------------------------------

#[tauri::command]
fn sync_status(state: State<AppState>) -> Res<SyncStatus> {
    state.with(|c| db::sync_status(c))
}

#[tauri::command]
async fn sync_now(state: State<'_, AppState>) -> Res<SyncStatus> {
    let shared = state.db.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || sync::sync_once(&shared))
        .await
        .map_err(|e| PosError(format!("Sync failed: {e}")))?;
    outcome?;
    state.with(|c| db::sync_status(c))
}

#[tauri::command]
fn backup_now(state: State<AppState>) -> Res<String> {
    state.backup()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_bt_printer::init())
        .setup(|app| {
            #[cfg(mobile)]
            app.handle().plugin(tauri_plugin_barcode_scanner::init())?;

            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let conn = db::open(&data_dir.join("pos.db"))?;
            let shared = Arc::new(Mutex::new(conn));
            sync::spawn_worker(shared.clone(), Duration::from_secs(20));
            app.manage(AppState { db: shared, data_dir });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            list_products,
            find_product,
            save_product,
            adjust_stock,
            delete_product,
            low_stock,
            current_shift,
            open_shift,
            close_shift,
            shift_report,
            list_shifts,
            create_sale,
            refund_sale,
            get_sale,
            list_sales,
            sync_status,
            sync_now,
            backup_now,
        ])
        .run(tauri::generate_context!())
        .expect("error while running the POS app");
}
