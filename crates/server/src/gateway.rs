//! 게이트웨이(OpenAI 호환) HTTP 직접 호출.
//!
//! SDK 없이 요청 JSON을 그대로 만들어 보내고 응답 JSON을 그대로 돌려준다.
//! 모델·임베딩·재순위 세 종류 모두 같은 주소와 같은 키를 쓴다.
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::config::Settings;

/// 사용자에게 그대로 보여줄 수 있는 게이트웨이 오류 문구.
#[derive(Debug)]
pub struct GatewayError(pub String);

impl std::fmt::Display for GatewayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for GatewayError {}

pub struct Gateway {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
}

impl Gateway {
    pub fn new(settings: &Settings) -> Result<Self, reqwest::Error> {
        Ok(Self {
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(180))
                .build()?,
            base_url: settings.gateway_base_url.clone(),
            api_key: settings.gateway_api_key.clone(),
        })
    }

    /// (응답 JSON, 걸린 시간 ms)를 돌려준다. 200이 아니면 오류.
    async fn post(&self, path: &str, body: &Value) -> Result<(Value, i64), GatewayError> {
        let started = Instant::now();
        let resp = self
            .http
            .post(format!("{}/{}", self.base_url, path))
            .bearer_auth(&self.api_key)
            .json(body)
            .send()
            .await
            .map_err(|e| GatewayError(format!("게이트웨이 연결 실패: {e}")))?;
        let status = resp.status();
        let text = resp.text().await.map_err(|e| GatewayError(format!("게이트웨이 응답 읽기 실패: {e}")))?;
        let elapsed = started.elapsed().as_millis() as i64;
        if !status.is_success() {
            let head: String = text.chars().take(1000).collect();
            return Err(GatewayError(format!("게이트웨이 오류 {}: {head}", status.as_u16())));
        }
        let data = serde_json::from_str(&text).map_err(|e| GatewayError(format!("게이트웨이 응답 형식 오류: {e}")))?;
        Ok((data, elapsed))
    }

    /// POST /chat/completions. body는 호출하는 쪽이 만든 요청 원문.
    pub async fn chat(&self, body: &Value) -> Result<(Value, i64), GatewayError> {
        self.post("chat/completions", body).await
    }

    pub async fn embed(&self, model: &str, texts: &[String]) -> Result<Vec<Vec<f32>>, GatewayError> {
        let (data, _) = self.post("embeddings", &json!({"model": model, "input": texts})).await?;
        let mut rows: Vec<(u64, Vec<f32>)> = data["data"]
            .as_array()
            .ok_or_else(|| GatewayError("임베딩 응답에 data 없음".into()))?
            .iter()
            .map(|row| {
                let vector = row["embedding"]
                    .as_array()
                    .map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect())
                    .unwrap_or_default();
                (row["index"].as_u64().unwrap_or(0), vector)
            })
            .collect();
        rows.sort_by_key(|(index, _)| *index);
        if rows.len() != texts.len() {
            return Err(GatewayError("임베딩 응답 개수 불일치".into()));
        }
        Ok(rows.into_iter().map(|(_, v)| v).collect())
    }

    /// 문서 순서와 같은 순서의 관련도 점수 목록을 돌려준다.
    pub async fn rerank(&self, model: &str, query: &str, documents: &[String]) -> Result<Vec<f64>, GatewayError> {
        let body = json!({"model": model, "query": query, "documents": documents, "top_n": documents.len()});
        let (data, _) = self.post("rerank", &body).await?;
        let mut scores = vec![0.0; documents.len()];
        for row in data["results"].as_array().into_iter().flatten() {
            if let (Some(index), Some(score)) = (row["index"].as_u64(), row["relevance_score"].as_f64()) {
                if let Some(slot) = scores.get_mut(index as usize) {
                    *slot = score;
                }
            }
        }
        Ok(scores)
    }

    pub async fn list_models(&self) -> Result<Vec<String>, GatewayError> {
        let resp = self
            .http
            .get(format!("{}/models", self.base_url))
            .bearer_auth(&self.api_key)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| GatewayError(format!("게이트웨이 연결 실패: {e}")))?;
        if !resp.status().is_success() {
            return Err(GatewayError(format!("게이트웨이 오류 {}", resp.status().as_u16())));
        }
        let data: Value = resp.json().await.map_err(|e| GatewayError(format!("게이트웨이 응답 형식 오류: {e}")))?;
        Ok(data["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["id"].as_str().map(String::from))
            .collect())
    }
}
