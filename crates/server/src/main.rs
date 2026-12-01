//! Agent Scratch 서버. 관제 웹과 터미널 명령창은 이 서버의 API만 부른다.
//!
//! 파일 구성
//!   agent.rs   에이전트 루프(모델 호출 → 툴 실행 → 반복)
//!   tools.rs   툴 6개: 설명 + 입력 스키마 + 함수, 그리고 이름으로 찾아 실행하는 등록부
//!   search.rs  혼합 검색(벡터 + 키워드 → 순위 합치기 → 재순위)
//!   ingest/    문서 적재(파싱 → 조각 나누기 → 임베딩 → 저장)
//!   gateway.rs 모델·임베딩·재순위 호출(게이트웨이로 HTTP 직접 호출)
//!   session.rs 세션: 같은 대화의 이전 실행을 새 질문 앞에 이어 붙이기
//!   trace.rs   실행 기록 쓰기와 실시간 전달
//!   api.rs     HTTP API
mod agent;
mod api;
mod config;
mod db;
mod gateway;
mod ingest;
mod search;
mod session;
mod tokens;
mod tools;
mod trace;

use std::collections::HashMap;
use std::sync::Arc;

use sqlx::postgres::PgPoolOptions;
use tokio::sync::{Mutex, Notify};
use uuid::Uuid;

pub type AnyError = Box<dyn std::error::Error + Send + Sync>;

/// 요청 처리에 필요한 공용 자원. 복제해도 안쪽은 공유된다.
#[derive(Clone)]
pub struct AppState {
    pub settings: Arc<config::Settings>,
    pub pool: sqlx::PgPool,
    pub gateway: Arc<gateway::Gateway>,
    pub tokens: Arc<tokens::Tokens>,
    pub hub: Arc<trace::Hub>,
    pub tools: Arc<tools::Registry>,
    /// 실행 중인 에이전트 실행 id → 중단 신호
    pub running: Arc<Mutex<HashMap<Uuid, Arc<Notify>>>>,
}

#[tokio::main]
async fn main() -> Result<(), AnyError> {
    let settings = Arc::new(config::Settings::from_env()?);
    let pool = PgPoolOptions::new()
        .max_connections(8)
        .connect_with(settings.db_options())
        .await?;

    // 서버가 꺼지면서 끊긴 작업은 '실행 중'으로 남지 않게 실패로 닫는다.
    sqlx::query(
        "UPDATE trace.run SET status = 'failed', error = '서버 재시작으로 중단', finished_at = now() \
         WHERE status = 'running'",
    )
    .execute(&pool)
    .await?;
    sqlx::query(
        "UPDATE rag.ingest_job SET status = 'failed', error = '서버 재시작으로 중단', finished_at = now() \
         WHERE status = 'running'",
    )
    .execute(&pool)
    .await?;

    let state = AppState {
        gateway: Arc::new(gateway::Gateway::new(&settings)?),
        tokens: Arc::new(tokens::Tokens::load(&settings.tokenizer_path)?),
        hub: Arc::new(trace::Hub::new()),
        tools: Arc::new(tools::Registry::new()),
        running: Arc::new(Mutex::new(HashMap::new())),
        settings: settings.clone(),
        pool,
    };
    tokio::spawn(trace::listen_forever(state.pool.clone(), state.hub.clone()));

    // API는 TCP 포트가 아니라 소켓 파일로 연다(웹·터미널 컨테이너가 이 파일로 붙는다).
    let _ = std::fs::remove_file(&settings.api_socket);
    let listener = tokio::net::UnixListener::bind(&settings.api_socket)?;
    println!("Agent Scratch 서버 시작: {}", settings.api_socket);
    axum::serve(listener, api::router(state)).await?;
    Ok(())
}
