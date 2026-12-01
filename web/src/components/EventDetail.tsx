import { useEffect, useState } from "react";
import { api } from "../api";
import { KIND_LABEL, duration, pretty, prettyArguments } from "../format";
import type { Hit, TraceEvent } from "../types";
import { HitsTable } from "./HitsTable";

const ROLE_LABEL: Record<string, string> = { system: "시스템", user: "사용자", assistant: "모델", tool: "툴 결과" };

interface ToolCall {
  id?: string;
  function?: { name?: string; arguments?: string };
}

interface Message {
  role: string;
  content?: string | null;
  reasoning_content?: string | null;
  tool_calls?: ToolCall[] | null;
  tool_call_id?: string;
}

/** run_command 인자에서 명령 글만 꺼낸다. */
function commandOf(raw: string | null | undefined): string {
  try {
    const args = JSON.parse(raw ?? "");
    return typeof args.command === "string" ? args.command : "";
  } catch {
    return "";
  }
}

function Raw({ label, value }: { label: string; value: unknown }) {
  return (
    <details className="raw">
      <summary>{label}</summary>
      <pre className="code">{pretty(value)}</pre>
    </details>
  );
}

function ToolCalls({ calls }: { calls: ToolCall[] }) {
  return (
    <>
      {calls.map((c, i) => (
        <div key={c.id ?? i} className="call">
          <div className="call-name">{c.function?.name}</div>
          <pre className="code">{prettyArguments(c.function?.arguments)}</pre>
        </div>
      ))}
    </>
  );
}

function MessageList({ messages }: { messages: Message[] }) {
  return (
    <div className="messages">
      {messages.map((m, i) => (
        <div key={i} className="message">
          <div className="message-role">
            {i + 1}. {ROLE_LABEL[m.role] ?? m.role}
            {m.tool_call_id && <span className="sub"> {m.tool_call_id}</span>}
          </div>
          {m.content ? (
            <pre className={m.role === "tool" ? "code clamp" : "text clamp"}>
              {m.role === "tool" ? prettyArguments(m.content) : m.content}
            </pre>
          ) : null}
          {m.tool_calls?.length ? <ToolCalls calls={m.tool_calls} /> : null}
        </div>
      ))}
    </div>
  );
}

function Retrieval({ event }: { event: TraceEvent }) {
  const [hits, setHits] = useState<Hit[] | null>(null);
  const [error, setError] = useState("");
  const p = event.payload;

  useEffect(() => {
    setHits(null);
    setError("");
    api.eventHits(event.id).then(setHits, (e: Error) => setError(e.message));
  }, [event.id]);

  return (
    <>
      <dl className="kv">
        <dt>검색어</dt>
        <dd>{p.query}</dd>
        <dt>검색 설정</dt>
        <dd>
          {p.profile?.name} v{p.profile?.version} · 벡터 {p.profile?.vector_k} · 키워드 {p.profile?.keyword_k} · 재순위{" "}
          {p.profile?.rerank_model ?? "없음"}
        </dd>
        <dt>키워드 낱말</dt>
        <dd>{(p.profile?.keyword_terms ?? []).join(", ") || "-"}</dd>
        <dt>단계별 시간</dt>
        <dd>
          {Object.entries((p.timings_ms ?? {}) as Record<string, number>)
            .map(([k, v]) => `${k} ${duration(v)}`)
            .join(" · ")}
        </dd>
        <dt>후보 → 반환</dt>
        <dd>
          {p.candidate_count} → {p.returned}
        </dd>
      </dl>
      {error && <p className="error">{error}</p>}
      {hits ? <HitsTable hits={hits} /> : !error && <p className="empty">후보 조회 중</p>}
    </>
  );
}

/** 타임라인에서 고른 단계 하나의 원문을 종류에 맞게 보여준다. */
export function EventDetail({ event }: { event: TraceEvent }) {
  const p = event.payload;

  return (
    <div className="detail">
      <h3>
        {KIND_LABEL[event.kind]}
        {event.name ? ` · ${event.name}` : ""}
        <span className="sub">
          {" "}
          {event.step > 0 ? `${event.step}단계 · ` : ""}순번 {event.seq}
          {event.duration_ms != null ? ` · ${duration(event.duration_ms)}` : ""}
        </span>
      </h3>

      {event.kind === "run_start" && (
        <dl className="kv">
          <dt>질문</dt>
          <dd>{p.question}</dd>
          <dt>모델</dt>
          <dd>{p.model}</dd>
          <dt>에이전트 설정</dt>
          <dd>{p.agent_profile}</dd>
          <dt>모델 호출 한도</dt>
          <dd>{p.max_steps}회</dd>
          <dt>툴</dt>
          <dd>{(p.tools ?? []).join(", ")}</dd>
          {p.session_id && (
            <>
              <dt>세션</dt>
              <dd>{p.session_id}</dd>
              <dt>이전 대화</dt>
              <dd>
                실행 {p.history?.runs ?? 0}건 · {p.history?.tokens ?? 0}토큰 (예산 {p.history?.budget ?? "-"})
                {p.history?.trimmed_results ? ` · 툴 결과 ${p.history.trimmed_results}건 축약` : ""}
                {p.history?.dropped_runs ? ` · 오래된 실행 ${p.history.dropped_runs}건 제외` : ""}
              </dd>
            </>
          )}
        </dl>
      )}

      {event.kind === "llm_request" && (
        <>
          <dl className="kv">
            <dt>모델</dt>
            <dd>{p.request.model}</dd>
            <dt>메시지</dt>
            <dd>{p.request.messages.length}개</dd>
            <dt>툴</dt>
            <dd>
              {p.request.tools
                ? p.request.tools.map((t: { function: { name: string } }) => t.function.name).join(", ")
                : "없음(마지막 차례)"}
            </dd>
            <dt>출력 상한</dt>
            <dd>
              {p.request.max_tokens}토큰 · temperature {p.request.temperature}
            </dd>
          </dl>
          <MessageList messages={p.request.messages} />
          <Raw label="요청 원문 JSON" value={p.request} />
        </>
      )}

      {event.kind === "llm_response" && (
        <>
          <dl className="kv">
            <dt>종료 사유</dt>
            <dd>{p.finish_reason}</dd>
            <dt>토큰</dt>
            <dd>
              입력 {p.usage?.prompt_tokens ?? "-"} · 출력 {p.usage?.completion_tokens ?? "-"}
            </dd>
          </dl>
          {p.message.reasoning_content && (
            <>
              <h4>추론 과정</h4>
              <pre className="text clamp">{p.message.reasoning_content}</pre>
            </>
          )}
          {p.message.content && (
            <>
              <h4>본문</h4>
              <pre className="text">{p.message.content}</pre>
            </>
          )}
          {p.message.tool_calls?.length ? (
            <>
              <h4>툴 요청</h4>
              <ToolCalls calls={p.message.tool_calls} />
            </>
          ) : null}
          <Raw label="응답 메시지 원문 JSON" value={p.message} />
        </>
      )}

      {event.kind === "tool_call" && (
        <>
          <dl className="kv">
            <dt>호출 번호</dt>
            <dd>{p.tool_call_id}</dd>
          </dl>
          {event.name === "run_command" && commandOf(p.arguments_raw) && (
            <>
              <h4>명령</h4>
              <pre className="code">$ {commandOf(p.arguments_raw)}</pre>
            </>
          )}
          <h4>인자</h4>
          <pre className="code">{prettyArguments(p.arguments_raw)}</pre>
        </>
      )}

      {event.kind === "tool_result" && (
        <>
          <dl className="kv">
            <dt>결과</dt>
            <dd className={p.ok ? "" : "error"}>{p.ok ? "성공" : "실패"}</dd>
            <dt>호출 번호</dt>
            <dd>{p.tool_call_id}</dd>
            <dt>모델 전달 분량</dt>
            <dd>{p.chars}자</dd>
          </dl>
          {event.name === "run_command" && p.ok ? (
            <>
              <dl className="kv">
                <dt>종료 코드</dt>
                <dd className={p.result.exit_code === 0 ? "" : "error"}>
                  {p.result.exit_code}
                  {p.result.timed_out ? " · 시간 초과" : ""}
                  {p.result.truncated ? " · 출력 일부 생략" : ""}
                </dd>
              </dl>
              <h4>표준 출력</h4>
              <pre className="code">{p.result.stdout || "(없음)"}</pre>
              {p.result.stderr && (
                <>
                  <h4>표준 오류</h4>
                  <pre className="code">{p.result.stderr}</pre>
                </>
              )}
              <Raw label="모델에게 돌려준 원문 JSON" value={p.result} />
            </>
          ) : (
            <>
              <h4>모델에게 돌려준 내용</h4>
              <pre className="code">{pretty(p.result)}</pre>
            </>
          )}
        </>
      )}

      {event.kind === "retrieval" && <Retrieval event={event} />}

      {event.kind === "final" && <pre className="text">{p.answer}</pre>}

      {event.kind === "error" && <p className="error">{p.message}</p>}
    </div>
  );
}
