//! 문서 적재: 파싱 → 조각 나누기 → 임베딩 → DB 저장. 진행 상태는 rag.ingest_job 에 남긴다.
use std::collections::HashMap;
use std::time::Duration;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use sqlx::Row;

use super::chunker::{self, Chunk};
use super::parsers::{self, ParseError, Parsed};
use crate::gateway::GatewayError;
use crate::{db, AnyError, AppState};

const EMBED_BATCH: usize = 32;

/// 올릴 수 있는 파일 확장자 → 문서 종류.
pub fn upload_type(file_name: &str) -> Option<&'static str> {
    let lower = file_name.to_lowercase();
    match lower.rsplit('.').next()? {
        "md" | "markdown" => Some("markdown"),
        "txt" => Some("text"),
        "pdf" => Some("pdf"),
        _ => None,
    }
}

/// 임베딩에 넣는 글. 조각 본문만으로는 맥락이 빠지므로 문서 제목과 제목 경로를 앞에 붙인다.
pub fn embedding_input(title: &str, heading_path: &[String], content: &str) -> String {
    let mut head = vec![title.to_string()];
    head.extend(heading_path.iter().cloned());
    format!("{}\n\n{}", head.join(" > "), content)
}

/// 적재 작업을 등록하고 백그라운드로 실행한다. 작업 id를 바로 돌려준다.
pub async fn start(
    state: &AppState,
    source_type: &str,
    source_uri: &str,
    data: Option<Vec<u8>>,
    extra_meta: Map<String, Value>,
) -> Result<i64, sqlx::Error> {
    let job_id: i64 = sqlx::query_scalar(
        "INSERT INTO rag.ingest_job (source_type, source_uri, chunk_profile_id) \
         VALUES ($1, $2, (SELECT id FROM rag.chunk_profile WHERE is_active)) RETURNING id",
    )
    .bind(source_type)
    .bind(source_uri)
    .fetch_one(&state.pool)
    .await?;

    let (state, source_type, source_uri) = (state.clone(), source_type.to_string(), source_uri.to_string());
    tokio::spawn(async move {
        if let Err(error) = run(&state, job_id, source_type, source_uri, data, extra_meta).await {
            // 어떤 실패든 작업 기록에 남긴다(재처리 판단 근거). 사용자에게 보여줄 수 있는 사유는 그대로 적는다.
            let message = if error.is::<ParseError>() || error.is::<GatewayError>() {
                error.to_string()
            } else {
                format!("적재 오류: {error}")
            };
            let message: String = message.chars().take(2000).collect();
            let _ = sqlx::query(
                "UPDATE rag.ingest_job SET status = 'failed', error = $1, finished_at = now() WHERE id = $2",
            )
            .bind(message)
            .bind(job_id)
            .execute(&state.pool)
            .await;
        }
    });
    Ok(job_id)
}

pub struct JobState {
    pub status: String,
    pub document_id: Option<i64>,
    pub chunk_count: Option<i32>,
    pub error: Option<String>,
}

/// 적재 작업이 끝날 때까지 기다렸다가 상태를 돌려준다(시간이 지나도 진행 중이면 그 상태 그대로).
pub async fn wait(state: &AppState, job_id: i64, timeout: Duration) -> Result<JobState, sqlx::Error> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let row = sqlx::query("SELECT status, document_id, chunk_count, error FROM rag.ingest_job WHERE id = $1")
            .bind(job_id)
            .fetch_one(&state.pool)
            .await?;
        let job = JobState {
            status: row.get("status"),
            document_id: row.get("document_id"),
            chunk_count: row.get("chunk_count"),
            error: row.get("error"),
        };
        if job.status != "running" || tokio::time::Instant::now() >= deadline {
            return Ok(job);
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

fn parse(source_type: &str, source_uri: &str, data: &[u8], charset: Option<&str>) -> Result<Parsed, ParseError> {
    let name = source_uri.split("://").last().unwrap_or(source_uri).rsplit('/').next().unwrap_or(source_uri);
    let name = if name.is_empty() { source_uri } else { name };
    match source_type {
        "pdf" => parsers::parse_pdf(data, name),
        "web" => parsers::parse_html(&parsers::decode_text(data, charset), source_uri),
        _ => parsers::parse_markdown(&parsers::decode_text(data, None), name, source_type == "markdown"),
    }
}

/// 바이트 위치들을 글자 위치로 바꾼다(DB의 substr 같은 함수는 글자 단위라서).
fn char_positions(raw: &str, positions: &[usize]) -> HashMap<usize, i32> {
    let mut wanted: Vec<usize> = positions.to_vec();
    wanted.sort_unstable();
    wanted.dedup();
    let mut map = HashMap::new();
    let mut next = wanted.into_iter().peekable();
    for (char_index, (byte_index, _)) in raw.char_indices().enumerate() {
        while next.peek().is_some_and(|p| *p <= byte_index) {
            map.insert(next.next().unwrap(), char_index as i32);
        }
    }
    let total = raw.chars().count() as i32;
    for rest in next {
        map.insert(rest, total);
    }
    map
}

async fn run(
    state: &AppState,
    job_id: i64,
    mut source_type: String,
    mut source_uri: String,
    data: Option<Vec<u8>>,
    extra_meta: Map<String, Value>,
) -> Result<(), AnyError> {
    let pool = &state.pool;
    let mut charset: Option<String> = None;
    let data = if source_type == "web" {
        let fetched =
            parsers::fetch_url(&source_uri, state.settings.max_upload_bytes, state.settings.allow_private_urls).await?;
        source_uri = fetched.url;
        charset = fetched.charset;
        match fetched.content_type.as_str() {
            "application/pdf" => source_type = "pdf".into(),
            "text/html" | "application/xhtml+xml" | "" => {}
            other => return Err(ParseError(format!("지원하지 않는 형식: {other}")).into()),
        }
        fetched.body
    } else {
        data.ok_or_else(|| ParseError("파일 내용 없음".into()))?
    };

    let profile = sqlx::query(
        "SELECT p.id, p.max_tokens, p.overlap_tokens FROM rag.ingest_job j \
         JOIN rag.chunk_profile p ON p.id = j.chunk_profile_id WHERE j.id = $1",
    )
    .bind(job_id)
    .fetch_one(pool)
    .await?;
    let (profile_id, max_tokens, overlap_tokens): (i32, i32, i32) =
        (profile.get("id"), profile.get("max_tokens"), profile.get("overlap_tokens"));
    let model = sqlx::query("SELECT id, name FROM rag.embedding_model ORDER BY id LIMIT 1").fetch_one(pool).await?;
    let (model_id, model_name): (i16, String) = (model.get("id"), model.get("name"));

    // 파싱과 조각 나누기는 CPU 작업이라 별도 스레드에서 돈다.
    let tokens = state.tokens.clone();
    let (parse_type, parse_uri) = (source_type.clone(), source_uri.clone());
    let (mut parsed, chunks): (Parsed, Vec<Chunk>) = tokio::task::spawn_blocking(move || {
        let parsed = parse(&parse_type, &parse_uri, &data, charset.as_deref())?;
        let chunks =
            chunker::build_chunks(&tokens, &parsed.raw_text, &parsed.blocks, max_tokens as usize, overlap_tokens as usize);
        Ok::<_, ParseError>((parsed, chunks))
    })
    .await??;
    parsed.meta.extend(extra_meta); // 예: 에이전트가 넣은 문서 표시
    let content_hash = hex::encode(Sha256::digest(parsed.raw_text.as_bytes()));

    let current = sqlx::query("SELECT id, content_hash FROM rag.document WHERE source_uri = $1 AND is_current")
        .bind(&source_uri)
        .fetch_optional(pool)
        .await?;
    let same_content = current.as_ref().filter(|row| row.get::<String, _>("content_hash") == content_hash);
    if let Some(row) = same_content {
        let document_id: i64 = row.get("id");
        let existing: i64 =
            sqlx::query_scalar("SELECT count(*) FROM rag.chunk WHERE document_id = $1 AND chunk_profile_id = $2")
                .bind(document_id)
                .bind(profile_id)
                .fetch_one(pool)
                .await?;
        if existing > 0 {
            // 내용이 같고 이미 적재됨 → 건너뜀
            sqlx::query(
                "UPDATE rag.ingest_job SET status = 'skipped', document_id = $1, chunk_count = $2, \
                 finished_at = now() WHERE id = $3",
            )
            .bind(document_id)
            .bind(existing as i32)
            .bind(job_id)
            .execute(pool)
            .await?;
            return Ok(());
        }
    }
    if chunks.is_empty() {
        return Err(ParseError("조각 없음".into()).into());
    }

    let mut embeddings: Vec<Vec<f32>> = Vec::with_capacity(chunks.len());
    for batch in chunks.chunks(EMBED_BATCH) {
        let inputs: Vec<String> =
            batch.iter().map(|c| embedding_input(&parsed.title, &c.heading_path, &c.content)).collect();
        embeddings.extend(state.gateway.embed(&model_name, &inputs).await?);
    }

    let positions: Vec<usize> = chunks.iter().flat_map(|c| [c.start, c.end]).collect();
    let chars = char_positions(&parsed.raw_text, &positions);

    let mut tx = pool.begin().await?;
    let document_id: i64 = match same_content {
        Some(row) => row.get("id"), // 같은 문서를 다른 조각 설정으로 다시 나눈 경우
        None => {
            if let Some(row) = &current {
                // 내용이 바뀜 → 예전 판은 검색에서 빼고 새 판을 만든다
                sqlx::query("UPDATE rag.document SET is_current = false WHERE id = $1")
                    .bind(row.get::<i64, _>("id"))
                    .execute(&mut *tx)
                    .await?;
            }
            let title: String = parsed.title.chars().take(500).collect();
            sqlx::query_scalar(
                "INSERT INTO rag.document (source_type, source_uri, version, title, content_hash, raw_text, meta) \
                 VALUES ($1, $2, (SELECT coalesce(max(version), 0) + 1 FROM rag.document WHERE source_uri = $2), \
                         $3, $4, $5, $6) RETURNING id",
            )
            .bind(&source_type)
            .bind(&source_uri)
            .bind(title)
            .bind(&content_hash)
            .bind(&parsed.raw_text)
            .bind(Value::Object(parsed.meta.clone()))
            .fetch_one(&mut *tx)
            .await?
        }
    };
    for (chunk, embedding) in chunks.iter().zip(&embeddings) {
        sqlx::query(
            "INSERT INTO rag.chunk (document_id, chunk_profile_id, seq, heading_path, page_from, page_to, \
             char_start, char_end, token_count, content, embedding_model_id, embedding) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12::vector)",
        )
        .bind(document_id)
        .bind(profile_id)
        .bind(chunk.seq)
        .bind(&chunk.heading_path)
        .bind(chunk.page_from)
        .bind(chunk.page_to)
        .bind(chars[&chunk.start])
        .bind(chars[&chunk.end])
        .bind(chunk.token_count)
        .bind(&chunk.content)
        .bind(model_id)
        .bind(db::vector_literal(embedding))
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE rag.ingest_job SET status = 'done', source_type = $1, source_uri = $2, document_id = $3, \
         chunk_count = $4, finished_at = now() WHERE id = $5",
    )
    .bind(&source_type)
    .bind(&source_uri)
    .bind(document_id)
    .bind(chunks.len() as i32)
    .bind(job_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
