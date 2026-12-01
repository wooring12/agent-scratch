-- Agent Scratch 초기 스키마 (처음 이름은 rag-lab)
--   rag   : 문서 원문, 조각, 임베딩, 조각·검색 설정(버전 관리)
--   trace : 에이전트 실행 1건(run)과 그 안의 모든 단계(event), 검색 후보 점수(retrieval_hit)

CREATE SCHEMA rag;
CREATE SCHEMA trace;

-- ── 설정(바뀔 수 있는 값은 행으로 두고 버전을 올린다) ──────────────────────────
CREATE TABLE rag.embedding_model (
    id          smallint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name        text NOT NULL UNIQUE,            -- 게이트웨이 모델 이름
    dim         integer NOT NULL CHECK (dim > 0),
    created_at  timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE rag.chunk_profile (                 -- 조각 나누는 기준
    id              integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name            text NOT NULL,
    version         integer NOT NULL CHECK (version > 0),
    method          text NOT NULL CHECK (method IN ('structure', 'fixed')),
    max_tokens      integer NOT NULL CHECK (max_tokens > 0),
    overlap_tokens  integer NOT NULL DEFAULT 0 CHECK (overlap_tokens >= 0 AND overlap_tokens < max_tokens),
    params          jsonb NOT NULL DEFAULT '{}',
    is_active       boolean NOT NULL DEFAULT false,
    created_at      timestamptz NOT NULL DEFAULT now(),
    UNIQUE (name, version)
);
CREATE UNIQUE INDEX chunk_profile_one_active ON rag.chunk_profile ((true)) WHERE is_active;

CREATE TABLE rag.search_profile (                -- 검색 단계 설정
    id            integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name          text NOT NULL,
    version       integer NOT NULL CHECK (version > 0),
    vector_k      integer NOT NULL CHECK (vector_k >= 0),    -- 벡터 검색 후보 수
    keyword_k     integer NOT NULL CHECK (keyword_k >= 0),   -- 키워드 검색 후보 수
    rrf_k         integer NOT NULL DEFAULT 60 CHECK (rrf_k > 0),  -- 순위 합치기(RRF) 상수
    rerank_model  text,                                       -- NULL이면 재순위 생략
    final_k       integer NOT NULL CHECK (final_k > 0),      -- 최종 반환 조각 수
    params        jsonb NOT NULL DEFAULT '{}',
    is_active     boolean NOT NULL DEFAULT false,
    created_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (name, version),
    CHECK (vector_k + keyword_k > 0)
);
CREATE UNIQUE INDEX search_profile_one_active ON rag.search_profile ((true)) WHERE is_active;

-- ── 문서 ─────────────────────────────────────────────────────────────────────
CREATE TABLE rag.document (
    id            bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    source_type   text NOT NULL CHECK (source_type IN ('markdown', 'text', 'pdf', 'web')),
    source_uri    text NOT NULL,                 -- 파일 경로 또는 URL
    version       integer NOT NULL DEFAULT 1 CHECK (version > 0),  -- 같은 출처의 내용이 바뀌면 +1
    is_current    boolean NOT NULL DEFAULT true,
    title         text NOT NULL,
    content_hash  text NOT NULL,                 -- 추출한 본문의 sha256
    raw_text      text NOT NULL,                 -- 추출한 본문 전체(원문 열기 툴이 읽는다)
    meta          jsonb NOT NULL DEFAULT '{}',   -- 쪽 수, 수집 시각, HTTP 정보 등
    created_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (source_uri, version)
);
CREATE UNIQUE INDEX document_one_current ON rag.document (source_uri) WHERE is_current;

CREATE TABLE rag.ingest_job (                    -- 적재 1회의 상태·이력(실패 재처리 근거)
    id                bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    source_type       text NOT NULL,
    source_uri        text NOT NULL,
    document_id       bigint REFERENCES rag.document(id) ON DELETE SET NULL,
    chunk_profile_id  integer NOT NULL REFERENCES rag.chunk_profile(id),
    status            text NOT NULL DEFAULT 'running' CHECK (status IN ('running', 'done', 'skipped', 'failed')),
    chunk_count       integer,
    error             text,
    started_at        timestamptz NOT NULL DEFAULT now(),
    finished_at       timestamptz
);
CREATE INDEX ingest_job_started ON rag.ingest_job (started_at DESC);

CREATE TABLE rag.chunk (
    id                  bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    document_id         bigint NOT NULL REFERENCES rag.document(id) ON DELETE CASCADE,
    chunk_profile_id    integer NOT NULL REFERENCES rag.chunk_profile(id),
    seq                 integer NOT NULL CHECK (seq >= 0),   -- 문서 안 순서
    heading_path        text[] NOT NULL DEFAULT '{}',        -- 제목 경로(출처 표시용)
    page_from           integer,                             -- PDF 쪽 번호
    page_to             integer,
    char_start          integer NOT NULL,                    -- raw_text 안 위치
    char_end            integer NOT NULL,
    token_count         integer NOT NULL,
    content             text NOT NULL,
    embedding_model_id  smallint NOT NULL REFERENCES rag.embedding_model(id),
    embedding           vector(1024) NOT NULL,
    created_at          timestamptz NOT NULL DEFAULT now(),
    UNIQUE (document_id, chunk_profile_id, seq),
    CHECK (char_end > char_start)
);
CREATE INDEX chunk_embedding_hnsw ON rag.chunk USING hnsw (embedding vector_cosine_ops);
CREATE INDEX chunk_content_trgm   ON rag.chunk USING gin (content gin_trgm_ops);

-- ── 실행 기록 ────────────────────────────────────────────────────────────────
CREATE TABLE trace.run (
    id                 uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    question           text NOT NULL,
    model              text NOT NULL,
    search_profile_id  integer REFERENCES rag.search_profile(id),
    status             text NOT NULL DEFAULT 'running' CHECK (status IN ('running', 'done', 'failed', 'cancelled')),
    answer             text,
    error              text,
    step_count         integer NOT NULL DEFAULT 0,       -- 모델 호출 횟수
    input_tokens       integer NOT NULL DEFAULT 0,
    output_tokens      integer NOT NULL DEFAULT 0,
    meta               jsonb NOT NULL DEFAULT '{}',
    started_at         timestamptz NOT NULL DEFAULT now(),
    finished_at        timestamptz
);
CREATE INDEX run_started ON trace.run (started_at DESC);

CREATE TABLE trace.event (                        -- 실행 중 일어난 일 한 줄 = 한 행(추가만 한다)
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    run_id       uuid NOT NULL REFERENCES trace.run(id) ON DELETE CASCADE,
    seq          integer NOT NULL,                -- 실행 안 순서
    step         integer NOT NULL DEFAULT 0,      -- 몇 번째 모델 호출에 속하는지
    kind         text NOT NULL CHECK (kind IN ('run_start', 'llm_request', 'llm_response', 'tool_call',
                                               'tool_result', 'retrieval', 'final', 'error')),
    name         text,                            -- 툴 이름·모델 이름 등
    payload      jsonb NOT NULL DEFAULT '{}',
    duration_ms  integer,
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (run_id, seq)
);

CREATE TABLE trace.retrieval_hit (                -- 검색 1회에서 후보 조각이 단계별로 받은 순위·점수
    event_id       bigint NOT NULL REFERENCES trace.event(id) ON DELETE CASCADE,
    chunk_id       bigint NOT NULL REFERENCES rag.chunk(id) ON DELETE CASCADE,
    vector_rank    integer,
    vector_score   real,                          -- 코사인 유사도
    keyword_rank   integer,
    keyword_score  real,                          -- 글자 일치 유사도
    fused_score    real,                          -- 순위 합친 점수(RRF)
    rerank_score   real,
    final_rank     integer,                       -- 최종 반환 순위(NULL = 탈락)
    PRIMARY KEY (event_id, chunk_id)
);
CREATE INDEX retrieval_hit_chunk ON trace.retrieval_hit (chunk_id);

-- 새 event가 들어오면 알림을 보낸다(백엔드가 듣고 관제 웹으로 실시간 전달).
CREATE FUNCTION trace.notify_event() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('trace_event', json_build_object('run_id', NEW.run_id, 'id', NEW.id, 'seq', NEW.seq, 'kind', NEW.kind)::text);
    RETURN NULL;
END $$;
CREATE TRIGGER event_notify AFTER INSERT ON trace.event FOR EACH ROW EXECUTE FUNCTION trace.notify_event();

-- ── 초기 설정값 ──────────────────────────────────────────────────────────────
INSERT INTO rag.embedding_model (name, dim) VALUES ('Qwen3-Embedding-0.6B', 1024);
INSERT INTO rag.chunk_profile (name, version, method, max_tokens, overlap_tokens, is_active)
VALUES ('structure', 1, 'structure', 500, 50, true);
INSERT INTO rag.search_profile (name, version, vector_k, keyword_k, rrf_k, rerank_model, final_k, is_active)
VALUES ('hybrid-rerank', 1, 30, 30, 60, 'bge-reranker-v2-m3', 5, true);
