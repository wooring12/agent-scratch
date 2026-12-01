import { useEffect, useState } from "react";
import { api } from "../api";
import { pretty } from "../format";
import type { Config } from "../types";

/** 현재 적용 중인 설정과 툴 정의를 보여준다(조회 전용). 값은 DB의 활성 설정 행에서 온다. */
export function SettingsPage() {
  const [config, setConfig] = useState<Config | null>(null);
  const [health, setHealth] = useState<{ db: string; gateway?: string; models?: string[] } | null>(null);
  const [error, setError] = useState("");

  useEffect(() => {
    api.config().then(setConfig, (e: Error) => setError(e.message));
    api.health().then(setHealth, (e: Error) => setError(e.message));
  }, []);

  return (
    <div className="split">
      <section className="pane">
        <h2>적용 설정</h2>
        <div className="scroll padded">
          {error && <p className="error">{error}</p>}
          {config && (
            <>
              <h4>연결 상태</h4>
              <dl className="kv">
                <dt>DB</dt>
                <dd>{health ? (health.db === "ok" ? "정상" : health.db) : "확인 중"}</dd>
                <dt>게이트웨이</dt>
                <dd>{health ? (health.gateway === "ok" ? "정상" : (health.gateway ?? "-")) : "확인 중"}</dd>
              </dl>

              <h4>
                에이전트 · {config.agent_profile.name} v{config.agent_profile.version}
              </h4>
              <dl className="kv">
                <dt>기본 모델</dt>
                <dd>{config.agent_profile.model}</dd>
                <dt>선택 가능 모델</dt>
                <dd>{config.agent_models.join(", ")}</dd>
                <dt>모델 호출 한도</dt>
                <dd>{config.agent_profile.max_steps}회</dd>
                <dt>출력 상한</dt>
                <dd>
                  {config.agent_profile.max_tokens}토큰 · temperature {config.agent_profile.temperature}
                </dd>
                <dt>이전 대화 예산</dt>
                <dd>{config.agent_profile.history_max_tokens}토큰 (넘으면 오래된 툴 결과부터 축약)</dd>
              </dl>
              <h4>시스템 프롬프트</h4>
              <pre className="text">{config.agent_profile.system_prompt}</pre>

              <h4>
                검색 · {config.search_profile.name} v{config.search_profile.version}
              </h4>
              <dl className="kv">
                <dt>벡터 후보</dt>
                <dd>{config.search_profile.vector_k}개</dd>
                <dt>키워드 후보</dt>
                <dd>{config.search_profile.keyword_k}개</dd>
                <dt>순위 합산 상수</dt>
                <dd>{config.search_profile.rrf_k}</dd>
                <dt>재순위 모델</dt>
                <dd>{config.search_profile.rerank_model ?? "없음"}</dd>
                <dt>기본 반환</dt>
                <dd>{config.search_profile.final_k}개</dd>
              </dl>

              <h4>
                조각 · {config.chunk_profile.name} v{config.chunk_profile.version}
              </h4>
              <dl className="kv">
                <dt>방식</dt>
                <dd>{config.chunk_profile.method === "structure" ? "구조 기준 + 길이 상한" : "고정 길이"}</dd>
                <dt>길이 상한</dt>
                <dd>{config.chunk_profile.max_tokens}토큰</dd>
                <dt>겹침</dt>
                <dd>{config.chunk_profile.overlap_tokens}토큰</dd>
                <dt>임베딩 모델</dt>
                <dd>
                  {config.embedding_model.name} · {config.embedding_model.dim}차원
                </dd>
              </dl>
            </>
          )}
        </div>
      </section>

      <section className="pane">
        <h2>툴 정의{config && <span className="sub"> {config.tools.length}개 · 모델 요청의 tools 항목 원문</span>}</h2>
        <div className="scroll padded">
          {config?.tools.map((t) => (
            <div key={t.function.name} className="chunk">
              <div className="chunk-head">
                <span>{t.function.name}</span>
              </div>
              <p className="tool-desc">{t.function.description}</p>
              <pre className="code">{pretty(t.function.parameters)}</pre>
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}
