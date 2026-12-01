//! 세션(대화 이어가기). 같은 세션의 이전 실행들이 남긴 메시지를 모아, 새 질문 앞에 붙일 "이전 대화"를 만든다.
//!
//! 이전 대화는 토큰 예산(history_max_tokens) 안에 들어와야 한다. 넘으면
//!   1) 오래된 툴 결과부터 짧은 표시로 바꾸고,
//!   2) 그래도 넘으면 가장 오래된 실행을 통째로 뺀다.
//! 질문·답·툴 요청(무엇을 불렀는지)은 가능한 한 남기고, 부피가 큰 툴 결과부터 줄이는 방식이다.
use serde_json::{json, Value};
use uuid::Uuid;

use crate::tokens::Tokens;
use crate::AppState;

pub struct History {
    pub messages: Vec<Value>, // 새 질문 앞에 붙일 메시지들(오래된 것부터)
    pub runs: usize,          // 포함된 이전 실행 수
    pub tokens: usize,        // 이전 대화의 토큰 수(어림)
    pub trimmed_results: usize, // 줄인 툴 결과 수
    pub dropped_runs: usize,  // 통째로 뺀 실행 수
}

/// 메시지 하나가 차지하는 토큰 수(어림). 임베딩 모델의 토크나이저로 센다 — 같은 계열이라 큰 차이가 없다.
fn cost(tokens: &Tokens, message: &Value) -> usize {
    let content = message["content"].as_str().unwrap_or("");
    let calls = if message["tool_calls"].is_array() { message["tool_calls"].to_string() } else { String::new() };
    tokens.count(content) + tokens.count(&calls) + 4
}

pub async fn load(state: &AppState, session_id: Uuid, budget: usize) -> Result<History, sqlx::Error> {
    // 끝까지 간 실행만 이어 붙인다(실패·중단된 실행은 대화에 넣지 않는다).
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT messages FROM trace.run WHERE session_id = $1 AND status = 'done' AND messages IS NOT NULL \
         ORDER BY started_at",
    )
    .bind(session_id)
    .fetch_all(&state.pool)
    .await?;
    let mut turns: Vec<Vec<Value>> = rows.into_iter().filter_map(|v| v.as_array().cloned()).collect();
    let runs = turns.len();
    let mut total: usize = turns.iter().flatten().map(|m| cost(&state.tokens, m)).sum();

    // 1) 오래된 툴 결과부터 짧은 표시로 바꾼다
    let mut trimmed_results = 0;
    'trim: for turn in turns.iter_mut() {
        for message in turn.iter_mut() {
            if total <= budget {
                break 'trim;
            }
            if message["role"] == "tool" {
                let before = cost(&state.tokens, message);
                let chars = message["content"].as_str().unwrap_or("").chars().count();
                message["content"] =
                    json!(json!({"note": "이전 툴 결과 생략(대화가 길어져 줄임). 필요하면 툴을 다시 부른다.", "chars": chars}).to_string());
                total = total - before + cost(&state.tokens, message);
                trimmed_results += 1;
            }
        }
    }
    // 2) 그래도 넘으면 가장 오래된 실행부터 통째로 뺀다
    let mut dropped_runs = 0;
    while total > budget && !turns.is_empty() {
        let oldest = turns.remove(0);
        total -= oldest.iter().map(|m| cost(&state.tokens, m)).sum::<usize>();
        dropped_runs += 1;
    }

    Ok(History { messages: turns.into_iter().flatten().collect(), runs, tokens: total, trimmed_results, dropped_runs })
}
