// Sem console extra no Windows em builds de release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod library;
mod voices;

use std::sync::Mutex;

use media_server::MediaServer;
use store::Store;
use tauri::Manager;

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
        ])
        .run(tauri::generate_context!())
        .expect("erro ao iniciar o Slash Aura");
}
