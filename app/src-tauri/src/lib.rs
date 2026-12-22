//! Forge on a phone: a page that shows what the engine of a paired computer answers.

use serde_json::{Value, json};
use tauri::Manager;
use tauri_plugin_opener::OpenerExt;

/// One request, for this computer or a paired one.
#[tauri::command]
async fn forge(computer: Option<String>, op: String, args: Value) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if op == "device" {
            return Ok(json!({"phone": cfg!(mobile)}));
        }
        forge::api::from_window(computer.as_deref(), &op, &args).map_err(|e| format!("{e:#}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Web pages only: a link must never open a program.
#[tauri::command]
fn open_page(app: tauri::AppHandle, url: String) -> Result<(), String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("that isn't a web page".into());
    }
    // An iPhone pauses Forge once another app covers it, and pages from the computer come through Forge.
    let with = (cfg!(target_os = "ios") && url.starts_with("http://localhost:")).then_some("inAppBrowser");
    app.opener().open_url(url, with).map_err(|e| e.to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default();
    #[cfg(mobile)]
    let builder = builder.plugin(tauri_plugin_barcode_scanner::init());
    builder
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![forge, open_page])
        .setup(|app| {
            let folder = app.path().app_data_dir()?;
            // SAFETY: nothing else runs yet that could read the environment at the same time.
            unsafe { std::env::set_var("FORGE_HOME", folder) };
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Forge couldn't open its window");
}
