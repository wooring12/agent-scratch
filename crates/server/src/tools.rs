//! 에이전트가 쓰는 툴. 프레임워크 없이 '설명 + 입력 스키마 + 함수' 세 가지로 직접 정의한다.
//!
//! - 입력 스키마는 Rust 구조체로 쓴다. 모델에게 보낼 JSON Schema는 그 구조체에서 뽑는다(schemars).
//! - 모델이 보낸 인자(JSON 글)는 같은 구조체로 읽어 들이면서 검사한다(serde + check()).
//! - 실패(없는 툴, 잘못된 인자, 실행 오류)는 프로그램을 멈추지 않고 결과로 돌려줘서 모델이 고쳐 다시 부를 수 있게 한다.
//!
//! 원리: Registry 는 "툴 이름 → (설명, 스키마, 함수)" 사전이다.
//!       모델 응답에서 꺼낸 이름 글자로 사전을 찾아, 거기 들어 있는 함수를 부른다(call()).
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::Row;

use crate::ingest::service as ingest;
use crate::trace::Tracer;
use crate::{db, search, AppState};

/// 툴 함수가 일할 때 필요한 것들.
pub struct ToolContext {
    pub state: AppState,
    pub tracer: Arc<Tracer>,
    pub step: i32,
}

/// 툴 함수의 결과. Err 안의 글은 모델에게 그대로 알려 준다(예: 없는 문서 번호).
type ToolResult = Result<Value, String>;
type ToolFuture = Pin<Box<dyn Future<Output = ToolResult> + Send>>;

/// 입력 구조체가 갖춰야 할 것: JSON에서 읽기, 스키마 뽑기, 값 범위 검사.
pub trait ToolArgs: DeserializeOwned + JsonSchema + Send + 'static {
    fn check(&self) -> Result<(), String> {
        Ok(())
    }
}

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value, // 모델에게 보내는 입력 스키마(JSON Schema)
    run: Box<dyn Fn(Value, ToolContext) -> ToolFuture + Send + Sync>,
}

/// 툴 하나를 만든다: 이름 + 설명 + (입력 구조체 A를 받는) 함수.
/// 스키마는 A에서 자동으로 뽑고, 실행 전에 인자를 A로 읽어 검사하는 포장을 씌운다.
fn tool<A, F, Fut>(name: &'static str, description: &'static str, function: F) -> Tool
where
    A: ToolArgs,
    F: Fn(A, ToolContext) -> Fut + Send + Sync + Copy + 'static,
    Fut: Future<Output = ToolResult> + Send + 'static,
{
    let mut parameters = schemars::SchemaGenerator::default().into_root_schema_for::<A>().to_value();
    if let Some(object) = parameters.as_object_mut() {
        object.remove("$schema"); // 모델에게 쓸모없는 항목은 뺀다
        object.remove("title");
    }
    Tool {
        name,
        description,
        parameters,
        run: Box::new(move |raw, ctx| {
            Box::pin(async move {
                let args: A = serde_json::from_value(raw).map_err(|e| format!("인자 검증 실패: {e}"))?;
                args.check().map_err(|e| format!("인자 검증 실패: {e}"))?;
                function(args, ctx).await
            })
        }),
    }
}

/// 툴 사전. 이름으로 툴을 찾는다.
pub struct Registry {
    tools: HashMap<&'static str, Tool>,
    order: Vec<&'static str>, // 모델에게 보여 줄 순서
}

impl Registry {
    pub fn new() -> Self {
        let list = vec![
            tool(
                "search_docs",
                "문서 저장소에서 질문과 관련된 조각을 찾는다. 문서 내용에 근거해 답해야 할 때 먼저 쓴다. \
                 결과의 document_id와 offset은 read_document로 앞뒤 원문을 더 읽을 때 쓴다.",
                search_docs,
            ),
            tool(
                "read_document",
                "문서 원문의 일부를 글자 위치 기준으로 읽는다. 검색된 조각의 앞뒤 맥락이 더 필요할 때 쓴다.",
                read_document,
            ),
            tool(
                "list_documents",
                "저장소에 어떤 문서가 있는지 제목·종류·분량 목록을 본다. 문서 내용 검색에는 search_docs를 쓴다.",
                list_documents,
            ),
            tool(
                "run_command",
                "격리된 리눅스 작업 공간(/work)에서 bash 명령을 실행하고 종료 코드와 출력을 받는다. 계산, 파일 만들기, \
                 스크립트 실행, 텍스트 처리, 인터넷 요청(curl)이 된다. 파일은 다음 실행에도 남는다. \
                 이 시스템(Agent Scratch)의 소스와 설정은 /src 에 있고 고칠 수 있다(툴 정의: /src/crates/server/src/tools.rs). \
                 /src/crates 를 고치면 서버가 자동으로 다시 빌드하고(기록: /src/logs/build.log), 지금 실행이 끝난 뒤 새 서버로 바뀐다. \
                 Rust 빌드 도구(cargo)와 sudo 를 쓸 수 있다. 빌드처럼 오래 걸리는 명령은 timeout_s 를 늘린다(최대 900). \
                 등록된 문서 저장소는 이 공간에 없으므로 문서 질문에는 search_docs를 쓴다.",
                run_command,
            ),
            tool(
                "web_search",
                "인터넷을 검색해 제목·주소·짧은 요약 목록을 받는다. 문서 저장소에 없는 내용이나 최신 정보가 필요할 때 쓴다. \
                 요약은 일부만 담고 있으므로, 내용을 근거로 쓰려면 fetch_document로 주소를 가져온다.",
                web_search,
            ),
            tool(
                "fetch_document",
                "웹 주소의 본문을 가져와 문서 저장소에 등록한다(조각으로 나누고 임베딩까지 한다). \
                 돌려받은 document_id를 search_docs에 주면 그 문서 안에서만 찾을 수 있고, read_document로 원문을 읽을 수 있다.",
                fetch_document,
            ),
        ];
        let order = list.iter().map(|t| t.name).collect();
        let tools = list.into_iter().map(|t| (t.name, t)).collect();
        Self { tools, order }
    }

    /// 모델 요청의 tools 항목에 그대로 넣는 목록(OpenAI 호환 형식).
    pub fn definitions(&self) -> Vec<Value> {
        self.order
            .iter()
            .map(|name| {
                let t = &self.tools[name];
                json!({"type": "function",
                       "function": {"name": t.name, "description": t.description, "parameters": t.parameters}})
            })
            .collect()
    }

    pub fn names(&self) -> Vec<&'static str> {
        self.order.clone()
    }

    /// 툴 하나를 실행한다. (성공 여부, 모델에게 돌려줄 결과)를 돌려준다.
    pub async fn call(&self, name: &str, raw_arguments: Option<&str>, ctx: ToolContext) -> (bool, Value) {
        // ① 이름 글자로 사전에서 툴을 찾는다
        let Some(spec) = self.tools.get(name) else {
            return (false, json!({"error": format!("없는 툴: {name}"), "available": self.order}));
        };
        // ② 모델이 보낸 인자 글을 JSON으로 읽는다
        let arguments = match serde_json::from_str::<Value>(raw_arguments.filter(|s| !s.trim().is_empty()).unwrap_or("{}")) {
            Ok(value) => value,
            Err(e) => return (false, json!({"error": format!("인자가 올바른 JSON이 아님: {e}")})),
        };
        // ③ 사전에 들어 있던 함수를 부른다(인자 검사는 tool()이 씌운 포장 안에서 한다)
        match (spec.run)(arguments, ctx).await {
            Ok(result) => (true, result),
            Err(message) => (false, json!({"error": message})),
        }
    }
}

fn internal(error: impl std::fmt::Display) -> String {
    format!("툴 실행 오류: {error}")
}

fn location(row: &Value) -> String {
    let mut parts = Vec::new();
    let path: Vec<&str> = row["heading_path"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect();
    if !path.is_empty() {
        parts.push(path.join(" > "));
    }
    if let Some(from) = row["page_from"].as_i64() {
        match row["page_to"].as_i64() {
            Some(to) if to != from => parts.push(format!("{from}~{to}쪽")),
            _ => parts.push(format!("{from}쪽")),
        }
    }
    parts.join(", ")
}

// ── 툴 1: 문서 검색 ────────────────────────────────────────────────────────────
fn default_top_k() -> i32 {
    5
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchDocsArgs {
    /// 찾을 내용. 핵심 낱말이 들어간 질문이나 검색어.
    #[schemars(length(min = 1, max = 500))]
    query: String,
    /// 돌려받을 조각 수.
    #[serde(default = "default_top_k")]
    #[schemars(range(min = 1, max = 10))]
    top_k: i32,
    /// 특정 문서 안에서만 찾을 때 그 문서 번호. 0이면 전체 문서.
    #[serde(default)]
    #[schemars(range(min = 0))]
    document_id: i64,
}

impl ToolArgs for SearchDocsArgs {
    fn check(&self) -> Result<(), String> {
        if self.query.trim().is_empty() || self.query.chars().count() > 500 {
            return Err("query는 1~500자".into());
        }
        if !(1..=10).contains(&self.top_k) {
            return Err("top_k는 1~10".into());
        }
        if self.document_id < 0 {
            return Err("document_id는 0 이상".into());
        }
        Ok(())
    }
}

async fn search_docs(args: SearchDocsArgs, ctx: ToolContext) -> ToolResult {
    let document_id = (args.document_id > 0).then_some(args.document_id);
    let result = search::search(&ctx.state, &args.query, Some(args.top_k), document_id).await.map_err(internal)?;
    let hits = result.hits();

    // 검색 단계는 따로 한 줄 기록하고, 후보 전체의 단계별 점수도 남긴다(관제 화면의 후보 표).
    let total_ms: i64 = result.timings_ms.values().filter_map(|v| v.as_i64()).sum();
    let event_id = ctx
        .tracer
        .emit(
            "retrieval",
            ctx.step,
            Some("search_docs"),
            json!({"query": result.query, "profile": result.profile, "timings_ms": result.timings_ms,
                   "candidate_count": result.candidates.len(), "returned": hits.len()}),
            Some(total_ms),
        )
        .await
        .map_err(internal)?;
    ctx.tracer.retrieval_hits(event_id, &result.candidates).await.map_err(internal)?;

    if hits.is_empty() {
        return Ok(json!({"results": [], "note": "일치하는 조각 없음"}));
    }
    let results: Vec<Value> = hits
        .iter()
        .map(|h| {
            let score = h["rerank_score"].as_f64().or(h["fused_score"].as_f64()).unwrap_or(0.0);
            json!({
                "chunk_id": h["chunk_id"], "document_id": h["document_id"], "title": h["title"],
                "location": location(h), "offset": h["char_start"],
                "score": (score * 10000.0).round() / 10000.0, "content": h["content"],
            })
        })
        .collect();
    Ok(json!({"results": results}))
}

// ── 툴 2: 원문 열기 ────────────────────────────────────────────────────────────
fn default_max_chars() -> i32 {
    3000
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReadDocumentArgs {
    /// 문서 번호(search_docs 또는 list_documents 결과의 document_id).
    document_id: i64,
    /// 읽기 시작할 글자 위치. 조각 앞부분을 보려면 조각 offset보다 작게 준다.
    #[serde(default)]
    #[schemars(range(min = 0))]
    offset: i32,
    /// 읽을 글자 수.
    #[serde(default = "default_max_chars")]
    #[schemars(range(min = 200, max = 8000))]
    max_chars: i32,
}

impl ToolArgs for ReadDocumentArgs {
    fn check(&self) -> Result<(), String> {
        if self.offset < 0 {
            return Err("offset은 0 이상".into());
        }
        if !(200..=8000).contains(&self.max_chars) {
            return Err("max_chars는 200~8000 (기본값 3000)".into());
        }
        Ok(())
    }
}

async fn read_document(args: ReadDocumentArgs, ctx: ToolContext) -> ToolResult {
    let row = sqlx::query(
        "SELECT title, length(raw_text) AS total, substr(raw_text, $1, $2) AS text FROM rag.document WHERE id = $3",
    )
    .bind(args.offset + 1)
    .bind(args.max_chars)
    .bind(args.document_id)
    .fetch_optional(&ctx.state.pool)
    .await
    .map_err(internal)?
    .ok_or_else(|| format!("없는 문서 번호: {}", args.document_id))?;
    let (title, total, text): (String, i32, String) = (row.get("title"), row.get("total"), row.get("text"));
    let end = args.offset + text.chars().count() as i32;
    Ok(json!({"document_id": args.document_id, "title": title, "total_chars": total, "offset": args.offset,
              "end": end, "has_more": end < total, "text": text}))
}

// ── 툴 3: 문서 목록 ────────────────────────────────────────────────────────────
fn default_limit() -> i32 {
    20
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListDocumentsArgs {
    /// 제목이나 출처에 들어 있는 글자로 거른다. 비우면 전체.
    #[serde(default)]
    #[schemars(length(max = 200))]
    query: String,
    /// 돌려받을 문서 수.
    #[serde(default = "default_limit")]
    #[schemars(range(min = 1, max = 50))]
    limit: i32,
}

impl ToolArgs for ListDocumentsArgs {
    fn check(&self) -> Result<(), String> {
        if self.query.chars().count() > 200 {
            return Err("query는 200자 이하".into());
        }
        if !(1..=50).contains(&self.limit) {
            return Err("limit는 1~50".into());
        }
        Ok(())
    }
}

async fn list_documents(args: ListDocumentsArgs, ctx: ToolContext) -> ToolResult {
    const FILTER: &str =
        "d.is_current AND ($1::text = '' OR position(lower($1::text) in lower(d.title || ' ' || d.source_uri)) > 0)";
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM rag.document d WHERE {FILTER}")))
        .bind(&args.query)
        .fetch_one(&ctx.state.pool)
        .await
        .map_err(internal)?;
    let documents: Value = sqlx::query_scalar(db::rows_sql(&format!(
        "SELECT d.id AS document_id, d.title, d.source_type, d.source_uri AS source, length(d.raw_text) AS chars, \
         (SELECT count(*) FROM rag.chunk c JOIN rag.chunk_profile p ON p.id = c.chunk_profile_id AND p.is_active \
           WHERE c.document_id = d.id) AS chunks \
         FROM rag.document d WHERE {FILTER} ORDER BY d.title, d.id LIMIT $2"
    )))
    .bind(&args.query)
    .bind(args.limit as i64)
    .fetch_one(&ctx.state.pool)
    .await
    .map_err(internal)?;
    Ok(json!({"total": total, "limit": args.limit, "documents": documents}))
}

// ── 툴 4: 명령 실행 ────────────────────────────────────────────────────────────
fn default_timeout() -> u64 {
    30
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RunCommandArgs {
    /// 실행할 bash 명령. 여러 줄 가능.
    #[schemars(length(min = 1, max = 4000))]
    command: String,
    /// 제한 시간(초). 넘으면 강제 종료.
    #[serde(default = "default_timeout")]
    #[schemars(range(min = 1, max = 900))]
    timeout_s: u64,
}

impl ToolArgs for RunCommandArgs {
    fn check(&self) -> Result<(), String> {
        if self.command.trim().is_empty() || self.command.chars().count() > 4000 {
            return Err("command는 1~4000자".into());
        }
        if !(1..=900).contains(&self.timeout_s) {
            return Err("timeout_s는 1~900".into());
        }
        Ok(())
    }
}

async fn run_command(args: RunCommandArgs, ctx: ToolContext) -> ToolResult {
    // 명령은 서버가 아니라 별도 컨테이너(sandbox)의 실행기가 돌린다. 서버의 비밀값·DB에는 닿지 않는다.
    let client = reqwest::Client::builder()
        .unix_socket(ctx.state.settings.sandbox_socket.clone())
        .timeout(Duration::from_secs(args.timeout_s + 15))
        .build()
        .map_err(internal)?;
    let resp = client
        .post("http://sandbox/run")
        .json(&json!({"command": args.command, "timeout_s": args.timeout_s}))
        .send()
        .await
        .map_err(|e| format!("명령 실행 공간 연결 실패: {e}"))?;
    let status = resp.status();
    let body = resp.text().await.map_err(internal)?;
    if !status.is_success() {
        let head: String = body.chars().take(300).collect();
        return Err(format!("명령 실행 공간 오류 {}: {head}", status.as_u16()));
    }
    serde_json::from_str(&body).map_err(internal)
}

// ── 툴 5: 웹 검색 ──────────────────────────────────────────────────────────────
fn default_max_results() -> usize {
    5
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WebSearchArgs {
    /// 웹 검색어.
    #[schemars(length(min = 1, max = 300))]
    query: String,
    /// 돌려받을 결과 수.
    #[serde(default = "default_max_results")]
    #[schemars(range(min = 1, max = 10))]
    max_results: usize,
}

impl ToolArgs for WebSearchArgs {
    fn check(&self) -> Result<(), String> {
        if self.query.trim().is_empty() || self.query.chars().count() > 300 {
            return Err("query는 1~300자".into());
        }
        if !(1..=10).contains(&self.max_results) {
            return Err("max_results는 1~10".into());
        }
        Ok(())
    }
}

async fn web_search(args: WebSearchArgs, ctx: ToolContext) -> ToolResult {
    // 검색은 이 PC의 SearXNG 컨테이너가 여러 검색 엔진에 대신 물어 모아 준다.
    let url = url::Url::parse_with_params(
        &format!("{}/search", ctx.state.settings.searxng_url),
        &[("q", args.query.as_str()), ("format", "json")],
    )
    .map_err(internal)?;
    let client = reqwest::Client::builder().timeout(Duration::from_secs(25)).build().map_err(internal)?;
    let resp = client.get(url).send().await.map_err(|e| format!("웹 검색 연결 실패: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("웹 검색 오류 {}", resp.status().as_u16()));
    }
    let data: Value = resp.json().await.map_err(internal)?;
    let results: Vec<Value> = data["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["url"].is_string())
        .take(args.max_results)
        .map(|r| {
            let snippet: String = r["content"].as_str().unwrap_or("").chars().take(300).collect();
            json!({"title": r["title"].as_str().unwrap_or(""), "url": r["url"], "snippet": snippet})
        })
        .collect();
    if results.is_empty() {
        return Ok(json!({"results": [], "note": "검색 결과 없음"}));
    }
    Ok(json!({"results": results}))
}

// ── 툴 6: 웹 문서 가져오기 ─────────────────────────────────────────────────────
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FetchDocumentArgs {
    /// 가져올 웹 페이지나 PDF 주소(http:// 또는 https://).
    #[schemars(length(min = 8, max = 2000))]
    url: String,
}

impl ToolArgs for FetchDocumentArgs {
    fn check(&self) -> Result<(), String> {
        if !(self.url.starts_with("http://") || self.url.starts_with("https://")) || self.url.len() > 2000 {
            return Err("url은 http:// 또는 https:// 로 시작하는 2000자 이하 주소".into());
        }
        Ok(())
    }
}

async fn fetch_document(args: FetchDocumentArgs, ctx: ToolContext) -> ToolResult {
    // 사람이 문서 화면에서 주소를 등록할 때와 같은 적재 과정을 탄다. 누가 넣었는지는 문서 meta에 남긴다.
    let mut meta = Map::new();
    meta.insert("added_by".into(), json!("agent"));
    meta.insert("run_id".into(), json!(ctx.tracer.run_id.to_string()));
    let job_id = ingest::start(&ctx.state, "web", &args.url, None, meta).await.map_err(internal)?;
    let job = ingest::wait(&ctx.state, job_id, Duration::from_secs(120)).await.map_err(internal)?;
    match job.status.as_str() {
        "failed" => return Err(format!("문서 가져오기 실패: {}", job.error.unwrap_or_default())),
        "running" => return Err("문서 가져오기 시간 초과(120초). 잠시 뒤 list_documents로 등록 여부를 확인한다.".into()),
        _ => {}
    }
    let document_id = job.document_id.ok_or("등록된 문서 번호 없음")?;
    let row = sqlx::query("SELECT title, length(raw_text) AS chars FROM rag.document WHERE id = $1")
        .bind(document_id)
        .fetch_one(&ctx.state.pool)
        .await
        .map_err(internal)?;
    Ok(json!({
        "document_id": document_id,
        "title": row.get::<String, _>("title"),
        "chars": row.get::<i32, _>("chars"),
        "chunks": job.chunk_count,
        "status": if job.status == "done" { "새로 등록" } else { "이미 등록된 문서(내용 변경 없음)" },
    }))
}
