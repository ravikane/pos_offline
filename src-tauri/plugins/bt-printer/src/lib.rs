//! Bluetooth receipt printing for the Android build of Offline POS.
//!
//! All the work happens in Kotlin (`android/`). On desktop the plugin is an
//! empty shell, because desktop printing uses the normal print dialog.

use tauri::{
    plugin::{Builder, TauriPlugin},
    Runtime,
};

#[cfg(target_os = "android")]
struct BtPrinter<R: Runtime>(#[allow(dead_code)] tauri::plugin::PluginHandle<R>);

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("bt-printer")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                use tauri::Manager;
                let handle = _api.register_android_plugin("com.nainglinn.btprinter", "BtPrinterPlugin")?;
                _app.manage(BtPrinter(handle));
            }
            Ok(())
        })
        .build()
}
