//! Análise de áudio para a segmentação: semelhança de voz entre falas consecutivas.
//!
//! Para cada fala da legenda inglesa: recorta a janela de áudio, remove música/ruído (GTCRN),
//! extrai a "impressão de voz" (WeSpeaker CAM++) e compara com a fala anterior. Sem a limpeza,
//! a trilha sonora domina e todas as falas parecem da mesma pessoa (ver docs/experimentos).

use std::{
    fmt,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use aura_core::{segmentation::VoiceSimilarity, types::Cue};
use sherpa_onnx::{
    OfflineSpeechDenoiser, OfflineSpeechDenoiserConfig, OfflineSpeechDenoiserGtcrnModelConfig,
    OfflineSpeechDenoiserModelConfig, SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig,
};

pub const SAMPLE_RATE: usize = 16_000;
pub const EMBEDDING_MODEL: &str = "wespeaker_en_voxceleb_CAM++.onnx";
pub const DENOISER_MODEL: &str = "gtcrn_simple.onnx";

/// Áudio extra em volta da fala para o removedor de ruído ter contexto.
const DENOISE_PAD_MS: u64 = 500;
/// Pontas da fala descartadas: o tempo da legenda costuma vazar para a fala vizinha.
const TRIM_MS: u64 = 100;
/// Abaixo disso a impressão de voz não é confiável.
const MIN_VOICE_MS: u64 = 500;

#[derive(Debug)]
pub enum AnalysisError {
    MissingModels(Vec<PathBuf>),
    ModelLoad(&'static str),
    Ffmpeg(String),
}

impl fmt::Display for AnalysisError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingModels(paths) => {
                let list: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                write!(
                    f,
                    "modelos de voz ausentes: {} (rode scripts/baixar-modelos.sh)",
                    list.join(", ")
                )
            }
            Self::ModelLoad(which) => write!(f, "não consegui carregar o modelo de {which}"),
            Self::Ffmpeg(detail) => write!(f, "falha ao extrair o áudio com ffmpeg: {detail}"),
        }
    }
}

impl std::error::Error for AnalysisError {}

/// Caminhos dos modelos ONNX, normalmente em `<dados do app>/models/`.
pub struct VoiceModels {
    pub embedding: PathBuf,
    pub denoiser: PathBuf,
}

impl VoiceModels {
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            embedding: dir.join(EMBEDDING_MODEL),
            denoiser: dir.join(DENOISER_MODEL),
        }
    }

    fn check(&self) -> Result<(), AnalysisError> {
        let missing: Vec<PathBuf> = [&self.embedding, &self.denoiser]
            .into_iter()
            .filter(|p| !p.is_file())
            .cloned()
            .collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(AnalysisError::MissingModels(missing))
        }
    }
}

/// Miniatura JPEG (480 px de largura) de um quadro do vídeo. Tenta um quadro aos 60 s, que
/// costuma já mostrar a cena; em vídeos curtos cai para o primeiro segundo.
pub fn extract_thumbnail(video: &Path, output: &Path) -> Result<(), AnalysisError> {
    for at in ["60", "1"] {
        let status = Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-y", "-ss", at, "-i"])
            .arg(video)
            .args(["-frames:v", "1", "-vf", "scale=480:-2", "-q:v", "4"])
            .arg(output)
            .stderr(Stdio::null())
            .status()
            .map_err(|e| AnalysisError::Ffmpeg(format!("ffmpeg não encontrado ou não executou ({e})")))?;
        if status.success() && output.metadata().is_ok_and(|m| m.len() > 0) {
            return Ok(());
        }
    }
    Err(AnalysisError::Ffmpeg(
        "não consegui extrair um quadro do vídeo".into(),
    ))
}

/// Áudio do vídeo em mono 16 kHz (f32), decodificado pelo ffmpeg do sistema.
pub fn load_audio(video: &Path) -> Result<Vec<f32>, AnalysisError> {
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(video)
        .args(["-vn", "-ac", "1", "-ar", "16000", "-f", "f32le", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| AnalysisError::Ffmpeg(format!("ffmpeg não encontrado ou não executou ({e})")))?;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut bytes)
        .map_err(|e| AnalysisError::Ffmpeg(e.to_string()))?;
    let output = child
        .wait_with_output()
        .map_err(|e| AnalysisError::Ffmpeg(e.to_string()))?;
    if !output.status.success() && bytes.is_empty() {
        return Err(AnalysisError::Ffmpeg(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect())
}

pub struct VoiceAnalyzer {
    extractor: SpeakerEmbeddingExtractor,
    denoiser: OfflineSpeechDenoiser,
}

impl VoiceAnalyzer {
    pub fn new(models: &VoiceModels) -> Result<Self, AnalysisError> {
        models.check()?;
        let extractor = SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig {
            model: Some(models.embedding.display().to_string()),
            num_threads: 2,
            ..Default::default()
        })
        .ok_or(AnalysisError::ModelLoad("impressão de voz"))?;
        let denoiser = OfflineSpeechDenoiser::create(&OfflineSpeechDenoiserConfig {
            model: OfflineSpeechDenoiserModelConfig {
                gtcrn: OfflineSpeechDenoiserGtcrnModelConfig {
                    model: Some(models.denoiser.display().to_string()),
                },
                num_threads: 2,
                ..Default::default()
            },
        })
        .ok_or(AnalysisError::ModelLoad("remoção de ruído"))?;
        Ok(Self { extractor, denoiser })
    }

    /// Semelhança de voz de cada fala com a última fala anterior que teve voz utilizável.
    /// Falas curtas demais ficam de fora (sem entrada no mapa).
    pub fn similarity(&self, audio: &[f32], cues: &[Cue], offset_ms: i64) -> VoiceSimilarity {
        let mut result = VoiceSimilarity::default();
        let mut previous: Option<Vec<f32>> = None;
        for cue in cues.iter().filter(|c| !c.non_speech) {
            let start = cue.start_ms.saturating_add_signed(offset_ms) + TRIM_MS;
            let end = cue
                .end_ms
                .saturating_add_signed(offset_ms)
                .saturating_sub(TRIM_MS);
            if end < start + MIN_VOICE_MS {
                continue;
            }
            let Some(embedding) = self.embed(audio, start, end) else {
                continue;
            };
            if let Some(prev) = &previous {
                result.0.insert(cue.seq, cosine(prev, &embedding));
            }
            previous = Some(embedding);
        }
        result
    }

    fn embed(&self, audio: &[f32], start_ms: u64, end_ms: u64) -> Option<Vec<f32>> {
        let sample = |ms: u64| (ms as usize * SAMPLE_RATE / 1000).min(audio.len());
        // A legenda pode passar do fim do áudio (arquivo errado, vídeo cortado): a fala precisa
        // existir de fato no áudio. O sherpa-onnx (C++) trava com entrada vazia.
        if sample(end_ms) < sample(start_ms) + sample_count(MIN_VOICE_MS) {
            return None;
        }
        let window_start = sample(start_ms.saturating_sub(DENOISE_PAD_MS));
        let window = &audio[window_start..sample(end_ms + DENOISE_PAD_MS)];
        let clean = self.denoiser.run(window, SAMPLE_RATE as i32).samples;
        let from = (sample(start_ms) - window_start).min(clean.len());
        let to = (sample(end_ms) - window_start).min(clean.len());
        if to < from + sample_count(MIN_VOICE_MS) {
            return None;
        }
        let stream = self.extractor.create_stream()?;
        stream.accept_waveform(SAMPLE_RATE as i32, &clean[from..to]);
        stream.input_finished();
        if !self.extractor.is_ready(&stream) {
            return None;
        }
        self.extractor.compute(&stream)
    }
}

fn sample_count(ms: u64) -> usize {
    ms as usize * SAMPLE_RATE / 1000
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    dot / (norm(a) * norm(b)).max(f32::EPSILON)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosseno_basico() {
        assert!((cosine(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(cosine(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
    }

    /// Roda só onde os modelos foram baixados (scripts/baixar-modelos.sh).
    fn installed_models() -> Option<VoiceModels> {
        let dir = std::env::var_os("HOME")
            .map(PathBuf::from)?
            .join(".local/share/dev.kaike.slashaura/models");
        let models = VoiceModels::in_dir(&dir);
        models.check().is_ok().then_some(models)
    }

    #[test]
    fn legenda_alem_do_fim_do_audio_nao_derruba_a_analise() {
        let Some(models) = installed_models() else {
            eprintln!("modelos ausentes: teste ignorado");
            return;
        };
        let analyzer = VoiceAnalyzer::new(&models).unwrap();
        // 3 s de "áudio" e falas até 20 s: as de depois do fim precisam ser ignoradas.
        let audio: Vec<f32> = (0..3 * SAMPLE_RATE)
            .map(|i| (i as f32 * 0.05).sin() * 0.3)
            .collect();
        let cue = |seq: u32, start_ms: u64, end_ms: u64| Cue {
            seq,
            start_ms,
            end_ms,
            text: "Hello.".into(),
            non_speech: false,
        };
        let cues = [
            cue(1, 0, 1_200),
            cue(2, 1_300, 2_900),
            cue(3, 2_950, 3_400),
            cue(4, 5_000, 8_000),
            cue(5, 15_000, 20_000),
        ];
        let voices = analyzer.similarity(&audio, &cues, 0);
        assert!(
            voices.0.keys().all(|&seq| seq <= 2),
            "só as falas dentro do áudio: {:?}",
            voices.0
        );
    }

    #[test]
    fn modelos_ausentes_sao_listados() {
        let models = VoiceModels::in_dir(Path::new("/caminho/que/nao/existe"));
        match VoiceAnalyzer::new(&models) {
            Err(AnalysisError::MissingModels(paths)) => assert_eq!(paths.len(), 2),
            Err(other) => panic!("erro inesperado: {other}"),
            Ok(_) => panic!("deveria falhar sem modelos"),
        }
    }
}
