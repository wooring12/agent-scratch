//! HTTP API. 관제 웹과 터미널 명령창은 이 API만 부른다(DB에 직접 붙지 않는다).
use std::collections::HashMap;
use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::Stream;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::ingest::service as ingest;
use crate::{agent, db, search, AppState};

pub fn router(state: AppState) -> Router {
    let upload_limit = state.settings.max_upload_bytes + 1024 * 1024;
    Router::new()
        .route("/api/health", get(health))
        .route("/api/config", get(config))
        .route("/api/runs", post(create_run).get(list_runs))
        .route("/api/sessions", get(list_sessions))
        .route("/api/sessions/{session_id}/runs", get(session_runs))
        .route("/api/runs/{run_id}", get(get_run))
        .route("/api/runs/{run_id}/cancel", post(cancel_run))
        .route("/api/runs/{run_id}/events", get(stream_events))
        .route("/api/events/{event_id}/hits", get(retrieval_hits))
        .route("/api/documents", get(list_documents))
        .route("/api/documents/upload", post(upload_document))
        .route("/api/documents/url", post(ingest_url))
        .route("/api/documents/{document_id}", get(get_document))
        .route("/api/documents/{document_id}/exclude", post(exclude_document))
        .route("/api/ingest-jobs", get(list_ingest_jobs))
        .route("/api/ingest-jobs/{job_id}", get(get_ingest_job))
        .route("/api/search", post(search_test))
        .layer(DefaultBodyLimit::max(upload_limit))
        .with_state(state)
}

/// 오류 응답: 상태 코드 + {"detail": "사유"}
struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"detail": self.1}))).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("DB 오류: {error}"))
    }
}

fn bad(message: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, message.into())
}

fn not_found(message: &str) -> ApiError {
    ApiError(StatusCode::NOT_FOUND, message.to_string())
}

type ApiResult = Result<Json<Value>, ApiError>;

fn limit_param(params: &HashMap<String, String>, default: i64, max: i64) -> i64 {
    params.get("limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(default).clamp(1, max)
}

/// 화면에 그대로 찍을 시각 글자를 만들 때 쓰는 시간대(서버 환경변수 TZ, 없으면 한국).
fn local_zone() -> String {
    std::env::var("TZ").ok().filter(|zone| !zone.is_empty()).unwrap_or_else(|| "Asia/Seoul".into())
}

fn run_id_param(value: &str) -> Result<Uuid, ApiError> {
    Uuid::parse_str(value).map_err(|_| not_found("없는 실행"))
}

const EVENT_COLUMNS: &str = "id, seq, step, kind, name, payload, duration_ms, created_at";

// ── 상태·설정 ──────────────────────────────────────────────────────────────────
async fn health(State(state): State<AppState>, Query(params): Query<HashMap<String, String>>) -> ApiResult {
    sqlx::query("SELECT 1").execute(&state.pool).await?;
    // busy = 지금 돌고 있는 에이전트 실행 + 문서 적재 수. 자동 빌드(dev/watch.sh)가 0이 될 때까지 서버 교체를 미룬다.
    let ingesting: i64 = sqlx::query_scalar("SELECT count(*) FROM rag.ingest_job WHERE status = 'running'")
        .fetch_one(&state.pool)
        .await?;
    let busy = state.running.lock().await.len() as i64 + ingesting;
    let mut out = json!({"db": "ok", "busy": busy});
    if params.get("deep").is_some_and(|v| v == "true" || v == "1") {
        match state.gateway.list_models().await {
            Ok(models) => {
                out["gateway"] = json!("ok");
                out["models"] = json!(models);
            }
            Err(error) => out["gateway"] = json!(error.0),
        }
    }
    Ok(Json(out))
}

async fn config(State(state): State<AppState>) -> ApiResult {
    let one = |table: &'static str, tail: &'static str| {
        let pool = state.pool.clone();
        async move {
            sqlx::query_scalar::<_, Value>(db::row_sql(&format!("SELECT * FROM {table} {tail}"))).fetch_one(&pool).await
        }
    };
    Ok(Json(json!({
        "agent_profile": one("trace.agent_profile", "WHERE is_active").await?,
        "search_profile": one("rag.search_profile", "WHERE is_active").await?,
        "chunk_profile": one("rag.chunk_profile", "WHERE is_active").await?,
        "embedding_model": one("rag.embedding_model", "ORDER BY id LIMIT 1").await?,
        "agent_models": state.settings.agent_models,
        "tools": state.tools.definitions(),
    })))
}

// ── 에이전트 실행 ──────────────────────────────────────────────────────────────
#[derive(Deserialize)]
struct RunCreate {
    question: String,
    model: Option<String>,
    session_id: Option<String>, // 없으면 새 세션을 만든다
}

async fn create_run(State(state): State<AppState>, Json(body): Json<RunCreate>) -> Result<Response, ApiError> {
    let question = body.question.trim().to_string();
    if question.is_empty() || question.chars().count() > 4000 {
        return Err(bad("질문은 1~4000자"));
    }
    if let Some(model) = &body.model {
        if !state.settings.agent_models.contains(model) {
            return Err(bad(format!("허용 모델 아님: {model}")));
        }
    }
    // 세션: 이어갈 세션이 오면 확인하고, 없으면 이 질문으로 새 세션을 만든다.
    let session_id = match body.session_id.as_deref().filter(|s| !s.is_empty()) {
        Some(given) => {
            let session_id = Uuid::parse_str(given).map_err(|_| not_found("없는 세션"))?;
            let exists: Option<i32> = sqlx::query_scalar("SELECT 1 FROM trace.session WHERE id = $1")
                .bind(session_id)
                .fetch_optional(&state.pool)
                .await?;
            if exists.is_none() {
                return Err(not_found("없는 세션"));
            }
            // 같은 세션에서 두 실행이 동시에 돌면 대화 순서가 꼬인다.
            let busy: i64 =
                sqlx::query_scalar("SELECT count(*) FROM trace.run WHERE session_id = $1 AND status = 'running'")
                    .bind(session_id)
                    .fetch_one(&state.pool)
                    .await?;
            if busy > 0 {
                return Err(ApiError(StatusCode::CONFLICT, "이 세션에 실행 중인 작업 있음".into()));
            }
            session_id
        }
        None => {
            let title: String = question.chars().take(80).collect();
            sqlx::query_scalar("INSERT INTO trace.session (title) VALUES ($1) RETURNING id")
                .bind(title)
                .fetch_one(&state.pool)
                .await?
        }
    };
    let run_id = agent::start(&state, question, body.model, session_id).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"run_id": run_id, "session_id": session_id}))).into_response())
}

async fn list_runs(State(state): State<AppState>, Query(params): Query<HashMap<String, String>>) -> ApiResult {
    let rows = sqlx::query_scalar::<_, Value>(db::rows_sql(
        "SELECT r.id, r.question, r.model, r.status, r.step_count, r.input_tokens, r.output_tokens, r.started_at, \
         r.finished_at, r.error, r.session_id, to_char(r.started_at AT TIME ZONE $2, 'MM-DD HH24:MI') AS started_label, \
         CASE WHEN r.session_id IS NOT NULL THEN \
              (SELECT count(*) FROM trace.run p WHERE p.session_id = r.session_id AND p.started_at <= r.started_at) \
         END AS session_turn, \
         (SELECT count(*) FROM trace.event e WHERE e.run_id = r.id AND e.kind = 'tool_call') AS tool_calls \
         FROM trace.run r ORDER BY r.started_at DESC LIMIT $1",
    ))
    .bind(limit_param(&params, 50, 200))
    .bind(local_zone())
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(rows))
}

/// 세션 목록(최근에 쓴 순). 명령창의 /resume 이 이 목록에서 이어갈 세션을 고른다.
async fn list_sessions(State(state): State<AppState>, Query(params): Query<HashMap<String, String>>) -> ApiResult {
    let rows = sqlx::query_scalar::<_, Value>(db::rows_sql(
        "SELECT s.id, s.created_at, t.turns, t.done_turns, t.last_at, \
         to_char(t.last_at AT TIME ZONE $2, 'MM-DD HH24:MI') AS last_label, \
         (SELECT question FROM trace.run f WHERE f.session_id = s.id ORDER BY f.started_at LIMIT 1) AS first_question, \
         (SELECT question FROM trace.run l WHERE l.session_id = s.id ORDER BY l.started_at DESC LIMIT 1) AS last_question \
         FROM trace.session s \
         JOIN (SELECT session_id, count(*) AS turns, count(*) FILTER (WHERE status = 'done') AS done_turns, \
                      max(started_at) AS last_at FROM trace.run WHERE session_id IS NOT NULL GROUP BY session_id) t \
           ON t.session_id = s.id \
         ORDER BY t.last_at DESC LIMIT $1",
    ))
    .bind(limit_param(&params, 30, 200))
    .bind(local_zone())
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(rows))
}

/// 한 세션의 실행들(오래된 것부터): 질문·답·상태. 세션을 이어갈 때 지난 대화를 다시 보여 주는 데 쓴다.
async fn session_runs(State(state): State<AppState>, Path(session_id): Path<String>) -> ApiResult {
    let session_id = Uuid::parse_str(&session_id).map_err(|_| not_found("없는 세션"))?;
    let rows = sqlx::query_scalar::<_, Value>(db::rows_sql(
        "SELECT r.id, r.question, r.answer, r.status, r.error, r.step_count, r.started_at \
         FROM trace.run r WHERE r.session_id = $1 ORDER BY r.started_at",
    ))
    .bind(session_id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(rows))
}

async fn get_run(State(state): State<AppState>, Path(run_id): Path<String>) -> ApiResult {
    let run_id = run_id_param(&run_id)?;
    // messages(세션용 대화 사본)는 이벤트에 같은 내용이 있어 화면에는 보내지 않는다.
    let run = sqlx::query_scalar::<_, Value>(db::row_sql(
        "SELECT r.id, r.question, r.model, r.status, r.answer, r.error, r.step_count, r.input_tokens, \
         r.output_tokens, r.started_at, r.finished_at, r.session_id, \
         CASE WHEN r.session_id IS NOT NULL THEN \
              (SELECT count(*) FROM trace.run p WHERE p.session_id = r.session_id AND p.started_at <= r.started_at) \
         END AS session_turn FROM trace.run r WHERE r.id = $1",
    ))
        .bind(run_id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or_else(|| not_found("없는 실행"))?;
    let events = sqlx::query_scalar::<_, Value>(db::rows_sql(&format!(
        "SELECT {EVENT_COLUMNS} FROM trace.event WHERE run_id = $1 ORDER BY seq"
    )))
    .bind(run_id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({"run": run, "events": events})))
}

async fn cancel_run(State(state): State<AppState>, Path(run_id): Path<String>) -> ApiResult {
    Ok(Json(json!({"cancelled": agent::cancel(&state, run_id_param(&run_id)?).await})))
}

/// 실행의 이벤트를 순서대로 흘려보낸다(SSE). after 다음 순번부터 보내고, 실행이 끝나면 end 를 보낸다.
async fn stream_events(
    State(state): State<AppState>,
    Path(run_id): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let run_id = run_id_param(&run_id)?;
    let exists: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM trace.run WHERE id = $1").bind(run_id).fetch_optional(&state.pool).await?;
    if exists.is_none() {
        return Err(not_found("없는 실행"));
    }
    let mut last: i32 = params.get("after").and_then(|v| v.parse().ok()).unwrap_or(0);

    let stream = async_stream::stream! {
        let mut signals = state.hub.subscribe(); // 먼저 구독하고 나서 읽어야 그 사이 이벤트를 놓치지 않는다
        loop {
            let rows = sqlx::query_scalar::<_, Value>(db::row_sql(&format!(
                "SELECT {EVENT_COLUMNS} FROM trace.event WHERE run_id = $1 AND seq > $2 ORDER BY seq"
            )))
            .bind(run_id)
            .bind(last)
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default();
            let got_rows = !rows.is_empty();
            for row in rows {
                last = row["seq"].as_i64().unwrap_or(last as i64) as i32;
                yield Ok(Event::default().id(last.to_string()).event("trace").data(row.to_string()));
            }
            let status: String = sqlx::query_scalar("SELECT status FROM trace.run WHERE id = $1")
                .bind(run_id)
                .fetch_one(&state.pool)
                .await
                .unwrap_or_else(|_| "failed".to_string());
            if status != "running" && !got_rows {
                yield Ok(Event::default().event("end").data(json!({"status": status}).to_string()));
                break;
            }
            if got_rows {
                continue; // 방금 읽은 사이에 더 들어왔는지 한 번 더 확인
            }
            // 이 실행의 새 이벤트 신호를 기다린다(15초마다 한 번은 직접 확인).
            let wait = async {
                loop {
                    match signals.recv().await {
                        Ok(id) if id == run_id => break,
                        Ok(_) => continue,
                        Err(_) => break,
                    }
                }
            };
            let _ = tokio::time::timeout(Duration::from_secs(15), wait).await;
        }
    };
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

/// 검색 이벤트 하나의 후보 조각과 단계별 순위·점수.
async fn retrieval_hits(State(state): State<AppState>, Path(event_id): Path<i64>) -> ApiResult {
    let rows = sqlx::query_scalar::<_, Value>(db::rows_sql(
        "SELECT h.chunk_id, h.vector_rank, h.vector_score, h.keyword_rank, h.keyword_score, h.fused_score, \
         h.rerank_score, h.final_rank, c.document_id, d.title, c.heading_path, c.page_from, c.page_to, \
         c.token_count, c.content FROM trace.retrieval_hit h JOIN rag.chunk c ON c.id = h.chunk_id \
         JOIN rag.document d ON d.id = c.document_id WHERE h.event_id = $1 \
         ORDER BY h.final_rank NULLS LAST, h.rerank_score DESC NULLS LAST, h.fused_score DESC",
    ))
    .bind(event_id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(rows))
}

// ── 문서 ───────────────────────────────────────────────────────────────────────
async fn upload_document(State(state): State<AppState>, mut multipart: Multipart) -> Result<Response, ApiError> {
    while let Some(field) = multipart.next_field().await.map_err(|e| bad(format!("업로드 형식 오류: {e}")))? {
        if field.name() != Some("file") {
            continue;
        }
        // 경로가 섞여 와도 파일 이름만 쓴다.
        let name = field.file_name().unwrap_or("").replace('\\', "/");
        let name = name.rsplit('/').next().unwrap_or("").to_string();
        let source_type = ingest::upload_type(&name).ok_or_else(|| bad("지원 형식: .md .markdown .txt .pdf"))?;
        let data = field.bytes().await.map_err(|_| ApiError(StatusCode::PAYLOAD_TOO_LARGE, "파일 크기 초과".into()))?;
        if data.len() > state.settings.max_upload_bytes {
            return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE, "파일 크기 초과".into()));
        }
        if data.is_empty() {
            return Err(bad("빈 파일"));
        }
        let job_id =
            ingest::start(&state, source_type, &format!("upload://{name}"), Some(data.to_vec()), Map::new()).await?;
        return Ok((StatusCode::ACCEPTED, Json(json!({"job_id": job_id}))).into_response());
    }
    Err(bad("file 항목 없음"))
}

#[derive(Deserialize)]
struct UrlIngest {
    url: String,
}

async fn ingest_url(State(state): State<AppState>, Json(body): Json<UrlIngest>) -> Result<Response, ApiError> {
    let url = body.url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.len() > 2000 {
        return Err(bad("http:// 또는 https:// 주소만 가능"));
    }
    let job_id = ingest::start(&state, "web", url, None, Map::new()).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"job_id": job_id}))).into_response())
}

async fn list_ingest_jobs(State(state): State<AppState>, Query(params): Query<HashMap<String, String>>) -> ApiResult {
    let rows = sqlx::query_scalar::<_, Value>(db::rows_sql(
        "SELECT j.id, j.source_type, j.source_uri, j.status, j.document_id, j.chunk_count, j.error, j.started_at, \
         j.finished_at, d.title FROM rag.ingest_job j LEFT JOIN rag.document d ON d.id = j.document_id \
         ORDER BY j.id DESC LIMIT $1",
    ))
    .bind(limit_param(&params, 30, 200))
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(rows))
}

async fn get_ingest_job(State(state): State<AppState>, Path(job_id): Path<i64>) -> ApiResult {
    sqlx::query_scalar::<_, Value>(db::row_sql("SELECT * FROM rag.ingest_job WHERE id = $1"))
        .bind(job_id)
        .fetch_optional(&state.pool)
        .await?
        .map(Json)
        .ok_or_else(|| not_found("없는 적재 작업"))
}

async fn list_documents(State(state): State<AppState>, Query(params): Query<HashMap<String, String>>) -> ApiResult {
    let include_old = params.get("include_old").is_some_and(|v| v == "true" || v == "1");
    let rows = sqlx::query_scalar::<_, Value>(db::rows_sql(
        "SELECT d.id, d.source_type, d.source_uri, d.version, d.is_current, d.title, length(d.raw_text) AS chars, \
         d.meta, d.created_at, count(c.id) AS chunks, coalesce(sum(c.token_count), 0) AS tokens \
         FROM rag.document d LEFT JOIN rag.chunk c ON c.document_id = d.id \
         AND c.chunk_profile_id = (SELECT id FROM rag.chunk_profile WHERE is_active) \
         WHERE d.is_current OR $1 GROUP BY d.id ORDER BY d.created_at DESC",
    ))
    .bind(include_old)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(rows))
}

async fn get_document(State(state): State<AppState>, Path(document_id): Path<i64>) -> ApiResult {
    let document = sqlx::query_scalar::<_, Value>(db::row_sql(
        "SELECT id, source_type, source_uri, version, is_current, title, length(raw_text) AS chars, meta, created_at \
         FROM rag.document WHERE id = $1",
    ))
    .bind(document_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| not_found("없는 문서"))?;
    let chunks = sqlx::query_scalar::<_, Value>(db::rows_sql(
        "SELECT c.id, c.seq, c.heading_path, c.page_from, c.page_to, c.char_start, c.char_end, c.token_count, \
         c.content FROM rag.chunk c WHERE c.document_id = $1 \
         AND c.chunk_profile_id = (SELECT id FROM rag.chunk_profile WHERE is_active) ORDER BY c.seq",
    ))
    .bind(document_id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({"document": document, "chunks": chunks})))
}

/// 문서를 검색 대상에서 뺀다(행은 남겨 과거 실행 기록의 출처가 깨지지 않게 한다).
async fn exclude_document(State(state): State<AppState>, Path(document_id): Path<i64>) -> ApiResult {
    let changed = sqlx::query("UPDATE rag.document SET is_current = false WHERE id = $1 AND is_current")
        .bind(document_id)
        .execute(&state.pool)
        .await?
        .rows_affected();
    Ok(Json(json!({"excluded": changed > 0})))
}

// ── 검색 시험(에이전트 없이 검색 단계만 확인) ──────────────────────────────────
#[derive(Deserialize)]
struct SearchBody {
    query: String,
    top_k: Option<i32>,
}

async fn search_test(State(state): State<AppState>, Json(body): Json<SearchBody>) -> ApiResult {
    let query = body.query.trim();
    if query.is_empty() || query.chars().count() > 500 {
        return Err(bad("검색어는 1~500자"));
    }
    let top_k = body.top_k.unwrap_or(5).clamp(1, 10);
    let result = search::search(&state, query, Some(top_k), None)
        .await
        .map_err(|e| ApiError(StatusCode::BAD_GATEWAY, e.to_string()))?;
    Ok(Json(json!({"query": result.query, "profile": result.profile, "timings_ms": result.timings_ms,
                   "candidates": result.merged()})))
}
