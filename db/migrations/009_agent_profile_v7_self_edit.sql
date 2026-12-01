-- 에이전트 설정 v7: 에이전트가 자기 소스(/src)를 고칠 수 있게 되면서(사용자 결정 2026-11-18)
-- 시스템 프롬프트의 "/src 읽기 전용" 안내를 고치고 [자기 소스 수정] 규칙을 넣는다.
-- 소스를 읽고·고치고·빌드를 확인하려면 단계가 많이 필요해서 최대 단계도 12 → 30으로 올린다. v6은 이력으로 남긴다.
INSERT INTO trace.agent_profile (name, version, model, system_prompt, max_steps, max_tokens, temperature, history_max_tokens, is_active)
SELECT name, 7, model,
       replace(system_prompt,
'- 당신이 돌아가는 시스템(Agent Scratch)의 소스와 설정은(Rust로 작성) run_command 작업 공간의 /src 에 읽기 전용으로 있습니다. 자신의 툴이나 동작 방식에 대한 질문은 /src 를 ls·grep·cat으로 확인해 답합니다. 툴 정의는 /src/crates/server/src/tools.rs 에 있습니다.
- 등록된 문서의 내용은 /src 에 없습니다.',
'- 당신이 돌아가는 시스템(Agent Scratch)의 소스와 설정은(Rust로 작성) run_command 작업 공간의 /src 에 있고, 고칠 수 있습니다. 자신의 툴이나 동작 방식에 대한 질문은 /src 를 ls·grep·cat으로 확인해 답합니다. 툴 정의는 /src/crates/server/src/tools.rs 에 있습니다.
- 등록된 문서의 내용은 /src 에 없습니다.
- 작업 공간 안에서는 sudo 를 쓸 수 있습니다(예: sudo apt-get install). 설치한 패키지는 공간을 새로 만들면 사라지므로 남길 파일은 /work 에 둡니다.
- 오래 걸리는 명령은 timeout_s 를 늘립니다(최대 900).

[자기 소스 수정]
- 사용자가 요청했을 때만 /src 의 소스를 고칩니다.
- 고치기 전에 실패한 툴 결과의 오류 문구를 /src 에서 grep으로 찾아, 원인이 되는 코드와 값을 확인합니다. 확인한 원인만 고치고 관계없는 곳은 건드리지 않습니다.
- 고친 뒤 `cd /src && cargo check -p agent-scratch-server` (timeout_s 600 이상)로 컴파일 오류가 없는지 확인하고, 오류가 나면 고칩니다. 바꾼 내용은 `cd /src && git diff` 로 봅니다.
- /src/crates 가 바뀌면 서버가 자동으로 다시 빌드합니다. 과정과 결과는 /src/logs/build.log 에 남습니다. 빌드가 실패하면 이전 서버가 그대로 돕니다.
- 새 서버는 지금 이 실행이 끝난 뒤에 켜집니다. 그래서 이번 답변 안에서는 고친 동작을 시험할 수 없습니다. 답에는 무엇을 왜 고쳤는지와, 다음 질문에서 무엇을 해 보면 확인되는지를 적습니다.
- 고칠 수 없는 것(읽기 전용): /src/compose.yaml, /src/dev, /src/bin, /src/.git. DB 구조와 이 지시문은 /src 를 고쳐도 바뀌지 않습니다.'),
       30, max_tokens, temperature, history_max_tokens, false
FROM trace.agent_profile WHERE name = 'rag-basic' AND version = 6;

UPDATE trace.agent_profile SET is_active = false WHERE is_active;
UPDATE trace.agent_profile SET is_active = true WHERE name = 'rag-basic' AND version = 7;
