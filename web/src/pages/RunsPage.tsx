import { type FormEvent, useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import { EventDetail } from "../components/EventDetail";
import { KIND_LABEL, STATUS_LABEL, clock, dateTime, duration } from "../format";
import type { Run, TraceEvent } from "../types";

/** 타임라인 한 줄 오른쪽에 붙는 짧은 요약. */
function summary(e: TraceEvent): string {
  const p = e.payload;
  switch (e.kind) {
    case "run_start":
      return p.model ?? "";
    case "llm_request":
      return `메시지 ${p.request.messages.length}개 · ${p.request.tools ? `툴 ${p.request.tools.length}개` : "툴 없음"}`;
    case "llm_response": {
      const calls = p.message.tool_calls?.length ?? 0;
      const tokens = `입력 ${p.usage?.prompt_tokens ?? "-"} · 출력 ${p.usage?.completion_tokens ?? "-"}`;
      return calls > 0 ? `툴 요청 ${calls}건 · ${tokens}` : `글 ${(p.message.content ?? "").length}자 · ${tokens}`;
    }
    case "tool_call":
      return p.arguments_raw ?? "";
    case "tool_result":
      if (!p.ok) return `실패 · ${p.result?.error ?? ""}`;
      return e.name === "run_command" ? `종료 코드 ${p.result?.exit_code} · ${p.chars}자` : `${p.chars}자`;
    case "retrieval":
      return `후보 ${p.candidate_count} → 반환 ${p.returned}`;
    case "final":
      return (p.answer ?? "").slice(0, 80);
    case "error":
      return p.message ?? "";
  }
}

export function RunsPage() {
  const [runs, setRuns] = useState<Run[]>([]);
  const [models, setModels] = useState<string[]>([]);
  const [model, setModel] = useState("");
  const [question, setQuestion] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [run, setRun] = useState<Run | null>(null);
  const [events, setEvents] = useState<TraceEvent[]>([]);
  const [eventSeq, setEventSeq] = useState<number | null>(null);
  const [follow, setFollow] = useState(true); // 새 단계가 오면 자동으로 그 단계를 고를지
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [continueSession, setContinueSession] = useState(true); // 선택한 실행의 세션에 이어서 물을지
  const timelineEnd = useRef<HTMLDivElement>(null);

  const loadRuns = useCallback(async () => {
    try {
      setRuns(await api.runs());
    } catch (e) {
      setError((e as Error).message);
    }
  }, []);

  // 첫 화면: 모델 목록과 실행 목록
  useEffect(() => {
    api.config().then(
      (c) => {
        setModels(c.agent_models);
        setModel(c.agent_profile.model);
      },
      (e: Error) => setError(e.message),
    );
    loadRuns();
    const timer = window.setInterval(loadRuns, 5000);
    return () => window.clearInterval(timer);
  }, [loadRuns]);

  // 실행을 고르면: 지금까지의 단계를 읽고, 아직 실행 중이면 실시간으로 이어 받는다.
  useEffect(() => {
    if (!selectedId) return;
    let closed = false;
    let source: EventSource | null = null;

    const append = (incoming: TraceEvent[]) =>
      setEvents((prev) => {
        const last = prev.length ? prev[prev.length - 1].seq : 0;
        const fresh = incoming.filter((e) => e.seq > last); // 다시 연결돼도 같은 단계가 두 번 쌓이지 않게
        return fresh.length ? [...prev, ...fresh] : prev;
      });

    (async () => {
      try {
        const data = await api.run(selectedId);
        if (closed) return;
        setRun(data.run);
        setEvents(data.events);
        if (data.run.status !== "running") return;
        const after = data.events.length ? data.events[data.events.length - 1].seq : 0;
        source = new EventSource(`api/runs/${selectedId}/events?after=${after}`);
        source.addEventListener("trace", (msg) => append([JSON.parse((msg as MessageEvent).data)]));
        source.addEventListener("end", async () => {
          source?.close();
          const done = await api.run(selectedId);
          if (closed) return;
          setRun(done.run);
          setEvents(done.events);
          loadRuns();
        });
      } catch (e) {
        if (!closed) setError((e as Error).message);
      }
    })();

    return () => {
      closed = true;
      source?.close();
    };
  }, [selectedId, loadRuns]);

  // 따라가기 상태면 가장 최근 단계를 고르고 타임라인을 끝으로 내린다.
  useEffect(() => {
    if (follow && events.length) {
      setEventSeq(events[events.length - 1].seq);
      timelineEnd.current?.scrollIntoView({ block: "nearest" });
    }
  }, [events, follow]);

  const select = (id: string) => {
    setSelectedId(id);
    setRun(null);
    setEvents([]);
    setEventSeq(null);
    setFollow(true);
  };

  const submit = async (ev: FormEvent) => {
    ev.preventDefault();
    if (!question.trim() || busy) return;
    setBusy(true);
    setError("");
    try {
      const sessionId = continueSession ? (run?.session_id ?? null) : null;
      const { run_id } = await api.createRun(question.trim(), model, sessionId);
      setQuestion("");
      await loadRuns();
      select(run_id);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const cancel = async () => {
    if (!run) return;
    try {
      await api.cancelRun(run.id);
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const selectedEvent = events.find((e) => e.seq === eventSeq) ?? null;

  return (
    <div className="runs">
      <form className="ask" onSubmit={submit}>
        <input
          value={question}
          onChange={(e) => setQuestion(e.target.value)}
          placeholder={
            continueSession && run?.session_id
              ? `질문 입력 (세션 ${run.session_id.slice(0, 8)} 이어가기)`
              : "질문 입력 (새 세션)"
          }
          maxLength={4000}
          aria-label="질문"
        />
        <select value={model} onChange={(e) => setModel(e.target.value)} aria-label="모델">
          {models.map((m) => (
            <option key={m} value={m}>
              {m}
            </option>
          ))}
        </select>
        <label className="inline check" title="선택한 실행의 세션에 이어서 질문">
          <input type="checkbox" checked={continueSession} onChange={(e) => setContinueSession(e.target.checked)} />
          세션 이어가기
        </label>
        <button type="submit" disabled={busy || !question.trim()}>
          실행
        </button>
      </form>
      {error && <p className="error bar">{error}</p>}

      <div className="panes">
        <section className="pane list">
          <h2>실행 목록</h2>
          <div className="scroll">
            {runs.length === 0 && <p className="empty">실행 없음</p>}
            {runs.map((r) => (
              <button
                key={r.id}
                type="button"
                className={r.id === selectedId ? "run selected" : "run"}
                onClick={() => select(r.id)}
              >
                <span className="run-q">{r.question}</span>
                <span className="sub">
                  <i className={`dot ${r.status}`} />
                  {STATUS_LABEL[r.status]} · 모델 호출 {r.step_count} · 툴 {r.tool_calls ?? 0} · {dateTime(r.started_at)}
                </span>
                {r.session_id && (
                  <span className="sub">
                    세션 {r.session_id.slice(0, 8)} · {r.session_turn}번째
                  </span>
                )}
              </button>
            ))}
          </div>
        </section>

        <section className="pane timeline">
          <h2>
            타임라인
            {run && (
              <span className="sub">
                {" "}
                <i className={`dot ${run.status}`} />
                {STATUS_LABEL[run.status]}
                {run.session_id ? ` · 세션 ${run.session_id.slice(0, 8)} ${run.session_turn}번째` : ""} · {run.model} · 입력 {run.input_tokens} · 출력 {run.output_tokens} 토큰
                {run.finished_at
                  ? ` · ${duration(new Date(run.finished_at).getTime() - new Date(run.started_at).getTime())}`
                  : ""}
              </span>
            )}
            {run?.status === "running" && (
              <button type="button" className="small" onClick={cancel}>
                중단
              </button>
            )}
          </h2>
          <div className="scroll">
            {!selectedId && <p className="empty">실행 선택</p>}
            {run && <p className="question">{run.question}</p>}
            {events.map((e, i) => (
              <button
                key={e.seq}
                type="button"
                className={`event ${e.kind} ${e.seq === eventSeq ? "selected" : ""} ${
                  i > 0 && events[i - 1].step !== e.step ? "step-start" : ""
                }`}
                onClick={() => {
                  setEventSeq(e.seq);
                  setFollow(false);
                }}
              >
                <span className="event-step">{e.step > 0 ? e.step : ""}</span>
                <span className="event-kind">{KIND_LABEL[e.kind]}</span>
                <span className="event-name">
                  {e.kind === "tool_call" || e.kind === "tool_result" || e.kind === "retrieval" ? (e.name ?? "") : ""}
                </span>
                <span className="event-summary">{summary(e)}</span>
                <span className="event-time">{duration(e.duration_ms) || clock(e.created_at)}</span>
              </button>
            ))}
            <div ref={timelineEnd} />
          </div>
        </section>

        <section className="pane detail-pane">
          <h2>단계 상세</h2>
          <div className="scroll">
            {selectedEvent ? <EventDetail event={selectedEvent} /> : <p className="empty">단계 선택</p>}
          </div>
        </section>
      </div>
    </div>
  );
}
