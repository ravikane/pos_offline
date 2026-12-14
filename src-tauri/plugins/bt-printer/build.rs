// Commands are implemented in Kotlin (android/src/main/java/BtPrinterPlugin.kt).
// JS calls `plugin:bt-printer|list_printers`, which Tauri routes to `listPrinters`.
const COMMANDS: &[&str] = &["list_printers", "print"];

fn main() {
    tauri_plugin::Builder::new(COMMANDS)
        .android_path("android")
        .build();
}
