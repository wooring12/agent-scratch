//! 환경변수에서 읽는 실행 설정. 비밀값은 ~/.config/agent-scratch/*.env 에서 compose가 넣어 준다.
use std::env;

use sqlx::postgres::PgConnectOptions;

pub struct Settings {
    db_host: String,
    db_port: u16,
    db_name: String,
    db_user: String,
    db_password: String,
    pub gateway_base_url: String, // 예: http://127.0.0.1:4000/v1
    pub gateway_api_key: String,
    pub agent_models: Vec<String>, // 실행 때 고를 수 있는 모델
    pub max_upload_bytes: usize,
    pub allow_private_urls: bool, // 웹 문서 수집 때 내부망 주소 허용 여부
    pub api_socket: String,       // 이 서버가 여는 소켓
    pub sandbox_socket: String,   // 명령 실행기(격리 컨테이너)로 가는 소켓
    pub searxng_url: String,      // 웹 검색(SearXNG) 주소
    pub tokenizer_path: String,   // 임베딩 모델 토크나이저 파일
}

fn required(name: &str) -> Result<String, String> {
    env::var(name).map_err(|_| format!("환경변수 없음: {name}"))
}

fn optional(name: &str, default: &str) -> String {
    env::var(name).unwrap_or_else(|_| default.to_string())
}

impl Settings {
    pub fn from_env() -> Result<Self, String> {
        Ok(Self {
            db_host: optional("DB_HOST", "127.0.0.1"),
            db_port: optional("DB_PORT", "5432").parse().map_err(|_| "DB_PORT 형식 오류".to_string())?,
            db_name: required("POSTGRES_DB")?,
            db_user: required("POSTGRES_USER")?,
            db_password: required("POSTGRES_PASSWORD")?,
            gateway_base_url: required("GATEWAY_BASE_URL")?.trim_end_matches('/').to_string(),
            gateway_api_key: required("GATEWAY_API_KEY")?,
            agent_models: optional("AGENT_MODELS", "Qwen3.8-27B,Qwen3.8-27B-nothink")
                .split(',')
                .map(|m| m.trim().to_string())
                .filter(|m| !m.is_empty())
                .collect(),
            max_upload_bytes: optional("MAX_UPLOAD_MB", "30").parse::<usize>().unwrap_or(30) * 1024 * 1024,
            allow_private_urls: optional("ALLOW_PRIVATE_URLS", "0") == "1",
            api_socket: optional("API_SOCKET", "/run/as/api.sock"),
            sandbox_socket: optional("SANDBOX_SOCKET", "/run/sbx/runner.sock"),
            searxng_url: optional("SEARXNG_URL", "http://127.0.0.1:4547").trim_end_matches('/').to_string(),
            tokenizer_path: optional("TOKENIZER_PATH", "/work/assets/tokenizer.json"),
        })
    }

    pub fn db_options(&self) -> PgConnectOptions {
        PgConnectOptions::new()
            .host(&self.db_host)
            .port(self.db_port)
            .database(&self.db_name)
            .username(&self.db_user)
            .password(&self.db_password)
    }
}
