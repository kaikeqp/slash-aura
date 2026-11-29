//! Comando de análise de vozes com cache em disco: a análise leva ~20 s por 10 min de vídeo,
//! então o resultado é guardado por (arquivo de vídeo, legenda, offset).

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use analysis::{VoiceAnalyzer, VoiceModels, load_audio};
use aura_core::{segmentation::VoiceSimilarity, types::Cue};
use tauri::Manager;

/// Mude quando o algoritmo mudar, para invalidar caches antigos.
const ANALYSIS_VERSION: u32 = 2;

/// Semelhança de voz entre falas consecutivas da legenda EN (roda fora da thread da UI).
#[tauri::command]
pub async fn analyze_voices(
    app: tauri::AppHandle,
    video_path: String,
    cues: Vec<Cue>,
    offset_ms: i64,
) -> Result<VoiceSimilarity, String> {
    let models = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("models");
    let cache = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("voices");
    tauri::async_runtime::spawn_blocking(move || {
        analyze_cached(&models, &cache, &video_path, &cues, offset_ms)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn analyze_cached(
    models: &Path,
    cache_dir: &Path,
    video_path: &str,
    cues: &[Cue],
    offset_ms: i64,
) -> Result<VoiceSimilarity, String> {
    let cache_file = cache_file(cache_dir, video_path, cues, offset_ms)?;
    if let Ok(bytes) = std::fs::read(&cache_file)
        && let Ok(voices) = serde_json::from_slice(&bytes)
    {
        return Ok(voices);
    }
    let analyzer = VoiceAnalyzer::new(&VoiceModels::in_dir(models)).map_err(|e| e.to_string())?;
    let audio = load_audio(Path::new(video_path)).map_err(|e| e.to_string())?;
    let voices = analyzer.similarity(&audio, cues, offset_ms);
    // Falha ao gravar o cache não impede o uso do resultado.
    let _ = std::fs::create_dir_all(cache_dir)
        .and_then(|()| std::fs::write(&cache_file, serde_json::to_vec(&voices).unwrap_or_default()));
    Ok(voices)
}

fn cache_file(cache_dir: &Path, video_path: &str, cues: &[Cue], offset_ms: i64) -> Result<PathBuf, String> {
    let meta = std::fs::metadata(video_path).map_err(|e| format!("vídeo inacessível: {e}"))?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .unwrap_or_default();
    let mut hasher = DefaultHasher::new();
    (
        ANALYSIS_VERSION,
        video_path,
        meta.len(),
        modified.as_nanos(),
        offset_ms,
    )
        .hash(&mut hasher);
    serde_json::to_string(cues).unwrap_or_default().hash(&mut hasher);
    Ok(cache_dir.join(format!("{:016x}.json", hasher.finish())))
}
