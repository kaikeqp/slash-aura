//! Comandos da biblioteca: importar, listar, abrir, salvar progresso e respostas, remover, reapontar.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::Mutex,
};

use aura_core::{
    library::{AttemptRecord, ImportKind, OpenedVideo, StudySettings, VideoSummary},
    srt::{self, LoadedSubtitles},
};
use media_server::MediaServer;
use store::{NewVideo, Store, StoredTrack, TrackInput, fingerprint};
use tauri::{AppHandle, Manager, State};

pub type Library = Mutex<Store>;

fn lock(library: &Library) -> Result<std::sync::MutexGuard<'_, Store>, String> {
    library
        .lock()
        .map_err(|_| "biblioteca indisponível (erro anterior)".to_string())
}

fn read_subtitles(path: &str, lang: &str) -> Result<(String, Vec<u8>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("não consegui ler a legenda {lang}: {e}"))?;
    // Valida antes de gravar: um SRT ilegível não entra na biblioteca.
    srt::load(&bytes).map_err(|e| format!("legenda {lang}: {e}"))?;
    let name = Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned());
    Ok((name, bytes))
}

/// Miniaturas ficam em `<dados do app>/thumbnails/<id>.jpg`.
fn thumbnail_path(app: &AppHandle, id: &str) -> Option<PathBuf> {
    let dir = app.path().app_data_dir().ok()?.join("thumbnails");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join(format!("{id}.jpg")))
}

/// Gera a miniatura em segundo plano (uma tentativa por vídeo por sessão); aparece no próximo
/// carregamento da biblioteca.
fn spawn_thumbnail(app: &AppHandle, id: &str, video_path: &str) {
    static REQUESTED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    let Ok(mut requested) = REQUESTED.lock() else {
        return;
    };
    if !requested.get_or_insert_with(HashSet::new).insert(id.to_owned()) {
        return;
    }
    let (Some(output), video) = (thumbnail_path(app, id), PathBuf::from(video_path)) else {
        return;
    };
    std::thread::spawn(move || {
        let _ = analysis::extract_thumbnail(&video, &output);
    });
}

#[tauri::command]
pub fn import_video(
    app: AppHandle,
    library: State<'_, Library>,
    video_path: String,
    en_path: String,
    pt_path: Option<String>,
    title: Option<String>,
    kind: ImportKind,
) -> Result<String, String> {
    let fingerprint =
        fingerprint(Path::new(&video_path)).map_err(|e| format!("não consegui ler o vídeo: {e}"))?;
    let (en_name, en_bytes) = read_subtitles(&en_path, "EN")?;
    let pt = pt_path.as_deref().map(|p| read_subtitles(p, "PT")).transpose()?;
    let title = title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| match &kind {
            ImportKind::Episode { episode, .. } => format!("Episódio {episode}"),
            _ => Path::new(&video_path)
                .file_stem()
                .map_or_else(|| video_path.clone(), |s| s.to_string_lossy().into_owned()),
        });
    if let ImportKind::Episode {
        series: aura_core::library::SeriesChoice::New(name),
        ..
    } = &kind
        && name.trim().is_empty()
    {
        return Err("informe o nome da série".into());
    }
    let id = lock(&library)?
        .insert_video(&NewVideo {
            title: title.trim(),
            kind: &kind,
            path: &video_path,
            fingerprint: &fingerprint,
            en: TrackInput {
                original_name: &en_name,
                bytes: &en_bytes,
            },
            pt: pt.as_ref().map(|(name, bytes)| TrackInput {
                original_name: name,
                bytes,
            }),
        })
        .map_err(|e| e.to_string())?;
    // A miniatura é um enfeite: falhar aqui não impede a importação.
    if let Some(output) = thumbnail_path(&app, &id) {
        let _ = analysis::extract_thumbnail(Path::new(&video_path), &output);
    }
    Ok(id)
}

#[tauri::command]
pub fn list_videos(
    app: AppHandle,
    library: State<'_, Library>,
    server: State<'_, MediaServer>,
) -> Result<Vec<VideoSummary>, String> {
    let mut videos = lock(&library)?.list_videos().map_err(|e| e.to_string())?;
    for video in &mut videos {
        match thumbnail_path(&app, &video.id) {
            Some(thumb) if thumb.is_file() => video.thumbnail_url = Some(server.register(&thumb)),
            _ if video.file_found => spawn_thumbnail(&app, &video.id, &video.path),
            _ => {}
        }
    }
    Ok(videos)
}

fn parse_track(track: &StoredTrack) -> Result<LoadedSubtitles, String> {
    srt::load(&track.bytes).map_err(|e| format!("{}: {e}", track.original_name))
}

#[tauri::command]
pub fn open_video(
    library: State<'_, Library>,
    server: State<'_, MediaServer>,
    id: String,
) -> Result<OpenedVideo, String> {
    let store = lock(&library)?;
    let video = store.get_video(&id).map_err(|e| e.to_string())?;
    if !Path::new(&video.path).is_file() {
        return Err(format!(
            "arquivo não encontrado: {} (use \"Reapontar\" na biblioteca)",
            video.path
        ));
    }
    store.touch_opened(&id).map_err(|e| e.to_string())?;
    let (prev_episode, next_episode) = store.episode_neighbors(&id).map_err(|e| e.to_string())?;
    Ok(OpenedVideo {
        media_url: server.register(&video.path),
        en: parse_track(&video.en)?,
        pt: video.pt.as_ref().map(parse_track).transpose()?,
        en_offset_ms: video.en.offset_ms,
        pt_offset_ms: video.pt.as_ref().map_or(0, |t| t.offset_ms),
        id: video.id,
        title: video.title,
        path: video.path,
        progress: video.progress,
        prev_episode,
        next_episode,
    })
}

#[tauri::command]
pub fn save_progress(
    library: State<'_, Library>,
    id: String,
    position_ms: u64,
    duration_ms: Option<u64>,
    settings: StudySettings,
) -> Result<(), String> {
    lock(&library)?
        .save_progress(&id, position_ms, duration_ms, &settings)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn record_attempt(library: State<'_, Library>, id: String, attempt: AttemptRecord) -> Result<(), String> {
    lock(&library)?
        .record_attempt(&id, &attempt)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_completed(library: State<'_, Library>, id: String, completed: bool) -> Result<(), String> {
    lock(&library)?
        .set_completed(&id, completed)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn delete_video(app: AppHandle, library: State<'_, Library>, id: String) -> Result<(), String> {
    lock(&library)?.delete_video(&id).map_err(|e| e.to_string())?;
    if let Some(thumb) = thumbnail_path(&app, &id) {
        let _ = std::fs::remove_file(thumb);
    }
    Ok(())
}

/// Aponta o vídeo para um novo caminho. Se o arquivo não parece o mesmo (impressão diferente),
/// recusa, a menos que `force` seja verdadeiro.
#[tauri::command]
pub fn relink_video(
    library: State<'_, Library>,
    id: String,
    path: String,
    force: bool,
) -> Result<(), String> {
    let new = fingerprint(Path::new(&path)).map_err(|e| format!("não consegui ler o vídeo: {e}"))?;
    let store = lock(&library)?;
    let current = store.get_video(&id).map_err(|e| e.to_string())?;
    if current.fingerprint != new.hash && !force {
        return Err("DIFFERENT_FILE".into());
    }
    store.relink_video(&id, &path, &new).map_err(|e| e.to_string())
}
