// Sem console extra no Windows em builds de release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod library;
mod voices;

use std::sync::Mutex;

use media_server::MediaServer;
use store::Store;
use tauri::Manager;

/// Recebe `panic`s da UI (WASM): imprime e grava em `<dados do app>/ui-errors.log`.
#[tauri::command]
fn report_panic(app: tauri::AppHandle, message: String) {
    eprintln!("[panic na UI] {message}");
    if let Ok(dir) = app.path().app_data_dir() {
        use std::io::Write;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("ui-errors.log"))
        {
            let _ = writeln!(file, "{stamp} {message}");
        }
    }
}

fn main() {
    if let Some(code) = voices::run_as_child() {
        std::process::exit(code);
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let server = tauri::async_runtime::block_on(MediaServer::start())?;
            app.manage(server);
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let store = Store::open(&data_dir.join("library.db"))?;
            app.manage::<library::Library>(Mutex::new(store));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            library::import_video,
            library::list_videos,
            library::open_video,
            library::save_progress,
            library::record_attempt,
            library::set_completed,
            library::delete_video,
            library::relink_video,
            voices::analyze_voices,
            report_panic,
        ])
        .run(tauri::generate_context!())
        .expect("erro ao iniciar o Slash Aura");
}
