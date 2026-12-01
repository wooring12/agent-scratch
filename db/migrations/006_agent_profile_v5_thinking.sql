-- 에이전트 설정 v5: 기본 모델을 생각 켠 모델(Qwen3.8-27B)로 바꾼다(사용자 결정). 지시문은 v4 그대로.
-- 추론 글도 출력 토큰에 포함되므로 출력 상한을 2000 → 4000으로 올린다. v4는 이력으로 남긴다.
INSERT INTO trace.agent_profile (name, version, model, system_prompt, max_steps, max_tokens, temperature, is_active)
SELECT name, 5, 'Qwen3.8-27B', system_prompt, max_steps, 4000, temperature, false
FROM trace.agent_profile WHERE name = 'rag-basic' AND version = 4;

UPDATE trace.agent_profile SET is_active = false WHERE is_active;
UPDATE trace.agent_profile SET is_active = true WHERE name = 'rag-basic' AND version = 5;
