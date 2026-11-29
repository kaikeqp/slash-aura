//! Servidor HTTP local que entrega vídeos à webview com suporte a Range (seek).
//!
//! Existe porque o protocolo de assets do Tauri tem bugs de Range/seek no WebKitGTK
//! (tauri#3725, #6375, #15472). Escuta só em 127.0.0.1, numa porta aleatória, e exige
//! um token por sessão; só serve arquivos registrados explicitamente.

use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

use axum::{
    Router,
    body::Body,
    extract::{Path as UrlPath, Query, Request, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use tower::ServiceExt;
use tower_http::services::ServeFile;

#[derive(Default)]
struct Registry {
    by_id: HashMap<String, PathBuf>,
    by_path: HashMap<PathBuf, String>,
}

#[derive(Clone)]
struct AppState {
    token: Arc<str>,
    registry: Arc<RwLock<Registry>>,
}

pub struct MediaServer {
    addr: SocketAddr,
    state: AppState,
}

impl MediaServer {
    /// Abre o socket em 127.0.0.1 (porta escolhida pelo sistema) e serve em segundo plano
    /// no runtime tokio atual.
    pub async fn start() -> io::Result<Self> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let state = AppState {
            token: uuid::Uuid::new_v4().simple().to_string().into(),
            registry: Arc::default(),
        };
        let app = router(state.clone());
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, app).await {
                eprintln!("servidor de mídia encerrou: {e}");
            }
        });
        Ok(Self { addr, state })
    }

    /// Libera um arquivo para a webview e devolve a URL que o `<video>` deve usar.
    /// Registrar o mesmo caminho de novo devolve a mesma URL.
    pub fn register(&self, path: impl AsRef<Path>) -> String {
        let id = self.state.register(path.as_ref());
        format!("http://{}/media/{id}?token={}", self.addr, self.state.token)
    }
}

impl AppState {
    fn register(&self, path: &Path) -> String {
        let mut registry = self.registry.write().expect("registro de mídia envenenado");
        if let Some(id) = registry.by_path.get(path) {
            return id.clone();
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        registry.by_id.insert(id.clone(), path.to_path_buf());
        registry.by_path.insert(path.to_path_buf(), id.clone());
        id
    }
}

fn router(state: AppState) -> Router {
    Router::new()
        .route("/media/{id}", get(serve_media))
        .with_state(state)
}

async fn serve_media(
    State(state): State<AppState>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<HashMap<String, String>>,
    request: Request<Body>,
) -> Response {
    if query.get("token").map(String::as_str) != Some(&*state.token) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let path = state
        .registry
        .read()
        .expect("registro de mídia envenenado")
        .by_id
        .get(&id)
        .cloned();
    let Some(path) = path else {
        return StatusCode::NOT_FOUND.into_response();
    };
    // ServeFile trata Range/206, Content-Type e If-Modified-Since.
    match ServeFile::new(path).oneshot(request).await {
        Ok(response) => response.into_response(),
        Err(never) => match never {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header;

    fn state_with_file(path: &Path) -> (AppState, String) {
        let state = AppState {
            token: "segredo".into(),
            registry: Arc::default(),
        };
        let id = state.register(path);
        (state, id)
    }

    fn video_file() -> tempfile::NamedTempFile {
        let file = tempfile::Builder::new().suffix(".mp4").tempfile().unwrap();
        std::fs::write(
            file.path(),
            (0..1000u32).map(|i| (i % 251) as u8).collect::<Vec<_>>(),
        )
        .unwrap();
        file
    }

    async fn get(state: AppState, uri: &str, range: Option<&str>) -> Response {
        let mut request = Request::get(uri);
        if let Some(range) = range {
            request = request.header(header::RANGE, range);
        }
        router(state)
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    async fn body_bytes(response: Response) -> Vec<u8> {
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec()
    }

    #[tokio::test]
    async fn recusa_sem_token_correto() {
        let file = video_file();
        let (state, id) = state_with_file(file.path());
        assert_eq!(
            get(state.clone(), &format!("/media/{id}"), None).await.status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            get(state, &format!("/media/{id}?token=errado"), None)
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn id_desconhecido_da_404() {
        let file = video_file();
        let (state, _) = state_with_file(file.path());
        assert_eq!(
            get(state, "/media/outro?token=segredo", None).await.status(),
            StatusCode::NOT_FOUND
        );
    }

    #[tokio::test]
    async fn entrega_arquivo_inteiro_anunciando_range() {
        let file = video_file();
        let (state, id) = state_with_file(file.path());
        let response = get(state, &format!("/media/{id}?token=segredo"), None).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(response.headers()[header::CONTENT_TYPE], "video/mp4");
        assert_eq!(body_bytes(response).await.len(), 1000);
    }

    #[tokio::test]
    async fn responde_range_com_206_e_bytes_certos() {
        let file = video_file();
        let (state, id) = state_with_file(file.path());
        let response = get(
            state,
            &format!("/media/{id}?token=segredo"),
            Some("bytes=500-599"),
        )
        .await;
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(response.headers()[header::CONTENT_RANGE], "bytes 500-599/1000");
        let expected: Vec<u8> = (500..600u32).map(|i| (i % 251) as u8).collect();
        assert_eq!(body_bytes(response).await, expected);
    }

    #[tokio::test]
    async fn registrar_o_mesmo_caminho_reusa_o_id() {
        let file = video_file();
        let (state, id) = state_with_file(file.path());
        assert_eq!(state.register(file.path()), id);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn servidor_real_escuta_so_em_localhost() {
        let server = MediaServer::start().await.unwrap();
        assert!(server.addr.ip().is_loopback());
        let url = server.register("/tmp/qualquer.mp4");
        assert!(url.starts_with(&format!("http://127.0.0.1:{}/media/", server.addr.port())));
    }
}
