<div align="center">

# agent-scratch

**외부 프레임워크 없이 Rust로 직접 구현한 AI 에이전트 루프 · 하이브리드 RAG · 격리 샌드박스 실행 플랫폼**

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
  <img src="./docs/demo.gif" alt="agent-scratch web console demo" width="100%"/>
</div>

`agent-scratch`는 LangChain 같은 추상화 프레임워크에 의존하지 않고 **에이전트 실행 루프, 타입 안전 도구 레지스트리, 벡터+키워드 하이브리드 RAG, 전 단계 실행 추적(SSE), 격리 샌드박스 실행기**를 Rust 서버·CLI와 React 관제 콘솔로 처음부터 직접 구축한 플랫폼입니다. 질문 한 건이 모델 호출, 문서 검색, 셸 명령 실행을 거쳐 최종 응답에 도달하는 전 과정을 투명하게 관찰하고 검증할 수 있습니다.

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

> **Unix Domain Socket 우선 설계**: `agent-scratch-server`는 외부 TCP 포트를 열지 않고 로컬 소켓(`run/api.sock`)으로만 API를 제공합니다. React 관제 콘솔(`web`), Ratatui 터미널(`cli`), 웹 IDE(`code-server`)·터미널(`ttyd`)이 모두 같은 API와 실시간 SSE 스트림을 공유합니다.

---

## Key Features

| 영역 | 구현 방식 (`agent-scratch`) |
| :--- | :--- |
| **프레임워크 없는 에이전트 루프** | OpenAI 호환 `/chat/completions` API를 직접 호출해 도구 실행 루프, 최대 스텝 제한(`max_steps`), 진행 중 즉시 취소(`Notify`)까지 제어합니다. |
| **타입 안전 6종 도구 레지스트리** | Rust 구조체에서 JSON Schema(`schemars`)를 자동 생성하고 입력값을 사전 검증합니다 (`search_docs`, `read_document`, `list_documents`, `run_command`, `web_search`, `fetch_document`). |
| **하이브리드 RAG + RRF + 재순위** | `pgvector` HNSW 벡터 검색과 `pg_trgm` 키워드 검색 결과를 RRF로 융합한 뒤 `/rerank` 모델로 재정렬합니다. 최종 탈락 후보까지 단계별 순위·점수를 저장해 검색 품질을 분석할 수 있습니다. |
| **구조 인식 문서 적재 파이프라인** | Markdown, 텍스트, PDF(`pdf-extract`), 웹 페이지(`dom_smoothie` + `htmd`)를 제목 계층과 문단 경계 단위로 파싱하고 HuggingFace 토크나이저 기준으로 청킹·임베딩합니다. |
| **토큰 예산 기반 세션 이어가기** | 이전 대화를 이어갈 때 토큰 예산(`history_max_tokens`)을 넘으면 오래된 도구 실행 결과부터 단계적으로 축약해 문맥 한도를 안정적으로 유지합니다. |
| **전 단계 실행 추적 & 실시간 스트리밍** | 모든 모델 요청·응답·도구 호출·검색 이벤트를 DB에 기록하고 PostgreSQL `NOTIFY` 기반 SSE로 웹 콘솔과 CLI에 실시간 전송합니다. |
| **격리 샌드박스 & 안전한 무중단 교체** | 별도 `sandbox` 컨테이너의 `agent-scratch-runner`가 환경변수 초기화·프로세스 그룹 격리·타임아웃 종료로 셸 명령을 실행합니다. 코드 수정 시 진행 중인 실행이 끝날 때까지 대기한 뒤 바이너리를 교체하고, 실패하면 자동 롤백합니다. |

---

## Download & Installation

별도 공개 릴리스 바이너리는 배포하지 않으며, 소스 빌드 또는 `compose.yaml` 컨테이너 스택으로 구동합니다.

### 1. 저장소 클론 및 환경 파일 준비

```bash
git clone https://github.com/wooring12/agent-scratch.git
cd agent-scratch
```

`compose.yaml`은 호스트의 `${HOME}/.config/agent-scratch/` 경로에서 아래 설정 파일을 마운트합니다(비밀값은 저장소에 포함하지 않음).

- `db.env`: `POSTGRES_DB`, `POSTGRES_USER`, `POSTGRES_PASSWORD`
- `gateway.env`: `GATEWAY_BASE_URL` (OpenAI 호환 게이트웨이 `/v1`), `GATEWAY_API_KEY`, `AGENT_MODELS`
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

# PostgreSQL 스키마 마이그레이션 적용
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
| `/tools` | 서버가 모델에 전달하는 도구 JSON Schema 확인 |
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
│   └── migrations/                # PostgreSQL 스키마 및 프로필 마이그레이션 SQL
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
| **Ratatui & Crossterm** | 터미널 에이전트 콘솔 TUI 및 이벤트 루프 — [ratatui/ratatui](https://ratatui.rs/) |
| **schemars** | Rust 구조체 기반 도구 입력 JSON Schema 자동 생성 — [GREsau/schemars](https://github.com/GREsau/schemars) |
| **HuggingFace Tokenizers** | 정확한 청크 길이 계산 및 세션 대화 토큰 예산 산정 — [huggingface/tokenizers](https://github.com/huggingface/tokenizers) |
| **dom_smoothie & htmd** | 웹 페이지 본문 추출(Readability) 및 Markdown 변환 — [niklak/dom_smoothie](https://github.com/niklak/dom_smoothie) · [letientai299/htmd](https://github.com/letientai299/htmd) |
| **pdf-extract** | PDF 문서 텍스트 추출 — [jrmuizel/pdf-extract](https://github.com/jrmuizel/pdf-extract) |
| **SearXNG** | 프라이버시 중심 자체 호스팅 메타 웹 검색 엔진 — [searxng/searxng](https://github.com/searxng/searxng) |
| **code-server & ttyd** | 컨테이너 격리 웹 IDE 및 웹 터미널 — [coder/code-server](https://github.com/coder/code-server) · [tsl0922/ttyd](https://github.com/tsl0922/ttyd) |
| **React & Vite** | 실행 추적·문서 관리·하이브리드 검색 시험용 웹 콘솔 — [facebook/react](https://github.com/facebook/react) · [vitejs/vite](https://github.com/vitejs/vite) |

---

## License

현재 저장소 루트에 별도의 `LICENSE` 파일이 포함되어 있지 않습니다. 사용 및 배포 조건은 저장소 소유자에게 문의하세요.
