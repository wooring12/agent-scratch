//! 혼합 검색: 벡터 검색 + 키워드 검색 → 순위 합치기(RRF) → 재순위.
//!
//! 단계별 순위·점수를 모두 돌려줘서 실행 기록(trace.retrieval_hit)에 남길 수 있게 한다.
//! 설정값(후보 수, 재순위 모델 등)은 rag.search_profile 의 활성 행에서 읽는다.
use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Instant;

use regex::Regex;
use serde::Serialize;
use serde_json::{json, Map, Value};
use sqlx::Row;

use crate::ingest::service::embedding_input;
use crate::{db, AnyError, AppState};

/// Qwen3-Embedding은 질문 쪽에만 지시문을 붙이도록 학습됐다(문서 쪽은 그대로 넣는다).
const QUERY_INSTRUCTION: &str =
    "Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery: ";
static TERM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9A-Za-z가-힣_]+").unwrap());

/// 후보 조각 하나가 단계별로 받은 순위·점수.
#[derive(Clone, Serialize)]
pub struct Candidate {
    pub chunk_id: i64,
    pub vector_rank: Option<i32>,
    pub vector_score: Option<f64>,
    pub keyword_rank: Option<i32>,
    pub keyword_score: Option<f64>,
    pub fused_score: f64,
    pub rerank_score: Option<f64>,
    pub final_rank: Option<i32>,
}

pub struct SearchResult {
    pub query: String,
    pub profile: Value,
    pub candidates: Vec<Candidate>,       // 후보 전체(최종 순서)
    pub details: HashMap<i64, Value>,     // 후보 조각의 본문·출처
    pub timings_ms: Map<String, Value>,
}

impl SearchResult {
    /// 최종 반환 조각(본문 + 점수)만 추린다.
    pub fn hits(&self) -> Vec<Value> {
        self.merged().into_iter().filter(|v| !v["final_rank"].is_null()).collect()
    }

    /// 후보 전체를 본문과 합쳐 돌려준다.
    pub fn merged(&self) -> Vec<Value> {
        self.candidates
            .iter()
            .map(|c| {
                let mut row = self.details.get(&c.chunk_id).cloned().unwrap_or_else(|| json!({}));
                if let (Some(row), Ok(Value::Object(scores))) = (row.as_object_mut(), serde_json::to_value(c)) {
                    row.extend(scores);
                }
                row
            })
            .collect()
    }
}

/// 질문에서 두 글자 이상 낱말을 뽑는다(형태소 분석 없음, 중복 제거, 최대 12개).
pub fn keyword_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    for found in TERM.find_iter(query) {
        let term = found.as_str();
        if term.chars().count() >= 2 && !terms.iter().any(|t| t.eq_ignore_ascii_case(term)) {
            terms.push(term.to_string());
        }
    }
    terms.truncate(12);
    terms
}

/// document_id를 주면 그 문서의 조각 안에서만 찾는다(방금 가져온 웹 문서를 읽을 때 쓴다).
pub async fn search(
    state: &AppState,
    query: &str,
    top_k: Option<i32>,
    document_id: Option<i64>,
) -> Result<SearchResult, AnyError> {
    let pool = &state.pool;
    let profile = sqlx::query("SELECT * FROM rag.search_profile WHERE is_active").fetch_one(pool).await?;
    let chunk_profile_id: i32 =
        sqlx::query_scalar("SELECT id FROM rag.chunk_profile WHERE is_active").fetch_one(pool).await?;
    let model_name: String =
        sqlx::query_scalar("SELECT name FROM rag.embedding_model ORDER BY id LIMIT 1").fetch_one(pool).await?;
    let (vector_k, keyword_k, rrf_k): (i32, i32, i32) =
        (profile.get("vector_k"), profile.get("keyword_k"), profile.get("rrf_k"));
    let rerank_model: Option<String> = profile.get("rerank_model");
    let params: Value = profile.get("params");
    let final_k = top_k.unwrap_or(profile.get("final_k")).min(10);

    let mut timings = Map::new();
    let mut cands: HashMap<i64, Candidate> = HashMap::new();
    let blank = |chunk_id: i64| Candidate {
        chunk_id,
        vector_rank: None,
        vector_score: None,
        keyword_rank: None,
        keyword_score: None,
        fused_score: 0.0,
        rerank_score: None,
        final_rank: None,
    };

    // 1) 벡터 검색: 질문 임베딩과 코사인 거리가 가까운 조각
    if vector_k > 0 {
        let started = Instant::now();
        let embedded = state.gateway.embed(&model_name, &[format!("{QUERY_INSTRUCTION}{query}")]).await?;
        let qvec = db::vector_literal(&embedded[0]);
        timings.insert("embed".into(), json!(started.elapsed().as_millis() as i64));

        let started = Instant::now();
        let rows = match document_id {
            None => {
                sqlx::query(
                    "SELECT c.id, (1 - (c.embedding <=> $1::vector))::float8 AS score FROM rag.chunk c \
                     JOIN rag.document d ON d.id = c.document_id AND d.is_current \
                     WHERE c.chunk_profile_id = $2 ORDER BY c.embedding <=> $1::vector LIMIT $3",
                )
                .bind(&qvec)
                .bind(chunk_profile_id)
                .bind(vector_k as i64)
                .fetch_all(pool)
                .await?
            }
            // 문서 하나로 좁힐 때는 그 문서의 조각을 먼저 추린 뒤 전부 비교한다.
            // (근사 색인은 전체에서 가까운 것부터 뽑기 때문에, 뒤에서 문서로 거르면 결과가 비어 버릴 수 있다)
            Some(document_id) => {
                sqlx::query(
                    "WITH doc AS MATERIALIZED (SELECT id, embedding FROM rag.chunk \
                                               WHERE chunk_profile_id = $2 AND document_id = $4) \
                     SELECT id, (1 - (embedding <=> $1::vector))::float8 AS score FROM doc \
                     ORDER BY embedding <=> $1::vector LIMIT $3",
                )
                .bind(&qvec)
                .bind(chunk_profile_id)
                .bind(vector_k as i64)
                .bind(document_id)
                .fetch_all(pool)
                .await?
            }
        };
        timings.insert("vector".into(), json!(started.elapsed().as_millis() as i64));
        for (index, row) in rows.iter().enumerate() {
            let id: i64 = row.get("id");
            let c = cands.entry(id).or_insert_with(|| blank(id));
            c.vector_rank = Some(index as i32 + 1);
            c.vector_score = Some(row.get("score"));
        }
    }

    // 2) 키워드 검색: 질문 낱말이 조각 본문에 글자 단위로 얼마나 겹치는지(pg_trgm word_similarity 평균)
    let terms = keyword_terms(query);
    if keyword_k > 0 && !terms.is_empty() {
        let started = Instant::now();
        let min_score = params["keyword_min_score"].as_f64().unwrap_or(0.3);
        let rows = sqlx::query(
            "SELECT c.id, s.score::float8 AS score FROM rag.chunk c \
             JOIN rag.document d ON d.id = c.document_id AND d.is_current \
             CROSS JOIN LATERAL (SELECT avg(word_similarity(t, c.content)) AS score FROM unnest($1::text[]) AS t) s \
             WHERE c.chunk_profile_id = $2 AND ($3::bigint IS NULL OR c.document_id = $3) AND s.score >= $4 \
             ORDER BY s.score DESC, c.id LIMIT $5",
        )
        .bind(&terms)
        .bind(chunk_profile_id)
        .bind(document_id)
        .bind(min_score)
        .bind(keyword_k as i64)
        .fetch_all(pool)
        .await?;
        timings.insert("keyword".into(), json!(started.elapsed().as_millis() as i64));
        for (index, row) in rows.iter().enumerate() {
            let id: i64 = row.get("id");
            let c = cands.entry(id).or_insert_with(|| blank(id));
            c.keyword_rank = Some(index as i32 + 1);
            c.keyword_score = Some(row.get("score"));
        }
    }

    // 3) 순위 합치기(RRF): 각 검색에서의 순위만 쓰므로 점수 단위가 달라도 합칠 수 있다.
    let mut ordered: Vec<Candidate> = cands.into_values().collect();
    for c in &mut ordered {
        for rank in [c.vector_rank, c.keyword_rank].into_iter().flatten() {
            c.fused_score += 1.0 / (rrf_k + rank) as f64;
        }
    }
    ordered.sort_by(|a, b| b.fused_score.total_cmp(&a.fused_score).then(a.chunk_id.cmp(&b.chunk_id)));

    let mut details: HashMap<i64, Value> = HashMap::new();
    if !ordered.is_empty() {
        let ids: Vec<i64> = ordered.iter().map(|c| c.chunk_id).collect();
        let rows: Vec<Value> = sqlx::query_scalar(db::row_sql(
            "SELECT c.id AS chunk_id, c.document_id, d.title, d.source_type, d.source_uri, c.heading_path, \
             c.page_from, c.page_to, c.char_start, c.token_count, c.content FROM rag.chunk c \
             JOIN rag.document d ON d.id = c.document_id WHERE c.id = ANY($1)",
        ))
        .bind(&ids)
        .fetch_all(pool)
        .await?;
        for row in rows {
            if let Some(id) = row["chunk_id"].as_i64() {
                details.insert(id, row);
            }
        }
    }

    // 4) 재순위: 질문과 조각을 함께 읽는 모델이 관련도를 다시 매긴다.
    if let Some(model) = rerank_model.as_deref().filter(|_| !ordered.is_empty()) {
        let started = Instant::now();
        let documents: Vec<String> = ordered
            .iter()
            .map(|c| {
                let d = &details[&c.chunk_id];
                let path: Vec<String> =
                    d["heading_path"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
                embedding_input(d["title"].as_str().unwrap_or(""), &path, d["content"].as_str().unwrap_or(""))
            })
            .collect();
        let scores = state.gateway.rerank(model, query, &documents).await?;
        timings.insert("rerank".into(), json!(started.elapsed().as_millis() as i64));
        for (c, score) in ordered.iter_mut().zip(scores) {
            c.rerank_score = Some(score);
        }
        ordered.sort_by(|a, b| {
            b.rerank_score
                .unwrap_or(0.0)
                .total_cmp(&a.rerank_score.unwrap_or(0.0))
                .then(b.fused_score.total_cmp(&a.fused_score))
                .then(a.chunk_id.cmp(&b.chunk_id))
        });
    }

    for (index, c) in ordered.iter_mut().take(final_k.max(0) as usize).enumerate() {
        c.final_rank = Some(index as i32 + 1);
    }

    Ok(SearchResult {
        query: query.to_string(),
        profile: json!({
            "id": profile.get::<i32, _>("id"), "name": profile.get::<String, _>("name"),
            "version": profile.get::<i32, _>("version"), "vector_k": vector_k, "keyword_k": keyword_k,
            "rrf_k": rrf_k, "rerank_model": rerank_model, "final_k": final_k, "keyword_terms": terms,
            "document_id": document_id,
        }),
        candidates: ordered,
        details,
        timings_ms: timings,
    })
}
