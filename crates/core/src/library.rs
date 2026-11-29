//! Tipos da biblioteca trocados entre o lado nativo (SQLite) e a UI.

use serde::{Deserialize, Serialize};

use crate::{
    player::HelpLevel,
    segmentation::{PauseFrequency, Strategy},
    srt::LoadedSubtitles,
};

/// Linha da biblioteca.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoSummary {
    pub id: String,
    pub title: String,
    pub path: String,
    /// O arquivo ainda está no caminho registrado.
    pub file_found: bool,
    pub duration_ms: Option<u64>,
    pub position_ms: u64,
    pub attempts: u32,
    pub understood: u32,
    /// Segundos desde 1970.
    pub last_opened_at: Option<i64>,
    /// URL da miniatura servida pelo servidor de mídia local, quando já existe.
    pub thumbnail_url: Option<String>,
}

/// Preferências de estudo guardadas por vídeo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudySettings {
    pub frequency: PauseFrequency,
    pub strategy: Strategy,
    pub use_voices: bool,
}

impl Default for StudySettings {
    fn default() -> Self {
        Self {
            frequency: PauseFrequency::More,
            strategy: Strategy::Scored,
            use_voices: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Progress {
    /// Onde o usuário estava; a retomada volta ao início do trecho que contém este ponto.
    pub position_ms: u64,
    pub settings: StudySettings,
}

/// Resposta registrada ao fim de um trecho. O trecho é identificado pelo intervalo de tempo,
/// que continua válido mesmo se as pausas mudarem depois.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttemptRecord {
    pub segment_start_ms: u64,
    pub segment_end_ms: u64,
    pub help_reached: HelpLevel,
    pub replays: u32,
    pub understood: bool,
}

/// Tudo o que o player precisa para abrir um vídeo da biblioteca.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenedVideo {
    pub id: String,
    pub title: String,
    pub path: String,
    pub media_url: String,
    pub en: LoadedSubtitles,
    pub pt: Option<LoadedSubtitles>,
    pub en_offset_ms: i64,
    pub pt_offset_ms: i64,
    pub progress: Progress,
}
