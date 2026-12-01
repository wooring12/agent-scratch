//! 에이전트 루프. 프레임워크 없이 직접 돈다.
//!
//!     반복:
//!       1) 지금까지의 대화(messages)와 툴 목록(tools)을 모델에 보낸다.
//!       2) 모델이 tool_calls 를 돌려주면 → 툴을 실행하고 결과를 messages 에 붙여 1)로 돌아간다.
//!       3) tool_calls 없이 글만 돌려주면 → 그 글이 최종 답이다.
//!
//! 모든 단계(모델 요청·응답 원문, 툴 호출·결과, 검색 후보)를 trace.event 에 남긴다.
use std::sync::Arc;
use std::time::Instant;

use futures_util::future::join_all;
use serde_json::{json, Value};
use sqlx::Row;
use tokio::sync::Notify;
use uuid::Uuid;

use crate::session::{self, History};
use crate::tools::ToolContext;
use crate::trace::Tracer;
use crate::AppState;

const LIMIT_NOTICE: &str = "툴 호출 한도에 도달했습니다. 지금까지 얻은 정보만으로 답하고, 부족한 부분은 부족하다고 밝히세요.";

struct Profile {
    label: String,
    system_prompt: String,
    max_steps: i32,
    max_tokens: i32,
    temperature: f32,
    history_max_tokens: i32,
}

/// 실행을 등록하고 백그라운드로 돌린다. 실행 id를 바로 돌려준다.
/// session_id 는 이 실행이 속할 세션이다(같은 세션의 이전 실행들이 대화로 이어진다).
pub async fn start(
    state: &AppState,
    question: String,
    model: Option<String>,
    session_id: Uuid,
) -> Result<Uuid, sqlx::Error> {
    let row = sqlx::query("SELECT * FROM trace.agent_profile WHERE is_active").fetch_one(&state.pool).await?;
    let model = model.unwrap_or_else(|| row.get("model"));
    let profile = Profile {
        label: format!("{} v{}", row.get::<String, _>("name"), row.get::<i32, _>("version")),
        system_prompt: row.get("system_prompt"),
        max_steps: row.get("max_steps"),
        max_tokens: row.get("max_tokens"),
        temperature: row.get("temperature"),
        history_max_tokens: row.get("history_max_tokens"),
    };
    let run_id: Uuid = sqlx::query_scalar(
        "INSERT INTO trace.run (question, model, agent_profile_id, search_profile_id, session_id) \
         VALUES ($1, $2, $3, (SELECT id FROM rag.search_profile WHERE is_active), $4) RETURNING id",
    )
    .bind(&question)
    .bind(&model)
    .bind(row.get::<i32, _>("id"))
    .bind(session_id)
    .fetch_one(&state.pool)
    .await?;

    let cancel = Arc::new(Notify::new());
    state.running.lock().await.insert(run_id, cancel.clone());
    let state = state.clone();
    tokio::spawn(async move {
        let tracer = Arc::new(Tracer::new(state.pool.clone(), run_id));
        // 루프가 끝나거나, 중단 신호가 오거나 — 먼저 오는 쪽을 따른다.
        let outcome = tokio::select! {
            result = run(&state, &tracer, &question, &model, &profile, session_id) => result,
            _ = cancel.notified() => Err("사용자 중단".to_string()),
        };
        if let Err(message) = outcome {
            let status = if message == "사용자 중단" { "cancelled" } else { "failed" };
            let message: String = message.chars().take(2000).collect();
            let _ = finish(&state, run_id, status, None, Some(&message)).await;
            let _ = tracer.emit("error", 0, None, json!({"message": message}), None).await;
        }
        state.running.lock().await.remove(&run_id);
    });
    Ok(run_id)
}

/// 실행 중이면 중단 신호를 보낸다.
pub async fn cancel(state: &AppState, run_id: Uuid) -> bool {
    match state.running.lock().await.get(&run_id) {
        Some(signal) => {
            signal.notify_one();
            true
        }
        None => false,
    }
}

async fn finish(
    state: &AppState,
    run_id: Uuid,
    status: &str,
    answer: Option<&str>,
    error: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE trace.run SET status = $1, answer = $2, error = $3, finished_at = now() WHERE id = $4")
        .bind(status)
        .bind(answer)
        .bind(error)
        .bind(run_id)
        .execute(&state.pool)
        .await
        .map(|_| ())
}

/// 루프 본체. Err 안의 글은 실행의 실패 사유로 기록된다.
async fn run(
    state: &AppState,
    tracer: &Arc<Tracer>,
    question: &str,
    model: &str,
    profile: &Profile,
    session_id: Uuid,
) -> Result<(), String> {
    let fail = |e: sqlx::Error| format!("기록 오류: {e}");
    let tool_defs = state.tools.definitions();

    // 대화 = 시스템 프롬프트 + (같은 세션의 이전 대화) + 이번 질문
    let history: History =
        session::load(state, session_id, profile.history_max_tokens.max(0) as usize).await.map_err(fail)?;
    let mut messages: Vec<Value> = vec![json!({"role": "system", "content": profile.system_prompt})];
    messages.extend(history.messages);
    let own_start = messages.len(); // 여기부터가 이번 실행에서 생기는 메시지
    messages.push(json!({"role": "user", "content": question}));
    tracer
        .emit(
            "run_start",
            0,
            Some(model),
            json!({"question": question, "model": model, "max_steps": profile.max_steps,
                   "agent_profile": profile.label, "tools": state.tools.names(), "session_id": session_id,
                   "history": {"runs": history.runs, "tokens": history.tokens, "budget": profile.history_max_tokens,
                               "trimmed_results": history.trimmed_results, "dropped_runs": history.dropped_runs}}),
            None,
        )
        .await
        .map_err(fail)?;

    for step in 1..=profile.max_steps {
        let last_step = step == profile.max_steps;
        let mut body = json!({
            "model": model,
            "max_tokens": profile.max_tokens,
            "temperature": profile.temperature,
        });
        if last_step && step > 1 {
            // 마지막 차례에는 툴을 주지 않고 답을 쓰게 한다(끝없이 툴만 부르는 것을 막는다).
            messages.push(json!({"role": "user", "content": LIMIT_NOTICE}));
        } else {
            body["tools"] = json!(tool_defs);
            body["tool_choice"] = json!("auto");
        }
        body["messages"] = json!(messages);

        // 1) 모델 호출 — 요청 원문과 응답 원문을 그대로 남긴다.
        tracer.emit("llm_request", step, Some(model), json!({"request": body}), None).await.map_err(fail)?;
        let (data, elapsed) = state.gateway.chat(&body).await.map_err(|e| e.0)?;
        let message = data["choices"][0]["message"].clone();
        let usage = data["usage"].clone();
        tracer
            .emit(
                "llm_response",
                step,
                Some(model),
                json!({"finish_reason": data["choices"][0]["finish_reason"], "message": message, "usage": usage,
                       "served_model": data["model"]}),
                Some(elapsed),
            )
            .await
            .map_err(fail)?;
        sqlx::query(
            "UPDATE trace.run SET step_count = $1, input_tokens = input_tokens + $2, \
             output_tokens = output_tokens + $3 WHERE id = $4",
        )
        .bind(step)
        .bind(usage["prompt_tokens"].as_i64().unwrap_or(0) as i32)
        .bind(usage["completion_tokens"].as_i64().unwrap_or(0) as i32)
        .bind(tracer.run_id)
        .execute(&state.pool)
        .await
        .map_err(fail)?;

        let mut tool_calls: Vec<Value> = message["tool_calls"].as_array().cloned().unwrap_or_default();
        if tool_calls.is_empty() {
            // 3) 툴 호출이 없으면 최종 답
            let answer = message["content"].as_str().unwrap_or("").trim().to_string();
            // 이번 실행에서 오간 메시지를 저장한다 — 같은 세션의 다음 질문 때 그대로 이어 붙는다.
            let mut own: Vec<Value> =
                messages[own_start..].iter().filter(|m| m["content"] != LIMIT_NOTICE).cloned().collect();
            own.push(json!({"role": "assistant", "content": answer}));
            sqlx::query("UPDATE trace.run SET messages = $1 WHERE id = $2")
                .bind(Value::Array(own))
                .bind(tracer.run_id)
                .execute(&state.pool)
                .await
                .map_err(fail)?;
            finish(state, tracer.run_id, "done", Some(&answer), None).await.map_err(fail)?;
            tracer.emit("final", step, None, json!({"answer": answer}), None).await.map_err(fail)?;
            return Ok(());
        }

        // 2) 툴 실행 — 모델이 한 번에 여러 개를 요청하면 동시에 실행한다.
        for call in &mut tool_calls {
            if !call["id"].is_string() {
                call["id"] = json!(format!("call_{}", &Uuid::new_v4().simple().to_string()[..12]));
            }
        }
        messages.push(json!({"role": "assistant", "content": message["content"].as_str().unwrap_or(""),
                             "tool_calls": tool_calls}));
        let results = join_all(tool_calls.iter().map(|call| run_tool(state, tracer, step, call))).await;
        // 결과는 요청 순서대로, tool_call_id 로 짝을 맞춰 돌려준다.
        for result in results {
            messages.push(result.map_err(fail)?);
        }
    }

    finish(state, tracer.run_id, "failed", None, Some("반복 한도 안에 답을 내지 못함")).await.map_err(fail)?;
    tracer.emit("error", 0, None, json!({"message": "반복 한도 안에 답을 내지 못함"}), None).await.map_err(fail)?;
    Ok(())
}

/// 툴 호출 하나를 실행하고, 모델에게 돌려줄 tool 메시지를 만든다.
async fn run_tool(state: &AppState, tracer: &Arc<Tracer>, step: i32, call: &Value) -> Result<Value, sqlx::Error> {
    // 모델 응답(JSON)에서 툴 이름과 인자 글을 꺼낸다 — 여기까지는 그냥 글자다.
    let name = call["function"]["name"].as_str().unwrap_or("");
    let raw_arguments = call["function"]["arguments"].as_str();
    tracer
        .emit("tool_call", step, Some(name), json!({"tool_call_id": call["id"], "arguments_raw": raw_arguments}), None)
        .await?;

    // 이름으로 사전에서 함수를 찾아 실행한다(tools.rs 의 Registry::call).
    let started = Instant::now();
    let ctx = ToolContext { state: state.clone(), tracer: tracer.clone(), step };
    let (ok, result) = state.tools.call(name, raw_arguments, ctx).await;
    let elapsed = started.elapsed().as_millis() as i64;

    let content = result.to_string();
    tracer
        .emit(
            "tool_result",
            step,
            Some(name),
            json!({"tool_call_id": call["id"], "ok": ok, "result": result, "chars": content.chars().count()}),
            Some(elapsed),
        )
        .await?;
    Ok(json!({"role": "tool", "tool_call_id": call["id"], "content": content}))
}
