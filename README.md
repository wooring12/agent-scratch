<div align="center">

# agent-scratch

**프레임워크 없이 Rust로 밑바닥부터 구현한 AI 에이전트 루프 · 하이브리드 RAG · 격리 샌드박스 실행 플랫폼**

[![Rust](https://img.shields.io/badge/Rust-2021%20Edition-000000?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Axum](https://img.shields.io/badge/Server-Axum%200.8%20%2B%20Tokio-2f363d?logo=rust&logoColor=white)](https://github.com/tokio-rs/axum)
[![Ratatui](https://img.shields.io/badge/CLI%2FTUI-Ratatui%200.30-0969da?logo=rust&logoColor=white)](https://ratatui.rs/)
[![React](https://img.shields.io/badge/Web-React%2019%20%2B%20Vite%208-61DAFB?logo=react&logoColor=black)](https://react.dev/)
[![PostgreSQL](https://img.shields.io/badge/DB-PostgreSQL%2017%20%2B%20pgvector-4169E1?logo=postgresql&logoColor=white)](https://github.com/pgvector/pgvector)
[![Docker Compose](https://img.shields.io/badge/Runtime-Docker%20Compose%20Hardened-2496ED?logo=docker&logoColor=white)](./compose.yaml)

<br/>

<p>
  <a href="#quick-start">
    <img src="https://img.shields.io/badge/Quick%20Start-Setup%20%26%20Run-1f6feb?style=for-the-badge&logo=rocket&logoColor=white" alt="Quick Start"/>
  </a>
  <a href="#architecture">
    <img src="https://img.shields.io/badge/Architecture-System%20Map-8957e5?style=for-the-badge&logo=blueprint&logoColor=white" alt="Architecture"/>
  </a>
  <a href="#tech-stack">
    <img src="https://img.shields.io/badge/Tech%20Stack-Workspace-238636?style=for-the-badge&logo=stackshare&logoColor=white" alt="Tech Stack"/>
  </a>
</p>

[Demo](#demo) · [Tech Stack](#tech-stack) · [Architecture](#architecture) · [Key Features](#key-features) · [Installation](#download--installation) · [Quick Start](#quick-start) · [Structure](#project-structure) · [References](#references--inspirations)

</div>

---

## Demo

<div align="center">
  <img src="./docs/demo.gif" alt="agent-scratch demo" width="100%"/>
</div>

`agent-scratch`는 LangChain 같은 추상화 프레임워크 없이 **OpenAI 호환 HTTP 호출(`gateway.rs`), 스키마 기반 툴 레지스트리(`tools.rs`), 벡터+트라이그램 하이브리드 RAG(`search.rs`), 전 단계 실행 추적(`trace.rs` → SSE), 격리 샌드박스 실행기(`runner`)**를 3개 Rust 크레이트와 React 관제 콘솔로 직접 구현한 워크스페이스입니다.

---

## Tech Stack

<div align="center">

![Rust](https://img.shields.io/badge/Rust%202021-000000?style=for-the-badge&logo=rust&logoColor=white)
![Tokio](https://img.shields.io/badge/Tokio%201.54-2f363d?style=for-the-badge&logo=rust&logoColor=white)
![Axum](https://img.shields.io/badge/Axum%200.8-1f6feb?style=for-the-badge&logo=rust&logoColor=white)
![Ratatui](https://img.shields.io/badge/Ratatui%200.30-0969da?style=for-the-badge&logo=gnubash&logoColor=white)
![React](https://img.shields.io/badge/React%2019-20232A?style=for-the-badge&logo=react&logoColor=61DAFB)
![TypeScript](https://img.shields.io/badge/TypeScript%207-3178C6?style=for-the-badge&logo=typescript&logoColor=white)
![Vite](https://img.shields.io/badge/Vite%208-646CFF?style=for-the-badge&logo=vite&logoColor=white)
![PostgreSQL](https://img.shields.io/badge/PostgreSQL%2017%20%2B%20pgvector-4169E1?style=for-the-badge&logo=postgresql&logoColor=white)
![Nginx](https://img.shields.io/badge/Nginx%201.27-009639?style=for-the-badge&logo=nginx&logoColor=white)
![Docker](https://img.shields.io/badge/Docker%20Compose-2496ED?style=for-the-badge&logo=docker&logoColor=white)

</div>

---

## Architecture

<div align="center">
  <img src="./docs/architecture.svg" alt="agent-scratch architecture" width="100%"/>
</div>

> **Unix Domain Socket 우선 설계**: `agent-scratch-server`는 외부 TCP 포트를 직접 열지 않고 `run/api.sock`으로만 API를 제공합니다. React 웹 콘솔(`web`), Ratatui 명령창(`cli`), 웹 IDE(`code-server`)·터미널(`ttyd`)이 모두 같은 API와 실시간 SSE 스트림을 공유합니다.

---

## Key Features

| 영역 | 구현 방식 (`agent-scratch`) |
| :--- | :--- |
| **프레임워크 없는 에이전트 루프** | `crates/server/src/agent.rs`가 OpenAI 호환 `/chat/completions`를 직접 호출하고, `tool_calls` 실행·`max_steps` 제한·`tokio::sync::Notify` 즉시 취소를 제어 |
| **타입 안전 6-툴 레지스트리** | `tools.rs`에서 입력 Rust 구조체로부터 `schemars` JSON Schema 자동 생성 및 `serde`+`check()` 검증 수행 (`search_docs`, `read_document`, `list_documents`, `run_command`, `web_search`, `fetch_document`) |
| **하이브리드 RAG + RRF + 재순위** | `pgvector` HNSW 코사인 검색 + `pg_trgm` GIN 키워드 검색 결과를 RRF(`rrf_k`)로 융합한 뒤 게이트웨이 `/rerank` 모델로 재정렬하고 후보별 순위·점수를 `trace.retrieval_hit`에 기록 |
| **구조 인식 문서 적재 파이프라인** | Markdown, 일반 텍스트, PDF(`pdf-extract`), 웹 문서(`dom_smoothie` + `htmd`)를 문단/제목 경로 단위로 파싱하고 HuggingFace `tokenizers` 기준으로 청킹·임베딩 |
| **토큰 예산 기반 세션 이어가기** | `session.rs`가 이전 완료 실행을 이어 붙일 때 예산(`history_max_tokens`)을 넘기면 오래된 `tool` 결과부터 축약하고, 필요 시 가장 오래된 턴을 제외 |
| **전 단계 DB 추적 & SSE 스트리밍** | 모든 `llm_request`, `llm_response`, `tool_call`, `tool_result`, `retrieval` 이벤트를 `trace.event`에 저장하고 PostgreSQL `NOTIFY` → `Hub`로 CLI/웹에 실시간 전달 |
| **격리 샌드박스 & 자기 수정 핫스왑** | `sandbox` 컨테이너의 `agent-scratch-runner`가 `env_clear()`·`process_group(0)`·`SIGKILL` 타임아웃으로 셸 명령 실행; `/src/crates` 수정 시 `dev/watch.sh`가 `busy == 0` 대기 후 바이너리 안전 교체·실패 시 자동 롤백 |

---

## Download & Installation

현재 GitHub Release 바이너리는 별도로 배포되지 않으며, 소스 빌드 또는 `compose.yaml` 컨테이너 스택으로 구동합니다.

### 1. 저장소 클론 및 환경 파일 준비

```bash
git clone https://github.com/wooring12/agent-scratch.git
cd agent-scratch
```

`compose.yaml`은 호스트의 `${HOME}/.config/agent-scratch/` 경로에서 다음 설정 파일을 마운트합니다(저장소에 시크릿을 커밋하지 않음).

- `db.env`: `POSTGRES_DB`, `POSTGRES_USER`, `POSTGRES_PASSWORD`
- `gateway.env`: `GATEWAY_BASE_URL` (예: OpenAI 호환 게이트웨이 `/v1`), `GATEWAY_API_KEY`, `AGENT_MODELS`
- `searxng.env`, `searxng/settings.yml`, `searxng.htpasswd`: 웹 검색 프록시 설정
- `web-auth.conf`, `ide.env`, `term.env`, `term.htpasswd`: 웹 콘솔·IDE·터미널 인증 설정

### 2. Rust 워크스페이스 & 웹 프런트엔드 빌드

```bash
# Rust 3개 크레이트 (server, cli, runner) 빌드
cargo build --workspace

# 관제 웹 프런트엔드 빌드 (web/)
cd web && npm install && npm run build && cd ..
```

### 3. 컨테이너 스택 기동 및 DB 마이그레이션

```bash
# 서비스 기동 (server가 dev/watch.sh로 crates/를 감시·빌드 후 ./bin/에 배포)
docker compose up -d

# PostgreSQL 스키마 마이그레이션 적용 (001 ~ 009)
./scripts/migrate.sh
```

---

## Quick Start

### 1. 서버 헬스체크 (Unix Socket)

```bash
curl -sf --unix-socket run/api.sock http://x/api/health
# {"busy":0,"db":"ok"}
```

### 2. CLI / TUI 실행 (`agent-scratch`)

```bash
# 대화형 TUI 실행 (기본 소켓: /run/as/api.sock, 변경 시 AGENT_SCRATCH_API_SOCKET 지정)
AGENT_SCRATCH_API_SOCKET=./run/api.sock ./bin/agent-scratch

# 단발성 질문 실행
AGENT_SCRATCH_API_SOCKET=./run/api.sock ./bin/agent-scratch "등록된 문서 목록과 최근 실행을 요약해줘"
```

대화형 입력창에서 지원하는 슬래시 명령:

| 명령 | 설명 |
| :--- | :--- |
| `/help` | 명령 목록 및 조작 안내 |
| `/model [이름]` | 사용 가능한 모델 확인·변경 |
| `/tools` | 서버가 모델에 전달하는 툴 JSON Schema 확인 |
| `/docs` | 등록된 문서 목록 조회 |
| `/add <주소>` | 웹 URL 본문 추출 및 RAG 저장소 등록 |
| `/search <검색어>` | 벡터+키워드 RRF+재순위 검색 단계 단독 실행 |
| `/runs` · `/resume [세션]` | 최근 실행·세션 선택 및 대화 이어가기 |
| `/raw` · `/new` · `/quit` | 원문 JSON 표시 전환 / 새 세션 / 종료 |

### 3. 관제 웹 & 웹 IDE / 터미널 접속 (로컬 바인딩)

- **관제 웹 콘솔**: `http://127.0.0.1:4540` (`실행`, `문서`, `검색 시험`, `설정` 4개 탭)
- **웹 IDE (`code-server`)**: `http://127.0.0.1:4545`
- **웹 터미널 (`ttyd`)**: `http://127.0.0.1:4546`

---

## Project Structure

```text
agent-scratch/
├── Cargo.toml                     # Rust 워크스페이스 (server, cli, runner)
├── compose.yaml                   # server, web, sandbox, searxng, ide, term 스택 정의
├── crates/
│   ├── server/                    # agent-scratch-server (Axum HTTP/SSE, SQLx)
│   │   └── src/
│   │       ├── main.rs            # AppState 초기화, Unix socket 바인딩
│   │       ├── api.rs             # /api/runs, /sessions, /documents, /search 등
│   │       ├── agent.rs           # 프레임워크 없는 에이전트 루프 & 취소 제어
│   │       ├── tools.rs           # schemars 기반 6개 툴 레지스트리
│   │       ├── search.rs          # pgvector + pg_trgm + RRF + rerank
│   │       ├── ingest/            # parsers.rs, chunker.rs, service.rs
│   │       ├── gateway.rs         # OpenAI 호환 chat/embeddings/rerank 클라이언트
│   │       ├── session.rs         # 토큰 예산 기반 대화 이력 트리밍
│   │       ├── trace.rs           # trace.event 기록 & PG NOTIFY SSE Hub
│   │       ├── tokens.rs          # HuggingFace tokenizers 래퍼
│   │       ├── config.rs          # 환경변수 설정 로더
│   │       └── db.rs              # jsonb 응답 헬퍼 & vector 리터럴
│   ├── cli/                       # agent-scratch (Ratatui + Crossterm TUI/CLI)
│   │   └── src/{main.rs,tui.rs}
│   └── runner/                    # agent-scratch-runner (sandbox 컨테이너 실행기)
│       └── src/main.rs
├── db/
│   ├── init/001_extensions.sql    # vector, pg_trgm 확장 활성화
│   └── migrations/                # 001_init.sql ~ 009_agent_profile_v7_self_edit.sql
├── web/                           # React 19 + TypeScript 7 + Vite 8 관제 콘솔
│   ├── nginx.conf                 # 127.0.0.1:4540 → /api/ run/api.sock 프록시
│   └── src/pages/                 # RunsPage, DocumentsPage, SearchPage, SettingsPage
├── dev/                           # server 개발 컨테이너 & watch.sh 자동 빌드/롤백
├── sandbox/                       # 에이전트 전용 격리 실행 환경 Dockerfile
├── ide/                           # code-server + ttyd 공용 워크스페이스 이미지
├── ide-term-proxy.conf            # IDE/터미널 기본 인증 Nginx 프록시
├── searxng-proxy.conf             # SearXNG 인증·속도제한 Nginx 프록시
└── scripts/migrate.sh             # SQL 마이그레이션 순차 적용 스크립트
```

---

## References & Inspirations

| 프로젝트 / 라이브러리 | 용도 및 출처 |
| :--- | :--- |
| **Axum & Tokio** | 비동기 Rust 런타임 및 Unix 소켓 HTTP/SSE API 서버 — [tokio-rs/axum](https://github.com/tokio-rs/axum) |
| **SQLx** | 컴파일 타임 친화적 비동기 PostgreSQL 드라이버 — [launchbadge/sqlx](https://github.com/launchbadge/sqlx) |
| **pgvector** | PostgreSQL HNSW 벡터 유사도 인덱스 및 검색 — [pgvector/pgvector](https://github.com/pgvector/pgvector) |
| **Ratatui & Crossterm** | 터미널 에이전트 콘솔 TUI 및 이벤트 루프 — [ratatui/ratatui](https://github.com/ratatui/ratatui) |
| **schemars** | Rust 구조체 기반 툴 입력 JSON Schema 자동 생성 — [GREsau/schemars](https://github.com/GREsau/schemars) |
| **HuggingFace Tokenizers** | 정확한 청크 길이 계산 및 세션 대화 토큰 예산 산정 — [huggingface/tokenizers](https://github.com/huggingface/tokenizers) |
| **dom_smoothie & htmd** | 웹 페이지 본문 추출(Readability) 및 Markdown 변환 — [niklak/dom_smoothie](https://github.com/niklak/dom_smoothie) · [letientai299/htmd](https://github.com/letientai299/htmd) |
| **pdf-extract** | PDF 문서 텍스트 추출 — [jrmuizel/pdf-extract](https://github.com/jrmuizel/pdf-extract) |
| **SearXNG** | 프라이버시 중심 자체 호스팅 메타 웹 검색 엔진 — [searxng/searxng](https://github.com/searxng/searxng) |
| **code-server & ttyd** | 컨테이너 격리 웹 IDE 및 웹 터미널 — [coder/code-server](https://github.com/coder/code-server) · [tsl0922/ttyd](https://github.com/tsl0922/ttyd) |
| **React & Vite** | 실행 추적·문서 관리·하이브리드 검색 시험용 웹 콘솔 — [facebook/react](https://github.com/facebook/react) · [vitejs/vite](https://github.com/vitejs/vite) |

---

## License

현재 저장소 루트에 별도의 `LICENSE` 파일이 포함되어 있지 않습니다. 사용 및 배포 조건은 저장소 소유자에게 문의하세요.
