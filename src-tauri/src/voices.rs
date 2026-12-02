//! Comando de análise de vozes com cache em disco: a análise leva ~10 s por 10 min de vídeo,
//! então o resultado é guardado por (arquivo de vídeo, legenda, offset).
//!
//! A análise usa código nativo em C++ (sherpa-onnx). Para que uma falha ali nunca derrube o app,
//! ela roda num processo filho: o próprio executável chamado com `--analyze-voices <pedido.json>`.

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use analysis::{VoiceAnalyzer, VoiceModels, load_audio};
use aura_core::{segmentation::VoiceSimilarity, types::Cue};
use serde::{Deserialize, Serialize};
use tauri::Manager;

/// Argumento que faz o executável rodar só a análise (processo filho).
const CHILD_FLAG: &str = "--analyze-voices";

/// Pedido de análise passado ao processo filho por arquivo (a lista de falas pode ser grande).
#[derive(Serialize, Deserialize)]
struct Request {
    models_dir: PathBuf,
    video_path: String,
    cues: Vec<Cue>,
    offset_ms: i64,
}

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
    // Modelos baixados para a pasta de dados (desenvolvimento) ou os que vêm no instalador.
    let downloaded = app.path().app_data_dir().map_err(|e| e.to_string())?.join("models");
    let models = match app.path().resource_dir() {
        Ok(resources) if !downloaded.is_dir() => resources.join("models"),
        _ => downloaded,
    };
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
    let cached = || {
        let bytes = std::fs::read(&cache_file).ok()?;
        serde_json::from_slice::<VoiceSimilarity>(&bytes).ok()
    };
    if let Some(voices) = cached() {
        return Ok(voices);
    }
    // Uma análise por vez: abrir e fechar o player várias vezes não pode empilhar processos
    // (cada um usa todos os núcleos e o áudio inteiro em memória), e o arquivo do pedido é um
    // só. Quem esperou pela mesma análise acha o resultado no cache.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(voices) = cached() {
        return Ok(voices);
    }
    let request = Request {
        models_dir: models.to_path_buf(),
        video_path: video_path.to_owned(),
        cues: cues.to_vec(),
        offset_ms,
    };
    let voices = run_child(cache_dir, &request)?;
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

/// Roda a análise num processo filho e lê o resultado (JSON) da saída padrão.
fn run_child(work_dir: &Path, request: &Request) -> Result<VoiceSimilarity, String> {
    std::fs::create_dir_all(work_dir).map_err(|e| e.to_string())?;
    let request_file = work_dir.join(format!("pedido-{}.json", std::process::id()));
    std::fs::write(
        &request_file,
        serde_json::to_vec(request).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let output = analysis::background_command(exe)
        .arg(CHILD_FLAG)
        .arg(&request_file)
        .output();
    let _ = std::fs::remove_file(&request_file);
    let output = output.map_err(|e| format!("não consegui iniciar a análise: {e}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(format!("a análise falhou ({}): {}", output.status, detail.trim()));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| format!("resposta inválida da análise: {e}"))
}

/// Se o executável foi chamado como processo de análise, roda e devolve o código de saída.
/// Chamado no início do `main`, antes de abrir qualquer janela.
pub fn run_as_child() -> Option<i32> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(CHILD_FLAG) {
        return None;
    }
    let result = args
        .next()
        .ok_or_else(|| "faltou o arquivo do pedido".to_string())
        .and_then(|file| {
            let request: Request = serde_json::from_slice(&std::fs::read(file).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            let analyzer =
                VoiceAnalyzer::new(&VoiceModels::in_dir(&request.models_dir)).map_err(|e| e.to_string())?;
            let audio = load_audio(Path::new(&request.video_path)).map_err(|e| e.to_string())?;
            Ok(analyzer.similarity(&audio, &request.cues, request.offset_ms))
        });
    Some(match result {
        Ok(voices) => {
            println!("{}", serde_json::to_string(&voices).unwrap_or_default());
            0
        }
        Err(e) => {
            eprintln!("{e}");
            2
        }
    })
}
