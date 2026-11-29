//! Tipos da biblioteca trocados entre o lado nativo (SQLite) e a UI.

use serde::{Deserialize, Serialize};

use crate::{
    player::HelpLevel,
    segmentation::{PauseFrequency, Strategy},
    srt::LoadedSubtitles,
};

/// Categoria na biblioteca. Músicas ainda não são suportadas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MediaKind {
    Episode,
    Movie,
    Video,
}

/// Onde um episódio se encaixa na série.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeInfo {
    pub series_id: String,
    pub series_title: String,
    pub season: u32,
    pub episode: u32,
}

/// Série de um episódio importado: uma já existente ou uma nova, pelo nome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeriesChoice {
    Existing(String),
    New(String),
}

/// Como classificar um vídeo na importação.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImportKind {
    Episode {
        series: SeriesChoice,
        season: u32,
        episode: u32,
    },
    Movie,
    Video,
}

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
    pub kind: MediaKind,
    /// Só para episódios.
    pub episode: Option<EpisodeInfo>,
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

/// Reconhece série, temporada e episódio no nome do arquivo: `Show.Name.S01E02.mkv`,
/// `show_name_s1e2`, `Show Name 1x02`. Devolve `(nome da série, temporada, episódio)`.
pub fn parse_episode_name(file_stem: &str) -> Option<(String, u32, u32)> {
    let lower = file_stem.to_lowercase();
    let bytes = lower.as_bytes();
    let digits_at = |mut i: usize| {
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() && i - start < 3 {
            i += 1;
        }
        (i > start).then(|| (lower[start..i].parse::<u32>().ok(), i))
    };
    for i in 0..bytes.len() {
        // "s01e02" (início de palavra) ou "1x02".
        let (season, after_season, marker) =
            if bytes[i] == b's' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
                let Some((Some(season), end)) = digits_at(i + 1) else {
                    continue;
                };
                (season, end, b'e')
            } else if bytes[i].is_ascii_digit() && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
                let Some((Some(season), end)) = digits_at(i) else {
                    continue;
                };
                (season, end, b'x')
            } else {
                continue;
            };
        if bytes.get(after_season) != Some(&marker) {
            continue;
        }
        let Some((Some(episode), end)) = digits_at(after_season + 1) else {
            continue;
        };
        if bytes.get(end).is_some_and(u8::is_ascii_digit) {
            continue;
        }
        let name = file_stem[..i].replace(['.', '_', '-'], " ");
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        return Some((name, season, episode));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconhece_padroes_comuns_de_episodio() {
        let cases = [
            ("Friends.S01E02.The.One.With.mkv", ("Friends", 1, 2)),
            ("the_office_s3e10", ("the office", 3, 10)),
            ("Lost - 2x05 - Orientation", ("Lost", 2, 5)),
            ("Show S10E101", ("Show", 10, 101)),
        ];
        for (stem, (name, season, episode)) in cases {
            assert_eq!(
                parse_episode_name(stem),
                Some((name.to_owned(), season, episode)),
                "{stem}"
            );
        }
    }

    #[test]
    fn nao_confunde_outros_numeros() {
        assert_eq!(parse_episode_name("sprite_fright"), None);
        assert_eq!(parse_episode_name("Movie 1080p x264"), None);
        assert_eq!(parse_episode_name("Blade Runner 2049"), None);
        assert_eq!(parse_episode_name("seasons1e2"), None);
    }
}
