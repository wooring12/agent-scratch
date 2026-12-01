//! 명령 실행기. 격리 컨테이너 안에서 돌면서, 소켓으로 받은 셸 명령을 /work 에서 실행하고 결과를 돌려준다.
//!
//!     POST /run  {"command": "...", "timeout_s": 30}
//!       → {"exit_code": 0, "stdout": "...", "stderr": "...", "timed_out": false, "duration_ms": 12, "truncated": false}
//!
//! 서버의 run_command 툴만 이 소켓에 붙는다.
//! 자기 실행 파일이 새로 빌드되어 바뀌면, 돌리던 명령이 없을 때 스스로 끝나 컨테이너가 새 파일로 다시 뜬다.
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::ExitStatusExt;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::process::Command;

const WORKDIR: &str = "/work";
const MAX_TIMEOUT: u64 = 900; // 빌드처럼 오래 걸리는 명령까지 허용한다
/// 지금 돌리고 있는 명령 수. 0일 때만 실행기를 새 파일로 바꾼다.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// 명령 하나가 도는 동안 ACTIVE를 올려 두는 표시. 어떤 길로 끝나든 내려간다.
struct Busy;
impl Busy {
    fn start() -> Self {
        ACTIVE.fetch_add(1, Ordering::SeqCst);
        Busy
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 실행 파일이 바뀌었는지 알아보는 표(파일 번호, 고친 시각).
fn stamp(path: &std::path::Path) -> Option<(u64, i64)> {
    std::fs::metadata(path).ok().map(|m| (m.ino(), m.mtime()))
}
const MAX_CHARS: usize = 12_000; // 출력 한 갈래(stdout/stderr)당 모델에게 돌려줄 최대 글자 수

fn default_timeout() -> u64 {
    30
}

#[derive(Deserialize)]
struct RunRequest {
    command: String,
    #[serde(default = "default_timeout")]
    timeout_s: u64,
}

/// 너무 긴 출력은 앞 2/3와 뒤 1/3만 남긴다. (잘랐는지 여부도 함께 돌려준다)
fn clip(bytes: &[u8]) -> (String, bool) {
    let text = String::from_utf8_lossy(bytes);
    let total = text.chars().count();
    if total <= MAX_CHARS {
        return (text.into_owned(), false);
    }
    let (head, tail) = (MAX_CHARS * 2 / 3, MAX_CHARS / 3);
    let first: String = text.chars().take(head).collect();
    let last: String = text.chars().skip(total - tail).collect();
    (format!("{first}\n… ({}자 생략) …\n{last}", total - head - tail), true)
}

async fn run(Json(request): Json<RunRequest>) -> (StatusCode, Json<Value>) {
    if request.command.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "잘못된 요청: command 없음"})));
    }
    let timeout = Duration::from_secs(request.timeout_s.clamp(1, MAX_TIMEOUT));
    let started = Instant::now();
    let _busy = Busy::start();

    let child = Command::new("bash")
        .arg("-c")
        .arg(&request.command)
        .current_dir(WORKDIR)
        .env_clear() // 실행기의 환경변수를 넘기지 않고, 필요한 것만 새로 준다
        .env("PATH", "/work/.local/bin:/work/.cargo/bin:/usr/local/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
        .env("HOME", WORKDIR)
        // Rust 빌드 도구: 도구 본체는 이미지에, 내려받은 라이브러리와 빌드 결과는 작업 폴더(하드디스크)에 둔다.
        .env("RUSTUP_HOME", "/usr/local/rustup")
        .env("CARGO_HOME", "/work/.cargo")
        .env("CARGO_TARGET_DIR", "/work/.build/target")
        .env("CARGO_BUILD_JOBS", "2")
        .env("LANG", "C.UTF-8")
        .env("PYTHONUNBUFFERED", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0) // 자식까지 한꺼번에 끝내려고 새 그룹으로 띄운다
        .kill_on_drop(true)
        .spawn();
    let child = match child {
        Ok(child) => child,
        Err(error) => return (StatusCode::OK, Json(json!({"exit_code": 127, "stdout": "", "stderr": format!("실행 실패: {error}"),
                                                           "timed_out": false, "duration_ms": 0, "truncated": false}))),
    };
    let group = child.id();
    let output = child.wait_with_output();
    tokio::pin!(output);

    let (result, timed_out) = tokio::select! {
        result = &mut output => (result, false),
        _ = tokio::time::sleep(timeout) => {
            if let Some(group) = group {
                // 제한 시간을 넘기면 그룹 전체를 강제 종료한다.
                unsafe { libc::killpg(group as i32, libc::SIGKILL) };
            }
            ((&mut output).await, true)
        }
    };
    let body = match result {
        Ok(output) => {
            let (stdout, cut_out) = clip(&output.stdout);
            let (stderr, cut_err) = clip(&output.stderr);
            // 신호로 끝난 경우는 -(신호 번호)로 알려 준다(예: 강제 종료 = -9).
            let exit_code = output.status.code().unwrap_or_else(|| -output.status.signal().unwrap_or(1));
            json!({"exit_code": exit_code, "stdout": stdout, "stderr": stderr, "timed_out": timed_out,
                   "duration_ms": started.elapsed().as_millis() as u64, "truncated": cut_out || cut_err})
        }
        Err(error) => json!({"exit_code": 1, "stdout": "", "stderr": format!("실행 오류: {error}"), "timed_out": timed_out,
                             "duration_ms": started.elapsed().as_millis() as u64, "truncated": false}),
    };
    (StatusCode::OK, Json(body))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let socket = std::env::var("RUNNER_SOCKET").unwrap_or_else(|_| "/run/sbx/runner.sock".to_string());
    let _ = std::fs::remove_file(&socket);
    let listener = tokio::net::UnixListener::bind(&socket)?;

    // 실행한 명령이 소켓 파일을 지우면 다시 연결할 수 없으므로, 없어지면 종료해 컨테이너가 다시 뜨게 한다.
    // 실행 파일이 새로 빌드되어 바뀐 경우에도, 돌리던 명령이 없으면 종료해 새 파일로 다시 뜬다.
    let watched = socket.clone();
    let own = std::env::current_exe().ok();
    let born = own.as_deref().and_then(stamp);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if !std::path::Path::new(&watched).exists() {
                std::process::exit(1);
            }
            if let (Some(path), Some(born)) = (own.as_deref(), born) {
                // 파일이 잠깐 안 보이는 순간(교체 중)은 넘어간다.
                if stamp(path).is_some_and(|now| now != born) && ACTIVE.load(Ordering::SeqCst) == 0 {
                    std::process::exit(0);
                }
            }
        }
    });

    let app = Router::new().route("/", get(|| async { Json(json!({"ok": true})) })).route("/run", post(run));
    axum::serve(listener, app).await?;
    Ok(())
}
