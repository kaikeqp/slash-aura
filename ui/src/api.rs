//! Ponte com o lado nativo via `window.__TAURI__` (`withGlobalTauri: true`).

use aura_core::{
    library::{AttemptRecord, ImportKind, OpenedVideo, StudySettings, VideoSummary},
    segmentation::VoiceSimilarity,
    types::Cue,
};
use serde::{Serialize, de::DeserializeOwned};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], catch)]
    async fn invoke(cmd: &str, args: JsValue) -> Result<JsValue, JsValue>;

    /// Chamada síncrona, sem esperar resposta: usada no `panic`, quando o WASM está para morrer.
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], js_name = invoke)]
    fn invoke_detached(cmd: &str, args: JsValue) -> js_sys::Promise;
}

#[derive(Serialize)]
struct PanicArgs<'a> {
    message: &'a str,
}

/// Manda a mensagem de um `panic` da UI para o lado nativo (que grava em log). Depois de um
/// `panic` o WASM fica inutilizável, então isso é a única pista do que aconteceu.
pub fn report_panic(message: &str) {
    if let Ok(args) = serde_wasm_bindgen::to_value(&PanicArgs { message }) {
        let _ = invoke_detached("report_panic", args);
    }
}

/// Chama um comando Tauri. Os nomes dos argumentos chegam ao Rust em snake_case a partir do
/// camelCase do JS, por isso os structs de argumentos usam `rename_all = "camelCase"`.
async fn call<T: DeserializeOwned>(cmd: &str, args: &impl Serialize) -> Result<T, String> {
    let args = serde_wasm_bindgen::to_value(args).map_err(|e| e.to_string())?;
    let result = invoke(cmd, args)
        .await
        .map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))?;
    serde_wasm_bindgen::from_value(result).map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct NoArgs {}

#[derive(Serialize)]
struct IdArgs<'a> {
    id: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportArgs<'a> {
    video_path: &'a str,
    en_path: &'a str,
    pt_path: Option<&'a str>,
    title: Option<&'a str>,
    kind: &'a ImportKind,
}

/// Importa vídeo (por caminho) e legendas; devolve o id do vídeo.
pub async fn import_video(
    video_path: &str,
    en_path: &str,
    pt_path: Option<&str>,
    title: Option<&str>,
    kind: &ImportKind,
) -> Result<String, String> {
    call(
        "import_video",
        &ImportArgs {
            video_path,
            en_path,
            pt_path,
            title,
            kind,
        },
    )
    .await
}

pub async fn list_videos() -> Result<Vec<VideoSummary>, String> {
    call("list_videos", &NoArgs {}).await
}

pub async fn open_video(id: &str) -> Result<OpenedVideo, String> {
    call("open_video", &IdArgs { id }).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressArgs<'a> {
    id: &'a str,
    position_ms: u64,
    duration_ms: Option<u64>,
    settings: StudySettings,
}

pub async fn save_progress(
    id: &str,
    position_ms: u64,
    duration_ms: Option<u64>,
    settings: StudySettings,
) -> Result<(), String> {
    call(
        "save_progress",
        &ProgressArgs {
            id,
            position_ms,
            duration_ms,
            settings,
        },
    )
    .await
}

#[derive(Serialize)]
struct AttemptArgs<'a> {
    id: &'a str,
    attempt: AttemptRecord,
}

pub async fn record_attempt(id: &str, attempt: AttemptRecord) -> Result<(), String> {
    call("record_attempt", &AttemptArgs { id, attempt }).await
}

#[derive(Serialize)]
struct CompletedArgs<'a> {
    id: &'a str,
    completed: bool,
}

/// Marca (ou desmarca) como visto até o fim.
pub async fn set_completed(id: &str, completed: bool) -> Result<(), String> {
    call("set_completed", &CompletedArgs { id, completed }).await
}

pub async fn delete_video(id: &str) -> Result<(), String> {
    call("delete_video", &IdArgs { id }).await
}

#[derive(Serialize)]
struct RelinkArgs<'a> {
    id: &'a str,
    path: &'a str,
    force: bool,
}

/// `Err("DIFFERENT_FILE")` quando o novo arquivo não parece o mesmo vídeo e `force` é falso.
pub async fn relink_video(id: &str, path: &str, force: bool) -> Result<(), String> {
    call("relink_video", &RelinkArgs { id, path, force }).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AnalyzeArgs<'a> {
    video_path: &'a str,
    cues: &'a [Cue],
    offset_ms: i64,
}

/// Semelhança de voz entre falas da legenda EN (lento na primeira vez; depois vem do cache).
pub async fn analyze_voices(
    video_path: &str,
    cues: &[Cue],
    offset_ms: i64,
) -> Result<VoiceSimilarity, String> {
    call(
        "analyze_voices",
        &AnalyzeArgs {
            video_path,
            cues,
            offset_ms,
        },
    )
    .await
}

#[derive(Serialize)]
struct OpenArgs<'a> {
    options: OpenOptions<'a>,
}

#[derive(Serialize)]
struct OpenOptions<'a> {
    multiple: bool,
    directory: bool,
    filters: [Filter<'a>; 1],
}

#[derive(Serialize)]
struct Filter<'a> {
    name: &'a str,
    extensions: &'a [&'a str],
}

/// Abre o diálogo nativo de arquivo filtrando por extensão. `None` se o usuário cancelar.
pub async fn pick_file(name: &str, extensions: &[&str]) -> Result<Option<String>, String> {
    let options = OpenOptions {
        multiple: false,
        directory: false,
        filters: [Filter { name, extensions }],
    };
    call::<Option<String>>("plugin:dialog|open", &OpenArgs { options }).await
}

pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "m4v", "mkv", "webm"];
