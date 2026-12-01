import { type FormEvent, useState } from "react";
import { api } from "../api";
import { HitsTable } from "../components/HitsTable";
import { duration } from "../format";
import type { SearchResponse } from "../types";

/** 에이전트 없이 검색 단계만 돌려 본다. 같은 질문에서 벡터·키워드·재순위가 각각 무엇을 올리는지 확인하는 용도. */
export function SearchPage() {
  const [query, setQuery] = useState("");
  const [topK, setTopK] = useState(5);
  const [result, setResult] = useState<SearchResponse | null>(null);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  const submit = async (ev: FormEvent) => {
    ev.preventDefault();
    if (!query.trim() || busy) return;
    setBusy(true);
    setError("");
    try {
      setResult(await api.search(query.trim(), topK));
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="single">
      <form className="ask" onSubmit={submit}>
        <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="검색어 입력" maxLength={500} aria-label="검색어" />
        <label className="inline">
          반환 수
          <input type="number" min={1} max={10} value={topK} onChange={(e) => setTopK(Number(e.target.value) || 5)} />
        </label>
        <button type="submit" disabled={busy || !query.trim()}>
          검색
        </button>
      </form>
      {error && <p className="error bar">{error}</p>}

      <section className="pane">
        <h2>
          검색 후보
          {result && (
            <span className="sub">
              {" "}
              {result.profile.name} v{result.profile.version} · 후보 {result.candidates.length} · 키워드 낱말{" "}
              {result.profile.keyword_terms.join(", ") || "-"} ·{" "}
              {Object.entries(result.timings_ms)
                .map(([k, v]) => `${k} ${duration(v)}`)
                .join(" · ")}
            </span>
          )}
        </h2>
        <div className="scroll">{result ? <HitsTable hits={result.candidates} /> : <p className="empty">검색 결과 없음</p>}</div>
      </section>
    </div>
  );
}
