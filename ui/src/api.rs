//! Ponte com o lado nativo via `window.__TAURI__` (`withGlobalTauri: true`).

use aura_core::{segmentation::VoiceSimilarity, srt::LoadedSubtitles, types::Cue};
use serde::Serialize;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = ["window", "__TAURI__", "core"], catch)]
    async fn invoke(cmd: &str, args: JsValue) -> Result<JsValue, JsValue>;
}

#[derive(Serialize)]
struct PathArgs<'a> {
    path: &'a str,
}

/// URL do servidor HTTP local do app (com Range) para o arquivo.
pub async fn media_url(path: &str) -> Result<String, String> {
    let args = serde_wasm_bindgen::to_value(&PathArgs { path }).map_err(|e| e.to_string())?;
    let result = invoke("media_url", args).await.map_err(|e| format!("{e:?}"))?;
    result
        .as_string()
        .ok_or_else(|| "resposta inesperada de media_url".into())
}

/// Lê e normaliza um SRT no lado nativo.
pub async fn load_subtitles(path: &str) -> Result<LoadedSubtitles, String> {
    let args = serde_wasm_bindgen::to_value(&PathArgs { path }).map_err(|e| e.to_string())?;
    let result = invoke("load_subtitles", args)
        .await
        .map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))?;
    serde_wasm_bindgen::from_value(result).map_err(|e| e.to_string())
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
    let args = serde_wasm_bindgen::to_value(&AnalyzeArgs {
        video_path,
        cues,
        offset_ms,
    })
    .map_err(|e| e.to_string())?;
    let result = invoke("analyze_voices", args)
        .await
        .map_err(|e| e.as_string().unwrap_or_else(|| format!("{e:?}")))?;
    serde_wasm_bindgen::from_value(result).map_err(|e| e.to_string())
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
    let args = OpenArgs {
        options: OpenOptions {
            multiple: false,
            directory: false,
            filters: [Filter { name, extensions }],
        },
    };
    let args = serde_wasm_bindgen::to_value(&args).map_err(|e| e.to_string())?;
    let result = invoke("plugin:dialog|open", args)
        .await
        .map_err(|e| format!("{e:?}"))?;
    Ok(result.as_string())
}
