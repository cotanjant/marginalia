use crate::agent::{self, ChatHistoryItem};
use crate::index::{NoteIndex, ReindexReport, SearchHit};
use crate::llm::{
    EmbeddingClient, LlmClient, Message, ReqwestEmbeddingClient, ReqwestLlmClient, StreamChunk,
};
use crate::notes::{self, NoteDocument, NoteError, NoteMeta};
use crate::settings::{
    ChatProviderKind, EmbeddingProviderKind, ProviderUpdate, PublicSettings, Settings,
    SettingsStore, SettingsUpdate,
};
use axum::Json;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post, put};
use axum::Router;
use futures_util::StreamExt;
use futures_util::stream::Stream;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{RwLock, mpsc};
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};

/// Shared application state injected into Axum handlers.
#[derive(Clone)]
pub struct AppState {
    pub settings: Arc<RwLock<Settings>>,
    pub settings_store: Arc<SettingsStore>,
    pub index: NoteIndex,
    pub llm: Arc<dyn LlmClient>,
    pub embedder: Arc<dyn EmbeddingClient>,
}

impl AppState {
    /// Initialize state by loading settings from `<data_dir>/config.json` and opening SQLite index.
    pub fn from_data_dir(data_dir: impl AsRef<std::path::Path>) -> anyhow::Result<Self> {
        Self::from_data_dir_with_clients(
            data_dir,
            Arc::new(ReqwestLlmClient::new()),
            Arc::new(ReqwestEmbeddingClient::new()),
        )
    }

    /// Initialize state with custom LLM and embedding client implementations (used in tests).
    pub fn from_data_dir_with_clients(
        data_dir: impl AsRef<std::path::Path>,
        llm: Arc<dyn LlmClient>,
        embedder: Arc<dyn EmbeddingClient>,
    ) -> anyhow::Result<Self> {
        let store = SettingsStore::new(&data_dir);
        let settings = store.load()?;
        let index = NoteIndex::open(&data_dir)?;
        if let Some(ref dir) = settings.notes_dir {
            let path = PathBuf::from(dir);
            if path.is_dir() {
                let _ = index.reindex_notes(&path, None);
            }
        }
        Ok(Self {
            settings: Arc::new(RwLock::new(settings)),
            settings_store: Arc::new(store),
            index,
            llm,
            embedder,
        })
    }
}

/// Build the Axum API + SPA router serving `frontend/dist` in production.
pub fn build_router(state: AppState) -> Router {
    build_router_with_static_dir(state, PathBuf::from("frontend/dist"))
}

/// Serve the Marginalia API + static UI on an already-bound loopback listener.
pub async fn serve(listener: tokio::net::TcpListener, state: AppState) -> anyhow::Result<()> {
    axum::serve(listener, build_router(state)).await?;
    Ok(())
}

fn is_allowed_local_origin(origin: &HeaderValue) -> bool {
    let Ok(s) = origin.to_str() else {
        return false;
    };
    matches!(
        s,
        "tauri://localhost" | "http://tauri.localhost" | "https://tauri.localhost"
    ) || s == "http://localhost"
        || s.starts_with("http://localhost:")
        || s == "http://127.0.0.1"
        || s.starts_with("http://127.0.0.1:")
}

fn cors_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin, _req| {
            is_allowed_local_origin(origin)
        }))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([header::CONTENT_TYPE])
}

/// Build the Axum API + SPA router with an explicit static assets directory.
pub fn build_router_with_static_dir(state: AppState, static_dir: PathBuf) -> Router {
    let index_file = static_dir.join("index.html");
    let spa = ServeDir::new(static_dir).fallback(ServeFile::new(index_file));

    Router::new()
        .route("/api/health", get(health))
        .route(
            "/api/notes",
            get(list_notes_handler).post(create_note_handler),
        )
        .route(
            "/api/notes/{*id}",
            get(read_note_handler)
                .put(update_note_handler)
                .delete(delete_note_handler),
        )
        .route("/api/search", get(search_handler))
        .route("/api/reindex", post(reindex_handler))
        .route("/api/chat", post(chat_handler))
        .route("/api/settings", get(get_settings).put(put_settings))
        .route("/api/settings/", put(put_settings))
        .route("/api/settings/test", post(test_settings_handler))
        .route("/api/{*rest}", any(api_not_found))
        .layer(cors_layer())
        .with_state(state)
        .fallback_service(spa)
}

async fn api_not_found() -> ApiError {
    ApiError::not_found("API endpoint not found")
}

#[derive(Serialize)]
struct ErrorBody {
    error: String,
}

/// Structured HTTP error response helper.
struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.into(),
        }
    }

    fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: msg.into(),
        }
    }

    fn conflict(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            message: msg.into(),
        }
    }

    fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: msg.into(),
        }
    }
}

impl From<NoteError> for ApiError {
    fn from(err: NoteError) -> Self {
        match err {
            NoteError::InvalidPath(msg) => ApiError::bad_request(msg),
            NoteError::NotFound(msg) => ApiError::not_found(msg),
            NoteError::Conflict(msg) | NoteError::AlreadyExists(msg) => ApiError::conflict(msg),
            NoteError::Internal(err) => ApiError::internal(err.to_string()),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorBody {
                error: self.message,
            }),
        )
            .into_response()
    }
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse { status: "ok" })
}

#[derive(Serialize)]
struct NotesListResponse {
    configured: bool,
    notes: Vec<NoteMeta>,
}

async fn list_notes_handler(State(state): State<AppState>) -> Result<Json<NotesListResponse>, ApiError> {
    let notes_dir = state.settings.read().await.notes_dir.clone();
    let Some(dir) = notes_dir else {
        return Ok(Json(NotesListResponse {
            configured: false,
            notes: Vec::new(),
        }));
    };

    let notes = tokio::task::spawn_blocking(move || notes::list_notes(PathBuf::from(dir).as_path()))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))??;

    Ok(Json(NotesListResponse {
        configured: true,
        notes,
    }))
}

async fn read_note_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<NoteDocument>, ApiError> {
    let notes_dir = state
        .settings
        .read()
        .await
        .notes_dir
        .clone()
        .ok_or_else(|| ApiError::bad_request("notes_dir is not configured in settings"))?;

    let doc = tokio::task::spawn_blocking(move || {
        notes::read_note(PathBuf::from(notes_dir).as_path(), &id)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;

    Ok(Json(doc))
}

#[derive(Deserialize)]
struct CreateNoteRequest {
    id: String,
    content: String,
}

async fn create_note_handler(
    State(state): State<AppState>,
    Json(req): Json<CreateNoteRequest>,
) -> Result<(StatusCode, Json<NoteDocument>), ApiError> {
    let notes_dir = state
        .settings
        .read()
        .await
        .notes_dir
        .clone()
        .ok_or_else(|| ApiError::bad_request("notes_dir is not configured in settings"))?;

    let dir_for_write = notes_dir.clone();
    let doc = tokio::task::spawn_blocking(move || {
        notes::create_note(PathBuf::from(dir_for_write).as_path(), &req.id, &req.content)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;

    reindex_and_embed(&state, notes_dir).await?;
    Ok((StatusCode::CREATED, Json(doc)))
}

#[derive(Deserialize)]
struct UpdateNoteRequest {
    content: String,
    #[serde(default)]
    expected_hash: Option<String>,
}

async fn update_note_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdateNoteRequest>,
) -> Result<Json<NoteDocument>, ApiError> {
    let notes_dir = state
        .settings
        .read()
        .await
        .notes_dir
        .clone()
        .ok_or_else(|| ApiError::bad_request("notes_dir is not configured in settings"))?;

    let dir_for_write = notes_dir.clone();
    let doc = tokio::task::spawn_blocking(move || {
        notes::write_note(
            PathBuf::from(dir_for_write).as_path(),
            &id,
            &req.content,
            req.expected_hash.as_deref(),
        )
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;

    reindex_and_embed(&state, notes_dir).await?;
    Ok(Json(doc))
}

#[derive(Serialize)]
struct DeleteNoteResponse {
    deleted: String,
}

async fn delete_note_handler(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<DeleteNoteResponse>, ApiError> {
    let notes_dir = state
        .settings
        .read()
        .await
        .notes_dir
        .clone()
        .ok_or_else(|| ApiError::bad_request("notes_dir is not configured in settings"))?;

    let dir_for_del = notes_dir.clone();
    let id_clone = id.clone();
    tokio::task::spawn_blocking(move || {
        notes::delete_note(PathBuf::from(dir_for_del).as_path(), &id_clone)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))??;

    reindex_and_embed(&state, notes_dir).await?;
    Ok(Json(DeleteNoteResponse { deleted: id }))
}

#[derive(Deserialize)]
struct SearchParams {
    q: String,
    limit: Option<usize>,
}

#[derive(Serialize)]
struct SearchResponse {
    hits: Vec<SearchHit>,
}

async fn search_handler(
    State(state): State<AppState>,
    Query(params): Query<SearchParams>,
) -> Result<Json<SearchResponse>, ApiError> {
    let settings = state.settings.read().await.clone();
    let q = params.q;
    let limit = params.limit.unwrap_or(10);

    let query_emb = if !q.trim().is_empty()
        && settings.embedding.provider == EmbeddingProviderKind::OpenAiCompatible
        && !settings.embedding.base_url.trim().is_empty()
        && !settings.embedding.model.trim().is_empty()
    {
        state
            .embedder
            .embed(&settings.embedding, std::slice::from_ref(&q))
            .await
            .ok()
            .and_then(|mut v| v.pop())
    } else {
        None
    };

    let index = state.index.clone();
    let hits = tokio::task::spawn_blocking(move || index.search(&q, limit, query_emb.as_deref()))
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?
        .map_err(|e| ApiError::internal(e.to_string()))?;

    Ok(Json(SearchResponse { hits }))
}

async fn reindex_and_embed(state: &AppState, notes_dir: String) -> Result<ReindexReport, ApiError> {
    let index = state.index.clone();
    let report = tokio::task::spawn_blocking(move || {
        index.reindex_notes(PathBuf::from(notes_dir).as_path(), None)
    })
    .await
    .map_err(|e| ApiError::internal(e.to_string()))?
    .map_err(|e| ApiError::internal(e.to_string()))?;

    let emb_cfg = state.settings.read().await.embedding.clone();
    if emb_cfg.provider == EmbeddingProviderKind::OpenAiCompatible
        && !emb_cfg.base_url.trim().is_empty()
        && !emb_cfg.model.trim().is_empty()
    {
        let idx_for_missing = state.index.clone();
        if let Ok(missing) =
            tokio::task::spawn_blocking(move || idx_for_missing.chunks_missing_embeddings())
                .await
                .map_err(|e| ApiError::internal(e.to_string()))?
        {
            if !missing.is_empty() {
                let mut computed: HashMap<(String, usize), Vec<f32>> = HashMap::new();
                for batch in missing.chunks(32) {
                    let inputs: Vec<String> = batch
                        .iter()
                        .map(|c| format!("{}\n\n{}", c.heading, c.content))
                        .collect();
                    match state.embedder.embed(&emb_cfg, &inputs).await {
                        Ok(vecs) => {
                            for (chunk, vec) in batch.iter().zip(vecs.into_iter()) {
                                computed.insert((chunk.note_id.clone(), chunk.chunk_index), vec);
                            }
                        }
                        Err(err) => {
                            eprintln!("embedding reindex skipped batch: {err}");
                            break;
                        }
                    }
                }
                if !computed.is_empty() {
                    let idx_store = state.index.clone();
                    let _ = tokio::task::spawn_blocking(move || idx_store.store_embeddings(&computed))
                        .await;
                }
            }
        }
    }

    Ok(report)
}

async fn reindex_handler(State(state): State<AppState>) -> Result<Json<ReindexReport>, ApiError> {
    let notes_dir = state
        .settings
        .read()
        .await
        .notes_dir
        .clone()
        .ok_or_else(|| ApiError::bad_request("notes_dir is not configured in settings"))?;

    let report = reindex_and_embed(&state, notes_dir).await?;
    Ok(Json(report))
}

#[derive(Deserialize)]
struct ChatRequest {
    question: String,
    #[serde(default)]
    history: Vec<ChatHistoryItem>,
}

async fn chat_handler(
    State(state): State<AppState>,
    Json(req): Json<ChatRequest>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let question = req.question.trim().to_string();
    if question.is_empty() {
        return Err(ApiError::bad_request("question must not be empty"));
    }

    let settings = state.settings.read().await.clone();
    let index = state.index.clone();
    let llm = state.llm.clone();
    let embedder = state.embedder.clone();
    let history = req.history;

    let (tx, rx) = mpsc::channel(64);
    tokio::spawn(async move {
        agent::run_chat_stream(settings, index, llm, embedder, question, history, tx).await;
    });

    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        let evt = rx.recv().await?;
        let name = evt.event_name();
        let sse_event = Event::default()
            .event(name)
            .json_data(&evt)
            .unwrap_or_else(|e| Event::default().event("error").data(e.to_string()));
        Some((Ok(sse_event), rx))
    });

    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

async fn get_settings(State(state): State<AppState>) -> Json<PublicSettings> {
    let guard = state.settings.read().await;
    Json(guard.to_public())
}

#[derive(Deserialize)]
struct TestConnectionRequest {
    target: String,
    #[serde(default)]
    chat: Option<ProviderUpdate<ChatProviderKind>>,
    #[serde(default)]
    embedding: Option<ProviderUpdate<EmbeddingProviderKind>>,
}

#[derive(Serialize)]
struct TestConnectionResponse {
    ok: bool,
    message: String,
}

fn friendly_provider_error(raw: &str, base_url: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("http 401") || lower.contains("http 403") {
        return "API key was rejected. Double-check your key in Settings.".to_string();
    }
    if lower.contains("http 404") {
        return "Model or endpoint not found. Check the selected model name.".to_string();
    }
    if lower.contains("http 429") {
        return "Rate limit or quota reached on this provider account.".to_string();
    }
    if base_url.contains("11434")
        && (lower.contains("connect") || lower.contains("refused") || lower.contains("failed"))
    {
        return format!("Could not reach Ollama at {base_url}. Make sure Ollama is running.");
    }
    if lower.contains("api key is required") {
        return "An API key is required for this provider.".to_string();
    }
    raw.chars().take(240).collect()
}

async fn test_settings_handler(
    State(state): State<AppState>,
    Json(req): Json<TestConnectionRequest>,
) -> Result<Json<TestConnectionResponse>, ApiError> {
    let mut effective = state.settings.read().await.clone();
    effective.apply_update(SettingsUpdate {
        notes_dir: None,
        chat: req.chat,
        embedding: req.embedding,
    });

    match req.target.as_str() {
        "chat" => {
            let prompt = vec![Message::user("Reply with ok.")];
            let res = tokio::time::timeout(Duration::from_secs(20), async {
                let mut stream = state
                    .llm
                    .stream_chat(&effective.chat, &prompt, &[])
                    .await?;
                while let Some(item) = stream.next().await {
                    match item? {
                        StreamChunk::Delta(_)
                        | StreamChunk::ToolCall(_)
                        | StreamChunk::Done => return Ok::<(), anyhow::Error>(()),
                    }
                }
                Ok(())
            })
            .await;

            match res {
                Ok(Ok(())) => Ok(Json(TestConnectionResponse {
                    ok: true,
                    message: format!("Connected to {}.", effective.chat.model),
                })),
                Ok(Err(err)) => Ok(Json(TestConnectionResponse {
                    ok: false,
                    message: friendly_provider_error(&err.to_string(), &effective.chat.base_url),
                })),
                Err(_) => Ok(Json(TestConnectionResponse {
                    ok: false,
                    message: "Connection timed out after 20 seconds.".to_string(),
                })),
            }
        }
        "embedding" => {
            if effective.embedding.provider == EmbeddingProviderKind::None {
                return Ok(Json(TestConnectionResponse {
                    ok: true,
                    message: "Built-in offline search is active (no API key needed).".to_string(),
                }));
            }
            let inputs = vec!["connection test".to_string()];
            let res = tokio::time::timeout(
                Duration::from_secs(20),
                state.embedder.embed(&effective.embedding, &inputs),
            )
            .await;

            match res {
                Ok(Ok(vecs)) => {
                    let dims = vecs.first().map_or(0, Vec::len);
                    Ok(Json(TestConnectionResponse {
                        ok: true,
                        message: format!(
                            "Connected to {} ({dims}-dim embeddings).",
                            effective.embedding.model
                        ),
                    }))
                }
                Ok(Err(err)) => Ok(Json(TestConnectionResponse {
                    ok: false,
                    message: friendly_provider_error(
                        &err.to_string(),
                        &effective.embedding.base_url,
                    ),
                })),
                Err(_) => Ok(Json(TestConnectionResponse {
                    ok: false,
                    message: "Embedding connection timed out after 20 seconds.".to_string(),
                })),
            }
        }
        _ => Err(ApiError::bad_request(
            "target must be 'chat' or 'embedding'",
        )),
    }
}

async fn put_settings(
    State(state): State<AppState>,
    Json(update): Json<SettingsUpdate>,
) -> Result<Json<PublicSettings>, ApiError> {
    if let Some(ref raw_dir) = update.notes_dir {
        let trimmed = raw_dir.trim();
        if !trimmed.is_empty() {
            let path = PathBuf::from(trimmed);
            tokio::task::spawn_blocking(move || notes::validate_notes_dir(&path))
                .await
                .map_err(|e| ApiError::internal(e.to_string()))??;
        }
    }

    let (public, notes_dir) = {
        let mut guard = state.settings.write().await;
        let mut next = guard.clone();
        next.apply_update(update);
        state
            .settings_store
            .save(&next)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        *guard = next;
        (guard.to_public(), guard.notes_dir.clone())
    };

    if let Some(dir) = notes_dir {
        reindex_and_embed(&state, dir).await?;
    }

    Ok(Json(public))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "marginalia-api-{}-{}",
            name,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    async fn spawn_test_server(data_dir: &std::path::Path) -> String {
        let state = AppState::from_data_dir(data_dir).unwrap();
        let router = build_router(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn settings_and_notes_endpoints_work_over_http() {
        let base = temp_dir("m1-http");
        let data_dir = base.join("data");
        let vault_dir = base.join("vault");
        let outside_file = base.join("outside.md");
        std::fs::create_dir_all(vault_dir.join("sub")).unwrap();
        std::fs::write(&outside_file, "# Outside\nSecret").unwrap();
        std::fs::write(vault_dir.join("sub/hello.md"), "# Hello\nWorld").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside_file, vault_dir.join("link.md")).unwrap();

        let url = spawn_test_server(&data_dir).await;
        let client = reqwest::Client::new();

        // Health
        let res = client.get(format!("{url}/api/health")).send().await.unwrap();
        assert_eq!(res.status(), 200);

        // Unconfigured notes returns configured: false
        let res = client.get(format!("{url}/api/notes")).send().await.unwrap();
        assert_eq!(res.status(), 200);
        let body: serde_json::Value = res.json().await.unwrap();
        assert_eq!(body["configured"], false);

        // Configure vault + separate chat & embedding keys
        let res = client
            .put(format!("{url}/api/settings"))
            .json(&serde_json::json!({
                "notes_dir": vault_dir.to_string_lossy(),
                "chat": {
                    "provider": "openai_compatible",
                    "base_url": "https://api.openai.com/v1",
                    "model": "gpt-4o-mini",
                    "api_key": "chat-key-never-expose"
                },
                "embedding": {
                    "provider": "openai_compatible",
                    "base_url": "https://embed.example/v1",
                    "model": "text-embedding-3-small",
                    "api_key": "embed-key-never-expose"
                }
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 200);
        let settings_text = res.text().await.unwrap();
        assert!(!settings_text.contains("chat-key-never-expose"));
        assert!(!settings_text.contains("embed-key-never-expose"));

        // GET /api/settings never leaks keys
        let get_res = client
            .get(format!("{url}/api/settings"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(!get_res.contains("chat-key-never-expose"));
        assert!(!get_res.contains("embed-key-never-expose"));

        // List notes
        let list_json: serde_json::Value = client
            .get(format!("{url}/api/notes"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(list_json["configured"], true);
        assert_eq!(list_json["notes"].as_array().unwrap().len(), 1);
        assert_eq!(list_json["notes"][0]["id"], "sub/hello.md");

        // Read valid nested note
        let doc_res = client
            .get(format!("{url}/api/notes/sub/hello.md"))
            .send()
            .await
            .unwrap();
        assert_eq!(doc_res.status(), 200);
        let doc_json: serde_json::Value = doc_res.json().await.unwrap();
        assert_eq!(doc_json["title"], "Hello");

        // Reject non-.md, hidden, traversal, and symlink
        let non_md = client
            .get(format!("{url}/api/notes/plain.txt"))
            .send()
            .await
            .unwrap();
        assert_eq!(non_md.status(), 400);

        let hidden = client
            .get(format!("{url}/api/notes/.git/ignored.md"))
            .send()
            .await
            .unwrap();
        assert_eq!(hidden.status(), 400);

        let trav = client
            .get(format!("{url}/api/notes/sub/%2e%2e/%2e%2e/outside.md"))
            .send()
            .await
            .unwrap();
        assert!(trav.status() == 400 || trav.status() == 404);
        assert!(!trav.text().await.unwrap().contains("Secret"));

        #[cfg(unix)]
        {
            let sym = client
                .get(format!("{url}/api/notes/link.md"))
                .send()
                .await
                .unwrap();
            assert_eq!(sym.status(), 400);
        }

        // Search works immediately after put_settings triggered reindex
        let search_json: serde_json::Value = client
            .get(format!("{url}/api/search?q=World"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(search_json["hits"].as_array().unwrap().len(), 1);
        assert_eq!(search_json["hits"][0]["note_id"], "sub/hello.md");

        // Explicit reindex skips unchanged note
        let reindex_json: serde_json::Value = client
            .post(format!("{url}/api/reindex"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reindex_json["indexed"], 0);
        assert_eq!(reindex_json["skipped"], 1);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn serves_spa_static_index_on_fallback() {
        let base = temp_dir("spa-static");
        let data_dir = base.join("data");
        let dist_dir = base.join("dist");
        std::fs::create_dir_all(&dist_dir).unwrap();
        std::fs::write(
            dist_dir.join("index.html"),
            "<!doctype html><html><body>Marginalia SPA</body></html>",
        )
        .unwrap();

        let state = AppState::from_data_dir(&data_dir).unwrap();
        let router = build_router_with_static_dir(state, dist_dir);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });

        let client = reqwest::Client::new();
        let root_res = client.get(format!("http://{addr}/")).send().await.unwrap();
        assert_eq!(root_res.status(), 200);
        assert!(root_res.text().await.unwrap().contains("Marginalia SPA"));

        let health_res = client
            .get(format!("http://{addr}/api/health"))
            .send()
            .await
            .unwrap();
        assert_eq!(health_res.status(), 200);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn create_update_conflict_and_delete_notes_over_http() {
        let base = temp_dir("note-crud-http");
        let data_dir = base.join("data");
        let vault_dir = base.join("vault");
        std::fs::create_dir_all(&vault_dir).unwrap();

        let url = spawn_test_server(&data_dir).await;
        let client = reqwest::Client::new();

        client
            .put(format!("{url}/api/settings"))
            .json(&serde_json::json!({
                "notes_dir": vault_dir.to_string_lossy()
            }))
            .send()
            .await
            .unwrap();

        // Create note -> 201 and immediately searchable
        let create_res = client
            .post(format!("{url}/api/notes"))
            .json(&serde_json::json!({
                "id": "rust/traits.md",
                "content": "# Traits\n\n## Coherence\nOrphan rule prevents conflicting impls.\n"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(create_res.status(), 201);
        let created: serde_json::Value = create_res.json().await.unwrap();
        let hash1 = created["content_hash"].as_str().unwrap().to_string();

        let search1: serde_json::Value = client
            .get(format!("{url}/api/search?q=Orphan"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(search1["hits"].as_array().unwrap().len(), 1);

        // Update with valid expected_hash -> 200 and index refreshed
        let update_res = client
            .put(format!("{url}/api/notes/rust/traits.md"))
            .json(&serde_json::json!({
                "content": "# Traits\n\n## Blanket Impls\nGeneric impls apply to all matching types.\n",
                "expected_hash": hash1
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(update_res.status(), 200);

        let search_old: serde_json::Value = client
            .get(format!("{url}/api/search?q=Orphan"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(search_old["hits"].as_array().unwrap().is_empty());

        let search_new: serde_json::Value = client
            .get(format!("{url}/api/search?q=Blanket"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(search_new["hits"].as_array().unwrap().len(), 1);

        // Stale expected_hash -> 409 Conflict
        let conflict_res = client
            .put(format!("{url}/api/notes/rust/traits.md"))
            .json(&serde_json::json!({
                "content": "# Stale",
                "expected_hash": hash1
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(conflict_res.status(), 409);

        // Traversal write -> 400 Bad Request
        let bad_res = client
            .post(format!("{url}/api/notes"))
            .json(&serde_json::json!({
                "id": "../outside.md",
                "content": "bad"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_res.status(), 400);

        // Delete -> 200 and removed from search
        let del_res = client
            .delete(format!("{url}/api/notes/rust/traits.md"))
            .send()
            .await
            .unwrap();
        assert_eq!(del_res.status(), 200);

        let search_after_del: serde_json::Value = client
            .get(format!("{url}/api/search?q=Blanket"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(search_after_del["hits"].as_array().unwrap().is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn cors_allows_tauri_and_test_endpoint_checks_providers() {
        struct StubLlm;
        impl LlmClient for StubLlm {
            fn stream_chat<'a>(
                &'a self,
                config: &'a crate::settings::ChatProviderConfig,
                _messages: &'a [Message],
                _tools: &'a [crate::llm::ToolDef],
            ) -> crate::llm::BoxFuture<'a, anyhow::Result<crate::llm::LlmStream>> {
                let model = config.model.clone();
                Box::pin(async move {
                    if model == "bad-key" {
                        return Err(anyhow::anyhow!("chat provider returned HTTP 401: bad key"));
                    }
                    let s = futures_util::stream::iter([
                        Ok(StreamChunk::Delta("ok".into())),
                        Ok(StreamChunk::Done),
                    ]);
                    Ok(Box::pin(s) as crate::llm::LlmStream)
                })
            }
        }

        struct StubEmbedder;
        impl EmbeddingClient for StubEmbedder {
            fn embed<'a>(
                &'a self,
                _config: &'a crate::settings::EmbeddingProviderConfig,
                _inputs: &'a [String],
            ) -> crate::llm::BoxFuture<'a, anyhow::Result<Vec<Vec<f32>>>> {
                Box::pin(async move { Ok(vec![vec![0.1, 0.2, 0.3]]) })
            }
        }

        let base = temp_dir("cors-and-test");
        let state = AppState::from_data_dir_with_clients(
            &base,
            Arc::new(StubLlm),
            Arc::new(StubEmbedder),
        )
        .unwrap();
        let router = build_router(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        let url = format!("http://{addr}");
        let client = reqwest::Client::new();

        // CORS allows tauri://localhost
        let tauri_res = client
            .get(format!("{url}/api/health"))
            .header("Origin", "tauri://localhost")
            .send()
            .await
            .unwrap();
        assert_eq!(
            tauri_res
                .headers()
                .get("access-control-allow-origin")
                .and_then(|v| v.to_str().ok()),
            Some("tauri://localhost")
        );

        // CORS blocks external origin
        let evil_res = client
            .get(format!("{url}/api/health"))
            .header("Origin", "https://evil.example")
            .send()
            .await
            .unwrap();
        assert!(evil_res.headers().get("access-control-allow-origin").is_none());

        // Test chat success
        let ok_chat: serde_json::Value = client
            .post(format!("{url}/api/settings/test"))
            .json(&serde_json::json!({
                "target": "chat",
                "chat": { "model": "gpt-4o-mini" }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ok_chat["ok"], true);

        // Test chat friendly 401 message
        let bad_chat: serde_json::Value = client
            .post(format!("{url}/api/settings/test"))
            .json(&serde_json::json!({
                "target": "chat",
                "chat": { "model": "bad-key" }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(bad_chat["ok"], false);
        assert!(bad_chat["message"]
            .as_str()
            .unwrap()
            .contains("API key was rejected"));

        // Test embedding success
        let ok_emb: serde_json::Value = client
            .post(format!("{url}/api/settings/test"))
            .json(&serde_json::json!({
                "target": "embedding",
                "embedding": {
                    "provider": "openai_compatible",
                    "base_url": "https://api.openai.com/v1",
                    "model": "text-embedding-3-small"
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(ok_emb["ok"], true);
        assert!(ok_emb["message"].as_str().unwrap().contains("3-dim"));

        let _ = std::fs::remove_dir_all(&base);
    }
}
