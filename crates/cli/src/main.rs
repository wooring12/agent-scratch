//! 터미널용 명령창. 질문을 치면 에이전트가 돌고, 각 단계가 한 줄씩 찍힌다.
//!
//!     agent-scratch            대화형(질문을 계속 입력)
//!     agent-scratch "질문"     한 번만 실행
//!
//! 화면은 서버 API만 부른다(관제 웹과 같은 API). 그래서 여기서 돌린 실행도 관제 웹 실행 목록에 그대로 나온다.
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::IsTerminal;
use std::pin::Pin;
use std::time::{Duration, Instant};

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use futures_util::{Stream, StreamExt};
use serde_json::{json, Value};

mod tui;
use tui::{Command, Editor, Key, Picker, Ui};

/// `/` 명령 목록. 입력 줄에서 `/` 를 치면 이 표가 그대로 목록으로 뜨고, /help 도 이 표로 만든다.
/// 명령을 새로 만들 때는 여기에 한 줄을 넣고 `Console::command` 에 처리를 넣는다.
const COMMANDS: &[Command] = &[
    Command { name: "/help", arg: "", desc: "명령 목록" },
    Command { name: "/model", arg: "[이름]", desc: "모델 확인·변경" },
    Command { name: "/tools", arg: "", desc: "툴 정의(모델에 보내는 원문)" },
    Command { name: "/docs", arg: "", desc: "문서 목록" },
    Command { name: "/add", arg: "<주소>", desc: "웹 문서 등록" },
    Command { name: "/search", arg: "<검색어>", desc: "검색 단계만 실행" },
    Command { name: "/runs", arg: "", desc: "최근 실행 — 골라서 그 세션 이어가기" },
    Command { name: "/raw", arg: "", desc: "모델 요청·응답 원문 JSON 표시 켬/끔" },
    Command { name: "/resume", arg: "[세션]", desc: "지난 세션 골라서 이어가기" },
    Command { name: "/new", arg: "", desc: "새 세션 시작(이전 대화를 잊음)" },
    Command { name: "/quit", arg: "", desc: "종료" },
];

fn help() -> String {
    let mut out = String::from("명령  (입력 줄에서 / 를 치면 목록이 뜬다: ↑↓ 고르기 · Tab 채우기 · Enter 실행 · Esc 닫기)\n");
    for c in COMMANDS {
        out.push_str(&format!("  {:<8} {:<9} {}\n", c.name, c.arg, c.desc));
    }
    out.push_str("그 밖의 입력은 질문으로 실행. 실행 중 Esc 또는 Ctrl+C = 중단, 실행 중에 친 입력은 끝난 뒤 차례로 실행.\n질문은 같은 세션으로 이어진다(앞 질문과 답, 툴 결과를 기억).");
    out
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "run_start" => "실행 시작",
        "llm_request" => "모델 요청",
        "llm_response" => "모델 응답",
        "tool_call" => "툴 호출",
        "tool_result" => "툴 결과",
        "retrieval" => "검색",
        "final" => "최종 답",
        _ => "오류",
    }
}

fn took(ms: Option<i64>) -> String {
    match ms {
        None => String::new(),
        Some(ms) if ms < 1000 => format!("{ms}ms"),
        Some(ms) => format!("{:.1}s", ms as f64 / 1000.0),
    }
}

/// 글자를 앞에서부터 n자만 남긴다.
fn head(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

struct Console {
    http: reqwest::Client,
    models: Vec<String>,
    model: String,
    tools: Vec<Value>,
    raw: bool,
    color: bool,
    session: Option<String>, // 이어가는 세션 id. 없으면 다음 질문이 새 세션을 만든다
    // ── 화면(아래쪽 고정 영역)을 쓸 때의 상태 ──
    tui: bool,                      // true 면 출력을 바로 찍지 않고 out 에 모았다가 화면 위쪽에 밀어 넣는다
    out: RefCell<Vec<String>>,      // 아직 화면에 넣지 않은 출력
    picker: Option<(Picker, Vec<Option<String>>)>, // 떠 있는 고르기 목록과, 줄마다의 세션 id
    turns: u64,                     // 지금 세션의 질문 수
    last_tokens: Option<(i64, i64)>, // 직전 실행의 입력·출력 토큰
    history: Option<(i64, i64)>,    // 직전 실행에 함께 들어간 이전 대화 토큰과 예산
}

/// 돌고 있는 실행 하나. 서버가 보내는 단계 흐름(SSE)을 조금씩 읽어 간다.
struct Active {
    run_id: String,
    stream: Pin<Box<dyn Stream<Item = Result<Vec<u8>, String>>>>,
    buffer: Vec<u8>,
    event_name: String,
    started: Instant,
    steps: i64,                  // 모델 호출 횟수
    input: i64,                  // 지금까지 쓴 입력 토큰
    output: i64,                 // 지금까지 쓴 출력 토큰
    cancelled: Option<Instant>,  // 중단을 요청한 시각
}

/// 숫자에 천 단위 쉼표를 넣는다.
fn num(n: i64) -> String {
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

impl Console {
    async fn connect() -> Result<Self, String> {
        let socket = std::env::var("AGENT_SCRATCH_API_SOCKET").unwrap_or_else(|_| "/run/as/api.sock".to_string());
        let http = reqwest::Client::builder()
            .unix_socket(socket.clone())
            .connect_timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| e.to_string())?;
        let mut console =
            Self { http, models: vec![], model: String::new(), tools: vec![], raw: false, color: std::io::stdout().is_terminal(), session: None,
                   tui: false, out: RefCell::new(Vec::new()), picker: None, turns: 0, last_tokens: None, history: None };
        let config = console.get("/api/config").await.map_err(|e| format!("서버 연결 실패({socket}): {e}"))?;
        console.models = config["agent_models"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
        console.model = config["agent_profile"]["model"].as_str().unwrap_or("").to_string();
        console.tools = config["tools"].as_array().cloned().unwrap_or_default();
        Ok(console)
    }

    // ── 출력 ──────────────────────────────────────────────────────────────────
    /// 한 덩어리를 출력한다. 화면을 쓰는 중이면 모아 두었다가 입력창 위쪽에 넣고, 아니면 바로 찍는다.
    fn say(&self, text: String) {
        if self.tui {
            self.out.borrow_mut().push(text);
        } else {
            println!("{text}");
        }
    }

    // ── 글자 색 ───────────────────────────────────────────────────────────────
    fn paint(&self, code: &str, text: &str) -> String {
        if self.color {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    fn dim(&self, text: &str) -> String {
        self.paint("2", text)
    }

    // ── API 호출 ──────────────────────────────────────────────────────────────
    async fn respond(resp: reqwest::Response) -> Result<Value, String> {
        let status = resp.status();
        let text = resp.text().await.map_err(|e| e.to_string())?;
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::String(text));
        if status.is_success() {
            Ok(body)
        } else {
            Err(body["detail"].as_str().map(String::from).unwrap_or_else(|| format!("요청 실패 ({})", status.as_u16())))
        }
    }

    async fn get(&self, path: &str) -> Result<Value, String> {
        let resp = self.http.get(format!("http://server{path}")).send().await.map_err(|e| e.to_string())?;
        Self::respond(resp).await
    }

    async fn post(&self, path: &str, body: Value) -> Result<Value, String> {
        let resp = self.http.post(format!("http://server{path}")).json(&body).send().await.map_err(|e| e.to_string())?;
        Self::respond(resp).await
    }

    // ── 단계 한 줄 출력 ───────────────────────────────────────────────────────
    async fn line(&self, event: &Value) {
        let kind = event["kind"].as_str().unwrap_or("");
        let p = &event["payload"];
        if kind == "run_start" || kind == "final" {
            return;
        }
        let step = match event["step"].as_i64() {
            Some(step) if step > 0 => step.to_string(),
            _ => " ".to_string(),
        };
        let duration = took(event["duration_ms"].as_i64());
        let name = event["name"].as_str().unwrap_or("");
        // 한글은 두 칸으로 세어 줄을 맞춘다
        let label = kind_label(kind);
        let width: usize = label.chars().map(|c| if c as u32 > 0x2E80 { 2 } else { 1 }).sum();
        let label = format!("{label}{}", " ".repeat(10usize.saturating_sub(width)));

        let (label, text) = match kind {
            "llm_request" => {
                let request = &p["request"];
                let tools = match request["tools"].as_array() {
                    Some(tools) => format!("툴 {}개", tools.len()),
                    None => "툴 없음".to_string(),
                };
                let messages = request["messages"].as_array().map_or(0, |m| m.len());
                (self.dim(&label), self.dim(&format!("메시지 {messages}개 · {tools}")))
            }
            "llm_response" => {
                let message = &p["message"];
                let calls = message["tool_calls"].as_array().map_or(0, |c| c.len());
                let what = if calls > 0 {
                    format!("툴 요청 {calls}건")
                } else {
                    format!("글 {}자", message["content"].as_str().unwrap_or("").chars().count())
                };
                let usage = &p["usage"];
                let text = format!("{duration} · {what} · 입력 {} 출력 {}", usage["prompt_tokens"], usage["completion_tokens"]);
                (self.dim(&label), self.dim(&text))
            }
            "tool_call" => {
                let text = format!("{} {}", self.paint("36", name), p["arguments_raw"].as_str().unwrap_or(""));
                (self.paint("36", &label), text)
            }
            "retrieval" => {
                let times: Vec<String> = p["timings_ms"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(k, v)| format!("{k} {}", took(v.as_i64())))
                    .collect();
                let text = format!("후보 {} → {} {}", p["candidate_count"], p["returned"], self.dim(&format!("· {}", times.join(" "))));
                (self.paint("36", &label), text)
            }
            "tool_result" => {
                let state = if p["ok"].as_bool().unwrap_or(false) {
                    format!("{}자", p["chars"])
                } else {
                    self.paint("31", &format!("실패 · {}", p["result"]["error"].as_str().unwrap_or("")))
                };
                (self.paint("36", &label), format!("{} {state} {}", self.paint("36", name), self.dim(&format!("· {duration}"))))
            }
            _ => (self.paint("31", &label), self.paint("31", p["message"].as_str().unwrap_or(""))),
        };
        self.say(format!("  {} {label} {text}", self.dim(&step)));

        // 검색 단계: 최종으로 뽑힌 조각을 순위대로 보여준다
        if kind == "retrieval" {
            if let Ok(hits) = self.get(&format!("/api/events/{}/hits", event["id"])).await {
                for hit in hits.as_array().into_iter().flatten().filter(|h| !h["final_rank"].is_null()) {
                    let path: Vec<&str> = hit["heading_path"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect();
                    let place = if !path.is_empty() {
                        path.join(" > ")
                    } else {
                        hit["page_from"].as_i64().map(|p| format!("{p}쪽")).unwrap_or_default()
                    };
                    let score = hit["rerank_score"].as_f64().or(hit["fused_score"].as_f64()).unwrap_or(0.0);
                    let row = format!("             {}. {score:.3}  {}  {}", hit["final_rank"],
                                      head(hit["title"].as_str().unwrap_or(""), 40), head(&place, 50));
                    self.say(format!("{}", self.dim(&row)));
                }
            }
        }
        // 명령 실행 결과: 실제 출력을 터미널처럼 보여준다
        if kind == "tool_result" && name == "run_command" && p["ok"].as_bool().unwrap_or(false) {
            let result = &p["result"];
            for (stream, color) in [("stdout", "2"), ("stderr", "31")] {
                let lines: Vec<&str> = result[stream].as_str().unwrap_or("").trim_end().lines().collect();
                for text in lines.iter().take(30) {
                    self.say(format!("{}", self.paint(color, &format!("             {}", head(text, 200)))));
                }
                if lines.len() > 30 {
                    self.say(format!("{}", self.dim(&format!("             … {}줄 생략", lines.len() - 30))));
                }
            }
            if result["exit_code"].as_i64() != Some(0) {
                let late = if result["timed_out"].as_bool().unwrap_or(false) { " · 시간 초과" } else { "" };
                self.say(format!("{}", self.paint("31", &format!("             종료 코드 {}{late}", result["exit_code"]))));
            }
        }
        if self.raw && (kind == "llm_request" || kind == "llm_response") {
            let body = if kind == "llm_request" { &p["request"] } else { &p["message"] };
            self.say(format!("{}", self.dim(&serde_json::to_string_pretty(body).unwrap_or_default())));
        }
    }

    // ── 질문 실행 ─────────────────────────────────────────────────────────────
    /// 실행을 만들고, 그 실행의 단계 흐름을 연다.
    async fn begin(&mut self, question: &str) -> Result<Active, String> {
        // 세션 id를 같이 보내면 서버가 그 세션의 이전 대화를 이어 붙인다. 없으면 새 세션이 만들어진다.
        let body = json!({"question": question, "model": self.model, "session_id": self.session});
        let created = self.post("/api/runs", body).await?;
        let run_id = created["run_id"].as_str().unwrap_or("").to_string();
        self.session = created["session_id"].as_str().map(String::from);
        let resp = self.http.get(format!("http://server/api/runs/{run_id}/events")).send().await.map_err(|e| e.to_string())?;
        let stream = resp.bytes_stream().map(|piece| piece.map(|bytes| bytes.to_vec()).map_err(|e| e.to_string()));
        Ok(Active { run_id, stream: Box::pin(stream), buffer: Vec::new(), event_name: String::new(), started: Instant::now(),
                    steps: 0, input: 0, output: 0, cancelled: None })
    }

    /// 서버가 보낸 조각을 받아 단계마다 한 줄씩 찍는다(SSE: "event: 이름" 줄과 "data: 내용" 줄이 번갈아 온다).
    /// 실행이 끝났다는 표시를 받으면 true.
    async fn feed(&mut self, active: &mut Active, piece: Vec<u8>) -> bool {
        active.buffer.extend_from_slice(&piece);
        while let Some(newline) = active.buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = active.buffer.drain(..=newline).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end();
            if let Some(name) = line.strip_prefix("event:") {
                active.event_name = name.trim().to_string();
            } else if let Some(data) = line.strip_prefix("data:") {
                if active.event_name == "end" {
                    return true;
                }
                if active.event_name == "trace" {
                    if let Ok(event) = serde_json::from_str::<Value>(data.trim()) {
                        // 상태 줄에 보여 줄 숫자를 모은다
                        let p = &event["payload"];
                        match event["kind"].as_str() {
                            Some("run_start") => {
                                if let (Some(tokens), Some(budget)) = (p["history"]["tokens"].as_i64(), p["history"]["budget"].as_i64()) {
                                    self.history = Some((tokens, budget));
                                }
                            }
                            Some("llm_response") => {
                                active.steps += 1;
                                active.input += p["usage"]["prompt_tokens"].as_i64().unwrap_or(0);
                                active.output += p["usage"]["completion_tokens"].as_i64().unwrap_or(0);
                            }
                            _ => {}
                        }
                        self.line(&event).await;
                    }
                }
            }
        }
        false
    }

    async fn cancel(&mut self, active: &mut Active) {
        if active.cancelled.is_some() {
            return;
        }
        active.cancelled = Some(Instant::now());
        match self.post(&format!("/api/runs/{}/cancel", active.run_id), json!({})).await {
            Ok(_) => self.say(self.paint("31", "  중단 요청")),
            Err(error) => self.say(self.paint("31", &format!("  중단 요청 실패: {error}"))),
        }
    }

    /// 끝난 실행의 답과 요약 줄을 찍는다.
    async fn finish(&mut self, active: Active) -> Result<(), String> {
        let run = self.get(&format!("/api/runs/{}", active.run_id)).await?["run"].clone();
        if run["status"] == "done" {
            self.say(format!("\n{}\n", run["answer"].as_str().unwrap_or("")));
        } else if let Some(error) = run["error"].as_str() {
            self.say(self.paint("31", &format!("\n  {error}\n")));
        }
        self.turns = run["session_turn"].as_u64().unwrap_or(self.turns);
        self.last_tokens = Some((run["input_tokens"].as_i64().unwrap_or(0), run["output_tokens"].as_i64().unwrap_or(0)));
        let summary = format!("  세션 {} {}번째 · 실행 {} · 모델 호출 {} · 입력 {} 출력 {} 토큰 · {:.1}s",
                              head(run["session_id"].as_str().unwrap_or("-"), 8), run["session_turn"], head(&active.run_id, 8),
                              run["step_count"], run["input_tokens"], run["output_tokens"], active.started.elapsed().as_secs_f64());
        self.say(self.dim(&summary));
        Ok(())
    }

    /// 질문 하나를 끝까지 실행한다(한 번만 실행하는 방식과, 터미널이 아닐 때 쓴다).
    async fn ask(&mut self, question: &str) -> Result<(), String> {
        let mut active = self.begin(question).await?;
        loop {
            tokio::select! {
                piece = active.stream.next() => match piece {
                    Some(Ok(piece)) => {
                        if self.feed(&mut active, piece).await {
                            break;
                        }
                    }
                    Some(Err(error)) => return Err(error),
                    None => break,
                },
                _ = tokio::signal::ctrl_c() => {
                    self.cancel(&mut active).await;
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    break;
                }
            }
        }
        self.finish(active).await
    }

    /// 지난 세션으로 들어간다: 그 세션의 질문과 답을 먼저 화면에 다시 보여 주고, 다음 질문부터 그 대화를 이어간다.
    /// (/resume 과 /runs 가 같이 쓴다)
    async fn enter_session(&mut self, id: &str) -> Result<(), String> {
        let past = self.get(&format!("/api/sessions/{id}/runs")).await?;
        self.say(format!("{}", self.dim(&format!("── 세션 {} 지난 대화 ──", head(id, 8)))));
        for r in past.as_array().into_iter().flatten() {
            self.say(format!("{} {}", self.paint("1", ">"), r["question"].as_str().unwrap_or("")));
            match r["status"].as_str().unwrap_or("") {
                "done" => {
                    self.say(format!("{}", self.dim(&format!("  모델 호출 {}회", r["step_count"]))));
                    self.say(format!("{}\n", r["answer"].as_str().unwrap_or("").trim()));
                }
                // 끝까지 가지 못한 실행은 다음 질문에 함께 들어가지 않는다
                other => self.say(format!("{}\n", self.dim(&format!("  ({other} — 대화에 포함 안 됨)")))),
            }
        }
        self.session = Some(id.to_string());
        self.turns = past.as_array().map_or(0, |runs| runs.len() as u64);
        self.last_tokens = None;
        self.say(format!("{}", self.dim(&format!("── 세션 {} 이어가기 — 다음 질문부터 위 대화가 함께 들어감 ──", head(id, 8)))));
        Ok(())
    }

    // ── 명령 ──────────────────────────────────────────────────────────────────
    /// 명령을 처리한다. 종료 명령이면 false.
    async fn command(&mut self, text: &str) -> Result<bool, String> {
        let (name, arg) = text.split_once(' ').unwrap_or((text, ""));
        let arg = arg.trim();
        match name {
            "/quit" | "/exit" | "/q" => return Ok(false),
            "/help" => self.say(format!("{}", help())),
            "/model" => {
                if self.models.iter().any(|m| m == arg) {
                    self.model = arg.to_string();
                } else if !arg.is_empty() {
                    self.say(format!("{}", self.paint("31", &format!("허용 모델 아님: {arg}"))));
                }
                for model in &self.models {
                    self.say(format!("  {} {model}", if *model == self.model { "*" } else { " " }));
                }
            }
            "/tools" => {
                for tool in &self.tools {
                    self.say(format!("{}", serde_json::to_string_pretty(tool).unwrap_or_default()));
                }
            }
            "/docs" => {
                let docs = self.get("/api/documents").await?;
                let docs = docs.as_array().cloned().unwrap_or_default();
                for d in &docs {
                    self.say(format!("  {:>3}  {:<8} 조각 {:>3}  {}  {}", d["id"], d["source_type"].as_str().unwrap_or(""), d["chunks"],
                             head(d["title"].as_str().unwrap_or(""), 50), self.dim(&head(d["source_uri"].as_str().unwrap_or(""), 60))));
                }
                let footer = if docs.is_empty() { "  등록된 문서 없음".to_string() } else { format!("  문서 {}건", docs.len()) };
                self.say(format!("{}", self.dim(&footer)));
            }
            "/add" => {
                if arg.is_empty() {
                    self.say(format!("사용: /add <주소>"));
                } else {
                    let job_id = self.post("/api/documents/url", json!({"url": arg})).await?["job_id"].clone();
                    let job = loop {
                        let job = self.get(&format!("/api/ingest-jobs/{job_id}")).await?;
                        if job["status"] != "running" {
                            break job;
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    };
                    let state = match job["status"].as_str() {
                        Some("done") => "등록 완료",
                        Some("skipped") => "변경 없음",
                        _ => "등록 실패",
                    };
                    self.say(format!("  {state} · 조각 {} {}", job["chunk_count"].as_i64().unwrap_or(0),
                             self.paint("31", job["error"].as_str().unwrap_or(""))));
                }
            }
            "/search" => {
                if arg.is_empty() {
                    self.say(format!("사용: /search <검색어>"));
                } else {
                    let res = self.post("/api/search", json!({"query": arg, "top_k": 5})).await?;
                    let times: Vec<String> = res["timings_ms"].as_object().into_iter().flatten()
                        .map(|(k, v)| format!("{k} {}", took(v.as_i64()))).collect();
                    let cands = res["candidates"].as_array().cloned().unwrap_or_default();
                    self.say(format!("{}", self.dim(&format!("  {} · 후보 {}", times.join(" "), cands.len()))));
                    self.say(format!("{}", self.dim("  최종  벡터 키워드 재순위  문서 · 위치")));
                    let cell = |v: &Value| v.as_i64().map(|n| n.to_string()).unwrap_or_else(|| "-".to_string());
                    for c in cands.iter().filter(|c| !c["final_rank"].is_null()) {
                        let path: Vec<&str> = c["heading_path"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).collect();
                        let place = if !path.is_empty() {
                            path.join(" > ")
                        } else {
                            c["page_from"].as_i64().map(|p| format!("{p}쪽")).unwrap_or_default()
                        };
                        let rerank = c["rerank_score"].as_f64().map(|s| format!("{s:.3}")).unwrap_or_else(|| "-".to_string());
                        self.say(format!("  {:>4}  {:>4} {:>6} {:>6}  {}  {}", cell(&c["final_rank"]), cell(&c["vector_rank"]),
                                 cell(&c["keyword_rank"]), rerank, head(c["title"].as_str().unwrap_or(""), 36), self.dim(&head(&place, 44))));
                    }
                }
            }
            "/runs" => {
                // 최근 실행을 보여 주고, 하나를 고르면 그 실행이 속한 세션을 이어간다.
                let runs = self.get("/api/runs?limit=30").await?;
                let runs: Vec<&Value> = runs.as_array().into_iter().flatten().collect();
                let rows: Vec<String> = runs
                    .iter()
                    .map(|r| {
                        let session = r["session_id"].as_str();
                        let mark = if session.is_some() && session == self.session.as_deref() { "*" } else { " " };
                        let at = r["started_label"].as_str().unwrap_or("");
                        format!("{mark}{:<8} {:>2}번째 {:<9} {}  {}", session.map(|s| head(s, 8)).unwrap_or_else(|| "세션없음".into()),
                                r["session_turn"].as_u64().unwrap_or(0), r["status"].as_str().unwrap_or(""), at,
                                head(&r["question"].as_str().unwrap_or("").replace('\n', " "), 60))
                    })
                    .collect();
                if self.tui {
                    // 목록을 띄운다. 고르면(Enter) 그 실행의 세션으로 들어간다 — 처리는 repl 의 키 처리에 있다.
                    let ids = runs.iter().map(|r| r["session_id"].as_str().map(String::from)).collect();
                    self.picker = Some((Picker::new("최근 실행 — ↑↓ 고르기 · Enter 그 세션 이어가기 · Esc 닫기  (* 지금 세션)", rows), ids));
                } else {
                    rows.iter().take(10).for_each(|row| self.say(format!("  {row}")));
                }
            }
            "/resume" => {
                // 세션 목록에서 하나를 골라 그 세션으로 들어간다(지난 대화를 다시 보여 주고, 다음 질문부터 이어간다).
                let sessions = self.get("/api/sessions?limit=30").await?;
                let sessions: Vec<&Value> = sessions.as_array().into_iter().flatten().collect();
                if sessions.is_empty() {
                    self.say(format!("  이어갈 세션 없음"));
                    return Ok(true);
                }
                let rows: Vec<String> = sessions
                    .iter()
                    .map(|s| {
                        let id = s["id"].as_str().unwrap_or("");
                        let mark = if Some(id) == self.session.as_deref() { "*" } else { " " };
                        let at = s["last_label"].as_str().unwrap_or("");
                        format!("{mark}{} {}  질문 {:>2}개  {}", head(id, 8), at, s["turns"].as_u64().unwrap_or(0),
                                head(&s["first_question"].as_str().unwrap_or("").replace('\n', " "), 60))
                    })
                    .collect();
                // 인자로 세션 id 앞부분을 주면 목록 없이 바로 간다: /resume 3cd9
                if !arg.is_empty() {
                    match sessions.iter().find_map(|s| s["id"].as_str().filter(|id| id.starts_with(arg))) {
                        Some(id) => {
                            let id = id.to_string();
                            self.enter_session(&id).await?;
                        }
                        None => self.say(format!("  없는 세션: {arg}")),
                    }
                } else if self.tui {
                    let ids = sessions.iter().map(|s| s["id"].as_str().map(String::from)).collect();
                    self.picker = Some((Picker::new("세션 — ↑↓ 고르기 · Enter 들어가기 · Esc 닫기  (* 지금 세션)", rows), ids));
                } else {
                    rows.iter().take(10).for_each(|row| self.say(format!("  {row}")));
                    self.say(self.dim("  들어가려면: /resume <세션 id 앞부분>"));
                }
            }
            "/new" => {
                self.session = None;
                self.turns = 0;
                self.last_tokens = None;
                self.history = None;
                self.say(format!("  새 세션 — 다음 질문부터 이전 대화를 잊음"));
            }
            "/raw" => {
                self.raw = !self.raw;
                self.say(format!("  원문 JSON 표시 {}", if self.raw { "켬" } else { "끔" }));
            }
            other => self.say(format!("없는 명령: {other}  (/help)")),
        }
        Ok(true)
    }

    /// 상태 줄에 찍을 글. 실행 중에는 경과 시간과 지금까지 쓴 토큰을, 아닐 때는 세션과 직전 실행의 토큰을 보여 준다.
    fn status(&self, active: Option<&Active>, waiting: usize) -> String {
        let session = match &self.session {
            Some(id) => format!("세션 {} · 질문 {}개", head(id, 8), self.turns),
            None => "새 세션".to_string(),
        };
        // 폭이 좁으면 뒤쪽이 잘리므로, 지금 중요한 것부터 앞에 둔다
        let mut parts: Vec<String> = Vec::new();
        match active {
            Some(active) => {
                const SPIN: [&str; 8] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧"];
                let elapsed = active.started.elapsed();
                let spin = SPIN[(elapsed.as_millis() / 150) as usize % SPIN.len()];
                let state = if active.cancelled.is_some() { "중단 중" } else { "실행 중 (Esc 중단)" };
                parts.push(format!("{spin} {state} {}s", elapsed.as_secs()));
                parts.push(format!("모델 호출 {} · 입력 {} 출력 {} 토큰", active.steps, num(active.input), num(active.output)));
                if waiting > 0 {
                    parts.push(format!("대기 {waiting}건"));
                }
                parts.push(session);
            }
            None => {
                parts.push(session);
                if let Some((input, output)) = self.last_tokens {
                    parts.push(format!("직전 입력 {} 출력 {} 토큰", num(input), num(output)));
                }
            }
        }
        if let Some((tokens, budget)) = self.history {
            parts.push(format!("이전 대화 {}/{}", num(tokens), num(budget)));
        }
        parts.push(format!("모델 {}", self.model));
        parts.join(" · ")
    }

    /// 대화형 화면. 터미널 아래쪽에 입력창과 상태 줄을 고정하고, 출력은 그 위로 쌓는다.
    /// 실행 중에도 입력을 받을 수 있다: 친 것은 기다렸다가 실행이 끝나면 차례로 처리한다.
    async fn repl(&mut self) {
        if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            return self.repl_plain().await;
        }
        let mut ui = match Ui::start() {
            Ok(ui) => ui,
            Err(error) => {
                eprintln!("화면을 열 수 없음: {error}");
                return;
            }
        };
        self.tui = true;
        let names: Vec<&str> = self.tools.iter().filter_map(|t| t["function"]["name"].as_str()).collect();
        self.say(format!("Agent Scratch · 모델 {} · 툴 {}", self.model, names.join(", ")));
        self.say(self.dim("/ 를 치면 명령 목록 · /resume 지난 세션 · /quit 종료"));

        let mut editor = Editor::new(COMMANDS);
        let mut waiting: VecDeque<String> = VecDeque::new(); // 실행을 기다리는 입력
        let mut active: Option<Active> = None;
        let mut dirty = true;
        let mut drawn = Instant::now();
        'main: loop {
            // 모아 둔 출력을 화면 위쪽에 넣고, 아래 영역을 다시 그린다
            let lines: Vec<String> = self.out.borrow_mut().drain(..).collect();
            for text in &lines {
                ui.print(text);
                dirty = true;
            }
            if dirty || (active.is_some() && drawn.elapsed() > Duration::from_millis(150)) {
                let status = self.status(active.as_ref(), waiting.len());
                ui.draw(&mut editor, self.picker.as_ref().map(|(picker, _)| picker), &status);
                dirty = false;
                drawn = Instant::now();
            }

            // 한가하면 기다리던 입력을 하나 꺼내 실행한다
            if active.is_none() && self.picker.is_none() {
                if let Some(text) = waiting.pop_front() {
                    self.say(format!("\n{} {text}", self.paint("1", ">")));
                    if text.starts_with('/') {
                        match self.command(&text).await {
                            Ok(true) => {}
                            Ok(false) => break 'main,
                            Err(error) => self.say(self.paint("31", &format!("  오류: {error}"))),
                        }
                    } else {
                        match self.begin(&text).await {
                            Ok(started) => active = Some(started),
                            Err(error) => self.say(self.paint("31", &format!("  오류: {error}"))),
                        }
                    }
                    dirty = true;
                    continue;
                }
            }

            // 실행 중이면 서버가 보내는 단계를 받는다(키를 놓치지 않게 잠깐씩만 기다린다)
            if let Some(running) = active.as_mut() {
                let piece = tokio::select! {
                    piece = running.stream.next() => Some(piece),
                    _ = tokio::time::sleep(Duration::from_millis(30)) => None,
                };
                let got = piece.is_some();
                let ended = match piece {
                    None => running.cancelled.is_some_and(|at| at.elapsed() > Duration::from_secs(5)),
                    Some(Some(Ok(piece))) => self.feed(running, piece).await,
                    Some(Some(Err(error))) => {
                        self.say(self.paint("31", &format!("  연결 끊김: {error}")));
                        true
                    }
                    Some(None) => true,
                };
                if ended {
                    if let Some(done) = active.take() {
                        if let Err(error) = self.finish(done).await {
                            self.say(self.paint("31", &format!("  오류: {error}")));
                        }
                    }
                }
                if got {
                    dirty = true;
                }
            } else if !event::poll(Duration::from_millis(50)).unwrap_or(false) {
                continue;
            }

            // 키 입력
            while event::poll(Duration::ZERO).unwrap_or(false) {
                let Ok(input) = event::read() else { break 'main };
                dirty = true;
                let key = match input {
                    Event::Paste(text) => {
                        if self.picker.is_none() {
                            editor.paste(&text);
                        }
                        continue;
                    }
                    Event::Key(key) if key.kind != KeyEventKind::Release => key,
                    _ => continue, // 창 크기 변경 등은 다시 그리기만 한다
                };
                // 고르기 목록이 떠 있으면 목록이 키를 받는다
                if let Some((picker, _)) = self.picker.as_mut() {
                    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                    match key.code {
                        KeyCode::Up => picker.up(),
                        KeyCode::Down => picker.down(),
                        KeyCode::Enter => {
                            if let Some((picker, ids)) = self.picker.take() {
                                let outcome = match ids.get(picker.sel).cloned().flatten() {
                                    Some(id) => self.enter_session(&id).await,
                                    None => Ok(self.say("  세션 기능 이전의 실행 — 이어갈 수 없음".to_string())),
                                };
                                if let Err(error) = outcome {
                                    self.say(self.paint("31", &format!("  오류: {error}")));
                                }
                            }
                        }
                        KeyCode::Esc | KeyCode::Char('q') => self.picker = None,
                        KeyCode::Char('c') | KeyCode::Char('d') if ctrl => self.picker = None,
                        _ => {}
                    }
                    continue;
                }
                match editor.key(key) {
                    Key::None => {}
                    Key::Submit(text) => {
                        let text = text.trim();
                        if !text.is_empty() {
                            waiting.push_back(text.to_string());
                        }
                    }
                    Key::Close => break 'main,
                    stop @ (Key::Interrupt | Key::Escape) => match active.as_mut() {
                        // 실행 중이면 중단, 아니면 Ctrl+C 는 치던 것을 지운다
                        Some(running) => self.cancel(running).await,
                        None if matches!(stop, Key::Interrupt) => {
                            if editor.is_empty() {
                                self.say(self.dim("  종료: /quit 또는 Ctrl+D"));
                            }
                            editor.clear();
                        }
                        None => {}
                    },
                }
            }
        }
        ui.close();
        self.tui = false;
    }

    /// 터미널이 아닐 때(파이프 등): 한 줄씩 읽어 실행하고 그대로 찍는다.
    async fn repl_plain(&mut self) {
        loop {
            let mut line = String::new();
            match std::io::stdin().read_line(&mut line) {
                Ok(n) if n > 0 => {}
                _ => return,
            }
            let text = line.trim();
            if text.is_empty() {
                continue;
            }
            let outcome = if text.starts_with('/') { self.command(text).await } else { self.ask(text).await.map(|_| true) };
            match outcome {
                Ok(true) => {}
                Ok(false) => return,
                Err(error) => self.say(self.paint("31", &format!("  오류: {error}"))),
            }
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut console = match Console::connect().await {
        Ok(console) => console,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let question: Vec<String> = std::env::args().skip(1).collect();
    if question.is_empty() {
        console.repl().await;
    } else if let Err(error) = console.ask(&question.join(" ")).await {
        eprintln!("오류: {error}");
        std::process::exit(1);
    }
}
