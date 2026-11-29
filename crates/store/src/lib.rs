//! Persistência local: biblioteca de vídeos (só o caminho e a impressão do arquivo), legendas
//! originais, progresso, preferências por vídeo e respostas por trecho.

mod fingerprint;

use std::{fmt, path::Path, time::SystemTime};

use aura_core::{
    library::{AttemptRecord, Progress, StudySettings, VideoSummary},
    player::HelpLevel,
    types::Lang,
};
use rusqlite::{Connection, OptionalExtension, params};

pub use fingerprint::{Fingerprint, fingerprint};

/// Cada item é aplicado uma vez, em ordem; a versão fica em `PRAGMA user_version`.
const MIGRATIONS: &[&str] = &[r#"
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
"#];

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
        tx.execute(
            "INSERT INTO videos (id, title, path, size_bytes, fingerprint, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, video.title, video.path, video.fingerprint.size_bytes, video.fingerprint.hash, now()],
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
                    (SELECT COUNT(*) FROM segment_attempts a WHERE a.video_id = v.id AND a.understood = 1)
             FROM videos v LEFT JOIN playback_progress p ON p.video_id = v.id
             ORDER BY COALESCE(v.last_opened_at, v.created_at) DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let path: String = r.get(2)?;
            Ok(VideoSummary {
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
        let (title, path, fingerprint) = self
            .conn
            .query_row(
                "SELECT title, path, fingerprint FROM videos WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .ok_or(StoreError::NotFound)?;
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
        self.update_one("DELETE FROM videos WHERE id = ?1", [id])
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

    #[test]
    fn falha_no_meio_da_importacao_nao_deixa_lixo() {
        let mut store = Store::open_in_memory().unwrap();
        // Força erro na segunda inserção (legenda) removendo a tabela antes.
        store.conn.execute_batch("DROP TABLE subtitle_tracks").unwrap();
        let fp = fp();
        let result = store.insert_video(&NewVideo {
            title: "Quebrado",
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
