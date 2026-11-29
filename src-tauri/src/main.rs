// Sem console extra no Windows em builds de release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod voices;

use aura_core::srt::{self, LoadedSubtitles};
use media_server::MediaServer;
use tauri::Manager;

/// URL HTTP local (com Range) para tocar um arquivo de vídeo na webview.
#[tauri::command]
fn media_url(path: String, server: tauri::State<'_, MediaServer>) -> String {
    server.register(path)
}

/// Lê um SRT do disco, detecta a codificação e devolve os cues normalizados.
#[tauri::command]
fn load_subtitles(path: String) -> Result<LoadedSubtitles, String> {
    let bytes = std::fs::read(&path).map_err(|e| format!("não consegui ler {path}: {e}"))?;
    srt::load(&bytes).map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let server = tauri::async_runtime::block_on(MediaServer::start())?;
            app.manage(server);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            media_url,
            load_subtitles,
            voices::analyze_voices
        ])
        .run(tauri::generate_context!())
        .expect("erro ao iniciar o Slash Aura");
}
