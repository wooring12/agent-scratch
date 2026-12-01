-- 세션(대화 이어가기).
--   trace.session        : 이어지는 대화 한 묶음
--   trace.run.session_id : 실행이 속한 세션(이 기능 전의 실행은 NULL)
--   trace.run.messages   : 그 실행에서 오간 메시지(질문 → 모델의 툴 요청 → 툴 결과 → … → 최종 답). 다음 질문 때 그대로 이어 붙인다.
--   trace.agent_profile.history_max_tokens : 이전 대화에 쓸 토큰 예산. 넘으면 오래된 툴 결과부터 줄인다.
CREATE TABLE trace.session (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    title       text NOT NULL,                      -- 첫 질문 앞부분
    created_at  timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE trace.run ADD COLUMN session_id uuid REFERENCES trace.session(id) ON DELETE SET NULL;
ALTER TABLE trace.run ADD COLUMN messages jsonb;
CREATE INDEX run_session ON trace.run (session_id, started_at);

ALTER TABLE trace.agent_profile
    ADD COLUMN history_max_tokens integer NOT NULL DEFAULT 60000 CHECK (history_max_tokens >= 0);
