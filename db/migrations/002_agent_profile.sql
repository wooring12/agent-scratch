-- 에이전트 설정(모델, 시스템 프롬프트, 반복 한도)을 버전으로 관리한다.
CREATE TABLE trace.agent_profile (
    id             integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name           text NOT NULL,
    version        integer NOT NULL CHECK (version > 0),
    model          text NOT NULL,                       -- 기본 모델(실행 때 바꿀 수 있다)
    system_prompt  text NOT NULL,
    max_steps      integer NOT NULL CHECK (max_steps BETWEEN 1 AND 30),  -- 모델 호출 최대 횟수
    max_tokens     integer NOT NULL CHECK (max_tokens > 0),              -- 모델 호출 1회의 출력 상한
    temperature    real NOT NULL DEFAULT 0.2 CHECK (temperature >= 0),
    is_active      boolean NOT NULL DEFAULT false,
    created_at     timestamptz NOT NULL DEFAULT now(),
    UNIQUE (name, version)
);
CREATE UNIQUE INDEX agent_profile_one_active ON trace.agent_profile ((true)) WHERE is_active;

ALTER TABLE trace.run ADD COLUMN agent_profile_id integer REFERENCES trace.agent_profile(id);

INSERT INTO trace.agent_profile (name, version, model, system_prompt, max_steps, max_tokens, temperature, is_active)
VALUES ('rag-basic', 1, 'Qwen3.8-27B-nothink',
$p$당신은 문서 저장소를 근거로 답하는 조수입니다.
- 문서 내용이 필요한 질문은 먼저 search_docs로 찾습니다. 결과가 부족하면 검색어를 바꿔 다시 찾거나 read_document로 앞뒤 원문을 확인합니다.
- 어떤 문서가 있는지 묻는 질문에는 list_documents를 씁니다.
- 인사나 잡담처럼 문서가 필요 없는 질문은 툴 없이 바로 답합니다.
- 답은 한국어로 간결하게 쓰고, 근거로 쓴 문서의 제목과 위치(제목 경로나 쪽)를 답 끝에 "출처:"로 적습니다.
- 문서에서 근거를 찾지 못하면 찾지 못했다고 말하고 추측으로 채우지 않습니다.$p$,
8, 2000, 0.2, true);
