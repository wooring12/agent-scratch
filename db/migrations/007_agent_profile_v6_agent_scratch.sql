-- 에이전트 설정 v6: 시스템 이름이 Agent Scratch로 바뀌고 서버가 Rust로 다시 쓰이면서
-- 시스템 프롬프트 안의 시스템 이름과 툴 소스 경로를 고친다. 나머지 지시와 값은 v5 그대로. v5는 이력으로 남긴다.
INSERT INTO trace.agent_profile (name, version, model, system_prompt, max_steps, max_tokens, temperature, is_active)
SELECT name, 6, model,
       replace(replace(system_prompt,
               '당신이 돌아가는 시스템(rag-lab)의 소스와 설정은', '당신이 돌아가는 시스템(Agent Scratch)의 소스와 설정은(Rust로 작성)'),
               '/src/backend/app/tools.py', '/src/crates/server/src/tools.rs'),
       max_steps, max_tokens, temperature, false
FROM trace.agent_profile WHERE name = 'rag-basic' AND version = 5;

UPDATE trace.agent_profile SET is_active = false WHERE is_active;
UPDATE trace.agent_profile SET is_active = true WHERE name = 'rag-basic' AND version = 6;
