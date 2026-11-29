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
    /// Assistido até o fim (ou marcado como visto).
    pub completed: bool,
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

/// Episódio vizinho para os botões "anterior" / "próximo" do player.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeLink {
    pub id: String,
    /// "T1E03".
    pub label: String,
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
    pub prev_episode: Option<EpisodeLink>,
    pub next_episode: Option<EpisodeLink>,
}

/// "T1E02".
pub fn episode_code(season: u32, episode: u32) -> String {
    format!("T{season}E{episode:02}")
}

/// Qual episódio abrir ao "continuar" uma série: o último aberto, se não terminou; senão o
/// próximo na ordem que ainda não foi visto; numa série nunca aberta, o primeiro não visto.
/// `None` quando todos foram vistos.
pub fn series_continue(episodes: &[VideoSummary]) -> Option<&VideoSummary> {
    let mut ordered: Vec<&VideoSummary> = episodes.iter().filter(|v| v.episode.is_some()).collect();
    ordered.sort_by_key(|v| v.episode.as_ref().map(|e| (e.season, e.episode)));
    let last_opened = ordered
        .iter()
        .enumerate()
        .filter(|(_, v)| v.last_opened_at.is_some())
        .max_by_key(|(_, v)| v.last_opened_at);
    match last_opened {
        Some((_, v)) if !v.completed => Some(v),
        Some((i, _)) => ordered[i + 1..]
            .iter()
            .chain(&ordered[..i])
            .find(|v| !v.completed)
            .copied(),
        None => ordered.into_iter().find(|v| !v.completed),
    }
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

    fn ep(id: &str, season: u32, episode: u32, opened: Option<i64>, completed: bool) -> VideoSummary {
        VideoSummary {
            id: id.into(),
            title: id.into(),
            path: String::new(),
            file_found: true,
            duration_ms: None,
            position_ms: 0,
            attempts: 0,
            understood: 0,
            last_opened_at: opened,
            thumbnail_url: None,
            kind: MediaKind::Episode,
            episode: Some(EpisodeInfo {
                series_id: "s".into(),
                series_title: "S".into(),
                season,
                episode,
            }),
            completed,
        }
    }

    fn continue_id(episodes: &[VideoSummary]) -> Option<&str> {
        series_continue(episodes).map(|v| v.id.as_str())
    }

    #[test]
    fn serie_nova_comeca_no_primeiro_episodio_mesmo_fora_de_ordem() {
        let eps = [
            ep("t2e1", 2, 1, None, false),
            ep("t1e2", 1, 2, None, false),
            ep("t1e1", 1, 1, None, false),
        ];
        assert_eq!(continue_id(&eps), Some("t1e1"));
    }

    #[test]
    fn continua_o_ultimo_aberto_se_nao_terminou() {
        let eps = [
            ep("t1e1", 1, 1, Some(10), true),
            ep("t1e2", 1, 2, Some(20), false),
            ep("t1e3", 1, 3, None, false),
        ];
        assert_eq!(continue_id(&eps), Some("t1e2"));
    }

    #[test]
    fn ultimo_aberto_terminado_vai_para_o_proximo_inclusive_na_outra_temporada() {
        let eps = [
            ep("t1e1", 1, 1, Some(10), true),
            ep("t1e2", 1, 2, Some(20), true),
            ep("t2e1", 2, 1, None, false),
        ];
        assert_eq!(continue_id(&eps), Some("t2e1"));
    }

    #[test]
    fn pula_episodios_ja_vistos_e_volta_ao_inicio_se_preciso() {
        // Viu o último; o primeiro ainda falta.
        let eps = [ep("t1e1", 1, 1, None, false), ep("t1e2", 1, 2, Some(20), true)];
        assert_eq!(continue_id(&eps), Some("t1e1"));
        let all_done = [ep("t1e1", 1, 1, Some(10), true), ep("t1e2", 1, 2, Some(20), true)];
        assert_eq!(continue_id(&all_done), None);
    }

    #[test]
    fn nao_confunde_outros_numeros() {
        assert_eq!(parse_episode_name("sprite_fright"), None);
        assert_eq!(parse_episode_name("Movie 1080p x264"), None);
        assert_eq!(parse_episode_name("Blade Runner 2049"), None);
        assert_eq!(parse_episode_name("seasons1e2"), None);
    }
}
