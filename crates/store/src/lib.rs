//! Persistência local: biblioteca de vídeos (só o caminho e a impressão do arquivo), legendas
//! originais, progresso, preferências por vídeo e respostas por trecho.

mod fingerprint;

use std::{fmt, path::Path, time::SystemTime};

use aura_core::{
    library::{
        AttemptRecord, EpisodeInfo, EpisodeLink, ImportKind, MediaKind, Progress, SeriesChoice,
        StudySettings, VideoSummary, episode_code,
    },
    player::HelpLevel,
    types::Lang,
};
use rusqlite::{Connection, OptionalExtension, params};

pub use fingerprint::{Fingerprint, fingerprint};

/// Cada item é aplicado uma vez, em ordem; a versão fica em `PRAGMA user_version`.
const MIGRATIONS: &[&str] = &[
    r#"
    CREATE TABLE videos (
        id             TEXT PRIMARY KEY,
        title          TEXT NOT NULL,
        path           TEXT NOT NULL,
        size_bytes     INTEGER NOT NULL,
        fingerprint    TEXT NOT NULL,
        duration_ms    INTEGER,
        created_at     INTEGER NOT NULL,
        last_opened_at INTEGER
    );
    CREATE TABLE subtitle_tracks (
        video_id      TEXT NOT NULL REFERENCES videos(id) ON DELETE CASCADE,
        lang          TEXT NOT NULL CHECK (lang IN ('en', 'pt-BR')),
        original_name TEXT NOT NULL,
        raw           BLOB NOT NULL,
        offset_ms     INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (video_id, lang)
    );
    CREATE TABLE playback_progress (
        video_id      TEXT PRIMARY KEY REFERENCES videos(id) ON DELETE CASCADE,
        position_ms   INTEGER NOT NULL,
        settings_json TEXT NOT NULL,
        updated_at    INTEGER NOT NULL
    );
    CREATE TABLE segment_attempts (
        id               INTEGER PRIMARY KEY,
        video_id         TEXT NOT NULL REFERENCES videos(id) ON DELETE CASCADE,
        segment_start_ms INTEGER NOT NULL,
        segment_end_ms   INTEGER NOT NULL,
        help_reached     TEXT NOT NULL,
        replays          INTEGER NOT NULL,
        understood       INTEGER NOT NULL,
        created_at       INTEGER NOT NULL
    );
    CREATE INDEX segment_attempts_video ON segment_attempts(video_id);
"#,
    r#"
    CREATE TABLE series (
        id         TEXT PRIMARY KEY,
        title      TEXT NOT NULL,
        created_at INTEGER NOT NULL
    );
    ALTER TABLE videos ADD COLUMN kind TEXT NOT NULL DEFAULT 'video'
        CHECK (kind IN ('episode', 'movie', 'video'));
    ALTER TABLE videos ADD COLUMN series_id TEXT REFERENCES series(id);
    ALTER TABLE videos ADD COLUMN season INTEGER;
    ALTER TABLE videos ADD COLUMN episode INTEGER;
"#,
    r#"
    ALTER TABLE videos ADD COLUMN completed_at INTEGER;
"#,
];

#[derive(Debug)]
pub enum StoreError {
    NotFound,
    Db(rusqlite::Error),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => write!(f, "vídeo não encontrado na biblioteca"),
            Self::Db(e) => write!(f, "erro no banco da biblioteca: {e}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(e)
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// Legenda a importar: nome original e bytes do arquivo (guardados sem alteração).
pub struct TrackInput<'a> {
    pub original_name: &'a str,
    pub bytes: &'a [u8],
}

pub struct NewVideo<'a> {
    pub title: &'a str,
    pub kind: &'a ImportKind,
    pub path: &'a str,
    pub fingerprint: &'a Fingerprint,
    pub en: TrackInput<'a>,
    pub pt: Option<TrackInput<'a>>,
}

pub struct StoredTrack {
    pub original_name: String,
    pub bytes: Vec<u8>,
    pub offset_ms: i64,
}

pub struct VideoRecord {
    pub id: String,
    /// Título para exibir: em episódios, "Série · T1E02 — título".
    pub title: String,
    pub path: String,
    pub fingerprint: String,
    pub en: StoredTrack,
    pub pt: Option<StoredTrack>,
    pub progress: Progress,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let mut store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&mut self) -> Result<()> {
        let version: usize = self.conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", i + 1)?;
            tx.commit()?;
        }
        Ok(())
    }

    /// Grava vídeo e legendas numa única transação: ou entra tudo, ou nada.
    pub fn insert_video(&mut self, video: &NewVideo) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        let tx = self.conn.transaction()?;
        let (kind, series_id, season, episode) = match video.kind {
            ImportKind::Episode {
                series,
                season,
                episode,
            } => {
                let series_id = match series {
                    SeriesChoice::Existing(id) => {
                        let found: Option<String> = tx
                            .query_row("SELECT id FROM series WHERE id = ?1", [id], |r| r.get(0))
                            .optional()?;
                        found.ok_or(StoreError::NotFound)?
                    }
                    // Mesmo nome (sem diferenciar maiúsculas) reaproveita a série existente.
                    SeriesChoice::New(title) => {
                        let title = title.trim();
                        let existing: Option<String> = tx
                            .query_row(
                                "SELECT id FROM series WHERE lower(title) = lower(?1)",
                                [title],
                                |r| r.get(0),
                            )
                            .optional()?;
                        match existing {
                            Some(id) => id,
                            None => {
                                let id = uuid::Uuid::new_v4().to_string();
                                tx.execute(
                                    "INSERT INTO series (id, title, created_at) VALUES (?1, ?2, ?3)",
                                    params![id, title, now()],
                                )?;
                                id
                            }
                        }
                    }
                };
                ("episode", Some(series_id), Some(*season), Some(*episode))
            }
            ImportKind::Movie => ("movie", None, None, None),
            ImportKind::Video => ("video", None, None, None),
        };
        tx.execute(
            "INSERT INTO videos (id, title, path, size_bytes, fingerprint, created_at, kind, series_id, season, episode)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                id,
                video.title,
                video.path,
                video.fingerprint.size_bytes,
                video.fingerprint.hash,
                now(),
                kind,
                series_id,
                season,
                episode
            ],
        )?;
        let tracks = [(Lang::En, Some(&video.en)), (Lang::PtBr, video.pt.as_ref())];
        for (lang, track) in tracks {
            if let Some(track) = track {
                tx.execute(
                    "INSERT INTO subtitle_tracks (video_id, lang, original_name, raw) VALUES (?1, ?2, ?3, ?4)",
                    params![id, lang_code(lang), track.original_name, track.bytes],
                )?;
            }
        }
        tx.commit()?;
        Ok(id)
    }

    /// Biblioteca, do aberto mais recentemente para o mais antigo.
    pub fn list_videos(&self) -> Result<Vec<VideoSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT v.id, v.title, v.path, v.duration_ms, v.last_opened_at,
                    COALESCE(p.position_ms, 0),
                    (SELECT COUNT(*) FROM segment_attempts a WHERE a.video_id = v.id),
                    (SELECT COUNT(*) FROM segment_attempts a WHERE a.video_id = v.id AND a.understood = 1),
                    v.kind, v.series_id, s.title, v.season, v.episode, v.completed_at IS NOT NULL
             FROM videos v
             LEFT JOIN playback_progress p ON p.video_id = v.id
             LEFT JOIN series s ON s.id = v.series_id
             ORDER BY COALESCE(v.last_opened_at, v.created_at) DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let path: String = r.get(2)?;
            let kind = match r.get::<_, String>(8)?.as_str() {
                "episode" => MediaKind::Episode,
                "movie" => MediaKind::Movie,
                _ => MediaKind::Video,
            };
            let episode = match (
                kind,
                r.get::<_, Option<String>>(9)?,
                r.get::<_, Option<String>>(10)?,
            ) {
                (MediaKind::Episode, Some(series_id), Some(series_title)) => Some(EpisodeInfo {
                    series_id,
                    series_title,
                    season: r.get::<_, Option<u32>>(11)?.unwrap_or(1),
                    episode: r.get::<_, Option<u32>>(12)?.unwrap_or(1),
                }),
                _ => None,
            };
            Ok(VideoSummary {
                kind,
                episode,
                completed: r.get(13)?,
                id: r.get(0)?,
                title: r.get(1)?,
                file_found: Path::new(&path).is_file(),
                path,
                duration_ms: r.get(3)?,
                last_opened_at: r.get(4)?,
                thumbnail_url: None,
                position_ms: r.get(5)?,
                attempts: r.get(6)?,
                understood: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn get_video(&self, id: &str) -> Result<VideoRecord> {
        let (title, path, fingerprint, series, season, episode): (
            String,
            String,
            String,
            Option<String>,
            Option<u32>,
            Option<u32>,
        ) = self
            .conn
            .query_row(
                "SELECT v.title, v.path, v.fingerprint, s.title, v.season, v.episode
                 FROM videos v LEFT JOIN series s ON s.id = v.series_id WHERE v.id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()?
            .ok_or(StoreError::NotFound)?;
        let title = match (series, season, episode) {
            (Some(series), Some(season), Some(episode)) => {
                let code = episode_code(season, episode);
                if title == format!("Episódio {episode}") {
                    format!("{series} · {code}")
                } else {
                    format!("{series} · {code} — {title}")
                }
            }
            _ => title,
        };
        let en = self.track(id, Lang::En)?.ok_or(StoreError::NotFound)?;
        let pt = self.track(id, Lang::PtBr)?;
        let progress = self
            .conn
            .query_row(
                "SELECT position_ms, settings_json FROM playback_progress WHERE video_id = ?1",
                [id],
                |r| Ok((r.get::<_, u64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .map(|(position_ms, json)| Progress {
                position_ms,
                // Preferências ilegíveis (versão antiga) voltam ao padrão em vez de travar a abertura.
                settings: serde_json::from_str(&json).unwrap_or_default(),
            })
            .unwrap_or_default();
        Ok(VideoRecord {
            id: id.to_owned(),
            title,
            path,
            fingerprint,
            en,
            pt,
            progress,
        })
    }

    fn track(&self, id: &str, lang: Lang) -> Result<Option<StoredTrack>> {
        Ok(self
            .conn
            .query_row(
                "SELECT original_name, raw, offset_ms FROM subtitle_tracks WHERE video_id = ?1 AND lang = ?2",
                params![id, lang_code(lang)],
                |r| {
                    Ok(StoredTrack {
                        original_name: r.get(0)?,
                        bytes: r.get(1)?,
                        offset_ms: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn touch_opened(&self, id: &str) -> Result<()> {
        self.update_one(
            "UPDATE videos SET last_opened_at = ?2 WHERE id = ?1",
            params![id, now()],
        )
    }

    pub fn save_progress(
        &self,
        id: &str,
        position_ms: u64,
        duration_ms: Option<u64>,
        settings: &StudySettings,
    ) -> Result<()> {
        let json = serde_json::to_string(settings).expect("StudySettings sempre serializa");
        self.conn.execute(
            "INSERT INTO playback_progress (video_id, position_ms, settings_json, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (video_id) DO UPDATE SET position_ms = ?2, settings_json = ?3, updated_at = ?4",
            params![id, position_ms, json, now()],
        )?;
        if let Some(duration) = duration_ms {
            self.conn.execute(
                "UPDATE videos SET duration_ms = ?2 WHERE id = ?1",
                params![id, duration],
            )?;
        }
        Ok(())
    }

    /// Marca (ou desmarca) o vídeo como visto até o fim.
    pub fn set_completed(&self, id: &str, completed: bool) -> Result<()> {
        self.update_one(
            "UPDATE videos SET completed_at = CASE WHEN ?2 THEN ?3 END WHERE id = ?1",
            params![id, completed, now()],
        )
    }

    /// Episódios vizinhos (anterior, próximo) na ordem temporada/episódio da mesma série.
    pub fn episode_neighbors(&self, id: &str) -> Result<(Option<EpisodeLink>, Option<EpisodeLink>)> {
        let position: Option<(Option<String>, Option<u32>, Option<u32>)> = self
            .conn
            .query_row(
                "SELECT series_id, season, episode FROM videos WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((Some(series_id), Some(season), Some(episode))) = position else {
            return Ok((None, None));
        };
        let neighbor = |comparison: &str, order: &str| -> Result<Option<EpisodeLink>> {
            let sql = format!(
                "SELECT id, season, episode FROM videos
                 WHERE series_id = ?1 AND (season, episode) {comparison} (?2, ?3)
                 ORDER BY season {order}, episode {order} LIMIT 1"
            );
            Ok(self
                .conn
                .query_row(&sql, params![series_id, season, episode], |r| {
                    Ok(EpisodeLink {
                        id: r.get(0)?,
                        label: episode_code(r.get(1)?, r.get(2)?),
                    })
                })
                .optional()?)
        };
        Ok((neighbor("<", "DESC")?, neighbor(">", "ASC")?))
    }

    pub fn record_attempt(&self, id: &str, attempt: &AttemptRecord) -> Result<()> {
        self.conn.execute(
            "INSERT INTO segment_attempts
                (video_id, segment_start_ms, segment_end_ms, help_reached, replays, understood, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                attempt.segment_start_ms,
                attempt.segment_end_ms,
                help_code(attempt.help_reached),
                attempt.replays,
                attempt.understood,
                now()
            ],
        )?;
        Ok(())
    }

    /// Apaga da biblioteca (com legendas, progresso e respostas). O arquivo de vídeo não é tocado.
    pub fn delete_video(&self, id: &str) -> Result<()> {
        self.update_one("DELETE FROM videos WHERE id = ?1", [id])?;
        // Série sem episódios some junto.
        self.conn.execute(
            "DELETE FROM series WHERE id NOT IN (SELECT series_id FROM videos WHERE series_id IS NOT NULL)",
            [],
        )?;
        Ok(())
    }

    pub fn relink_video(&self, id: &str, path: &str, fingerprint: &Fingerprint) -> Result<()> {
        self.update_one(
            "UPDATE videos SET path = ?2, size_bytes = ?3, fingerprint = ?4 WHERE id = ?1",
            params![id, path, fingerprint.size_bytes, fingerprint.hash],
        )
    }

    fn update_one(&self, sql: &str, params: impl rusqlite::Params) -> Result<()> {
        match self.conn.execute(sql, params)? {
            0 => Err(StoreError::NotFound),
            _ => Ok(()),
        }
    }
}

fn lang_code(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "en",
        Lang::PtBr => "pt-BR",
    }
}

fn help_code(help: HelpLevel) -> &'static str {
    match help {
        HelpLevel::None => "none",
        HelpLevel::En => "en",
        HelpLevel::Pt => "pt",
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use aura_core::segmentation::{PauseFrequency, Strategy};

    use super::*;

    fn fp() -> Fingerprint {
        Fingerprint {
            size_bytes: 123,
            hash: "abc".into(),
        }
    }

    fn insert(store: &mut Store, title: &str, with_pt: bool) -> String {
        let fp = fp();
        store
            .insert_video(&NewVideo {
                title,
                kind: &ImportKind::Video,
                path: "/videos/ep1.mkv",
                fingerprint: &fp,
                en: TrackInput {
                    original_name: "ep1.en.srt",
                    bytes: b"EN",
                },
                pt: with_pt.then_some(TrackInput {
                    original_name: "ep1.pt.srt",
                    bytes: b"PT",
                }),
            })
            .unwrap()
    }

    #[test]
    fn importa_e_le_de_volta_com_legendas_originais() {
        let mut store = Store::open_in_memory().unwrap();
        let id = insert(&mut store, "Episódio 1", true);
        let video = store.get_video(&id).unwrap();
        assert_eq!(
            (video.title.as_str(), video.path.as_str()),
            ("Episódio 1", "/videos/ep1.mkv")
        );
        assert_eq!(video.en.bytes, b"EN");
        assert_eq!(video.pt.unwrap().original_name, "ep1.pt.srt");
        assert_eq!(video.progress, Progress::default());
    }

    #[test]
    fn legenda_pt_e_opcional() {
        let mut store = Store::open_in_memory().unwrap();
        let id = insert(&mut store, "Só inglês", false);
        assert!(store.get_video(&id).unwrap().pt.is_none());
    }

    #[test]
    fn progresso_e_preferencias_persistem_e_sao_sobrescritos() {
        let mut store = Store::open_in_memory().unwrap();
        let id = insert(&mut store, "Ep", true);
        let settings = StudySettings {
            frequency: PauseFrequency::Fewer,
            strategy: Strategy::GapOnly,
            use_voices: false,
        };
        store
            .save_progress(&id, 10_000, Some(600_000), &StudySettings::default())
            .unwrap();
        store.save_progress(&id, 42_000, None, &settings).unwrap();
        let video = store.get_video(&id).unwrap();
        assert_eq!(
            video.progress,
            Progress {
                position_ms: 42_000,
                settings
            }
        );
        let summary = &store.list_videos().unwrap()[0];
        assert_eq!(
            (summary.position_ms, summary.duration_ms),
            (42_000, Some(600_000))
        );
    }

    #[test]
    fn respostas_entram_no_resumo_da_biblioteca() {
        let mut store = Store::open_in_memory().unwrap();
        let id = insert(&mut store, "Ep", true);
        for understood in [true, false, true] {
            let attempt = AttemptRecord {
                segment_start_ms: 0,
                segment_end_ms: 10_000,
                help_reached: HelpLevel::En,
                replays: 1,
                understood,
            };
            store.record_attempt(&id, &attempt).unwrap();
        }
        let summary = &store.list_videos().unwrap()[0];
        assert_eq!((summary.attempts, summary.understood), (3, 2));
        assert!(!summary.file_found, "o caminho de teste não existe");
    }

    #[test]
    fn remover_apaga_tudo_do_video() {
        let mut store = Store::open_in_memory().unwrap();
        let id = insert(&mut store, "Ep", true);
        store
            .save_progress(&id, 1, None, &StudySettings::default())
            .unwrap();
        store.delete_video(&id).unwrap();
        assert!(matches!(store.get_video(&id), Err(StoreError::NotFound)));
        assert!(store.list_videos().unwrap().is_empty());
        let orphans: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM subtitle_tracks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(orphans, 0);
        assert!(matches!(store.delete_video(&id), Err(StoreError::NotFound)));
    }

    #[test]
    fn reapontar_troca_caminho_e_impressao() {
        let mut store = Store::open_in_memory().unwrap();
        let id = insert(&mut store, "Ep", true);
        let new_fp = Fingerprint {
            size_bytes: 999,
            hash: "def".into(),
        };
        store.relink_video(&id, "/novo/lugar.mkv", &new_fp).unwrap();
        let video = store.get_video(&id).unwrap();
        assert_eq!(
            (video.path.as_str(), video.fingerprint.as_str()),
            ("/novo/lugar.mkv", "def")
        );
    }

    fn insert_episode(store: &mut Store, series: SeriesChoice, season: u32, episode: u32) -> String {
        let fp = fp();
        store
            .insert_video(&NewVideo {
                title: "Ep",
                kind: &ImportKind::Episode {
                    series,
                    season,
                    episode,
                },
                path: "/videos/ep.mkv",
                fingerprint: &fp,
                en: TrackInput {
                    original_name: "ep.en.srt",
                    bytes: b"EN",
                },
                pt: None,
            })
            .unwrap()
    }

    #[test]
    fn episodios_agrupam_na_mesma_serie_e_filmes_ficam_soltos() {
        let mut store = Store::open_in_memory().unwrap();
        insert_episode(&mut store, SeriesChoice::New("Friends".into()), 1, 1);
        // Mesmo nome com outra caixa reaproveita a série.
        insert_episode(&mut store, SeriesChoice::New("friends ".into()), 1, 2);
        let series_id = store.list_videos().unwrap()[0].episode.clone().unwrap().series_id;
        insert_episode(&mut store, SeriesChoice::Existing(series_id.clone()), 2, 1);
        let fp = fp();
        store
            .insert_video(&NewVideo {
                title: "Filme",
                kind: &ImportKind::Movie,
                path: "/f.mkv",
                fingerprint: &fp,
                en: TrackInput {
                    original_name: "f.srt",
                    bytes: b"EN",
                },
                pt: None,
            })
            .unwrap();

        let videos = store.list_videos().unwrap();
        let episodes: Vec<&EpisodeInfo> = videos.iter().filter_map(|v| v.episode.as_ref()).collect();
        assert_eq!(episodes.len(), 3);
        assert!(
            episodes
                .iter()
                .all(|e| e.series_id == series_id && e.series_title == "Friends")
        );
        let mut numbers: Vec<(u32, u32)> = episodes.iter().map(|e| (e.season, e.episode)).collect();
        numbers.sort();
        assert_eq!(numbers, [(1, 1), (1, 2), (2, 1)]);
        assert_eq!(videos.iter().filter(|v| v.kind == MediaKind::Movie).count(), 1);
    }

    #[test]
    fn vizinhos_seguem_temporada_e_episodio_e_visto_persiste() {
        let mut store = Store::open_in_memory().unwrap();
        let first = insert_episode(&mut store, SeriesChoice::New("S".into()), 1, 1);
        let series_id = store.list_videos().unwrap()[0].episode.clone().unwrap().series_id;
        let existing = || SeriesChoice::Existing(series_id.clone());
        let season2 = insert_episode(&mut store, existing(), 2, 1);
        let second = insert_episode(&mut store, existing(), 1, 2);
        let label = |l: Option<EpisodeLink>| l.map(|l| (l.id, l.label));

        let (prev, next) = store.episode_neighbors(&second).unwrap();
        assert_eq!(label(prev), Some((first.clone(), "T1E01".into())));
        assert_eq!(label(next), Some((season2.clone(), "T2E01".into())));
        let (prev, next) = store.episode_neighbors(&first).unwrap();
        assert!(prev.is_none() && next.is_some());
        assert_eq!(store.episode_neighbors(&season2).unwrap().1, None);

        store.set_completed(&first, true).unwrap();
        let done = |id: &str| {
            store
                .list_videos()
                .unwrap()
                .into_iter()
                .find(|v| v.id == id)
                .unwrap()
                .completed
        };
        assert!(done(&first) && !done(&second));
        store.set_completed(&first, false).unwrap();
        assert!(!done(&first));
    }

    #[test]
    fn serie_inexistente_e_recusada_e_serie_vazia_some() {
        let mut store = Store::open_in_memory().unwrap();
        let fp = fp();
        let missing = store.insert_video(&NewVideo {
            title: "Ep",
            kind: &ImportKind::Episode {
                series: SeriesChoice::Existing("nope".into()),
                season: 1,
                episode: 1,
            },
            path: "/x.mkv",
            fingerprint: &fp,
            en: TrackInput {
                original_name: "x.srt",
                bytes: b"EN",
            },
            pt: None,
        });
        assert!(matches!(missing, Err(StoreError::NotFound)));
        let id = insert_episode(&mut store, SeriesChoice::New("Solo".into()), 1, 1);
        store.delete_video(&id).unwrap();
        let series: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM series", [], |r| r.get(0))
            .unwrap();
        assert_eq!(series, 0);
    }

    #[test]
    fn falha_no_meio_da_importacao_nao_deixa_lixo() {
        let mut store = Store::open_in_memory().unwrap();
        // Força erro na segunda inserção (legenda) removendo a tabela antes.
        store.conn.execute_batch("DROP TABLE subtitle_tracks").unwrap();
        let fp = fp();
        let result = store.insert_video(&NewVideo {
            title: "Quebrado",
            kind: &ImportKind::Video,
            path: "/x.mkv",
            fingerprint: &fp,
            en: TrackInput {
                original_name: "x.srt",
                bytes: b"EN",
            },
            pt: None,
        });
        assert!(result.is_err());
        let videos: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM videos", [], |r| r.get(0))
            .unwrap();
        assert_eq!(videos, 0, "a transação deveria ter revertido o vídeo");
    }

    #[test]
    fn banco_em_arquivo_sobrevive_a_reabertura_e_nao_reaplica_migracoes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.db");
        let id = {
            let mut store = Store::open(&path).unwrap();
            insert(&mut store, "Persistente", true)
        };
        let store = Store::open(&path).unwrap();
        assert_eq!(store.get_video(&id).unwrap().title, "Persistente");
    }
}
