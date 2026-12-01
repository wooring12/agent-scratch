//! 실행 기록 쓰기(Tracer)와 실시간 전달(Hub).
//!
//! - Tracer : 에이전트가 한 일을 trace.event 에 한 줄씩 추가한다.
//! - Hub    : DB의 NOTIFY(trace_event)를 듣고, 그 실행을 보고 있는 연결들을 깨운다.
use std::time::Duration;

use serde_json::Value;
use sqlx::postgres::PgListener;
use sqlx::PgPool;
use tokio::sync::{broadcast, Mutex};
use uuid::Uuid;

pub struct Tracer {
    pub run_id: Uuid,
    pool: PgPool,
    seq: Mutex<i32>, // 툴이 동시에 돌아도 순번이 겹치지 않게 잠그고 올린다
}

impl Tracer {
    pub fn new(pool: PgPool, run_id: Uuid) -> Self {
        Self { run_id, pool, seq: Mutex::new(0) }
    }

    /// 이벤트 한 줄을 추가하고 그 id를 돌려준다.
    pub async fn emit(
        &self,
        kind: &str,
        step: i32,
        name: Option<&str>,
        payload: Value,
        duration_ms: Option<i64>,
    ) -> Result<i64, sqlx::Error> {
        let mut seq = self.seq.lock().await;
        *seq += 1;
        // PostgreSQL jsonb는 NUL 문자를 받지 않는다.
        let payload: Value = serde_json::from_str(&payload.to_string().replace("\\u0000", "")).unwrap_or(payload);
        sqlx::query_scalar(
            "INSERT INTO trace.event (run_id, seq, step, kind, name, payload, duration_ms) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING id",
        )
        .bind(self.run_id)
        .bind(*seq)
        .bind(step)
        .bind(kind)
        .bind(name)
        .bind(payload)
        .bind(duration_ms.map(|ms| ms as i32))
        .fetch_one(&self.pool)
        .await
    }

    /// 검색 후보들의 단계별 순위·점수를 저장한다.
    pub async fn retrieval_hits(&self, event_id: i64, candidates: &[crate::search::Candidate]) -> Result<(), sqlx::Error> {
        for c in candidates {
            sqlx::query(
                "INSERT INTO trace.retrieval_hit (event_id, chunk_id, vector_rank, vector_score, keyword_rank, \
                 keyword_score, fused_score, rerank_score, final_rank) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(event_id)
            .bind(c.chunk_id)
            .bind(c.vector_rank)
            .bind(c.vector_score.map(|v| v as f32))
            .bind(c.keyword_rank)
            .bind(c.keyword_score.map(|v| v as f32))
            .bind(c.fused_score as f32)
            .bind(c.rerank_score.map(|v| v as f32))
            .bind(c.final_rank)
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }
}

/// 새 이벤트가 생긴 실행 id를 모든 구독자에게 뿌린다. 구독자는 자기 실행 id만 골라 듣는다.
pub struct Hub {
    sender: broadcast::Sender<Uuid>,
}

impl Hub {
    pub fn new() -> Self {
        Self { sender: broadcast::channel(1024).0 }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Uuid> {
        self.sender.subscribe()
    }
}

/// DB 알림을 계속 듣는다. 연결이 끊기면 잠시 뒤 다시 붙는다.
pub async fn listen_forever(pool: PgPool, hub: std::sync::Arc<Hub>) {
    loop {
        if let Ok(mut listener) = PgListener::connect_with(&pool).await {
            if listener.listen("trace_event").await.is_ok() {
                while let Ok(notification) = listener.recv().await {
                    let run_id = serde_json::from_str::<Value>(notification.payload())
                        .ok()
                        .and_then(|v| v["run_id"].as_str().and_then(|s| Uuid::parse_str(s).ok()));
                    if let Some(run_id) = run_id {
                        let _ = hub.sender.send(run_id); // 듣는 쪽이 없으면 버려진다
                    }
                }
            }
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}
