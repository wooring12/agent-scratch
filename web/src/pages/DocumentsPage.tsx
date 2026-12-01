import { type FormEvent, useCallback, useEffect, useRef, useState } from "react";
import { api } from "../api";
import { JOB_LABEL, SOURCE_LABEL, dateTime, location } from "../format";
import type { Chunk, Doc, IngestJob } from "../types";

export function DocumentsPage() {
  const [docs, setDocs] = useState<Doc[]>([]);
  const [jobs, setJobs] = useState<IngestJob[]>([]);
  const [url, setUrl] = useState("");
  const [selected, setSelected] = useState<Doc | null>(null);
  const [chunks, setChunks] = useState<Chunk[]>([]);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const fileInput = useRef<HTMLInputElement>(null);

  const load = useCallback(async () => {
    try {
      const [d, j] = await Promise.all([api.documents(), api.ingestJobs()]);
      setDocs(d);
      setJobs(j);
    } catch (e) {
      setError((e as Error).message);
    }
  }, []);

  useEffect(() => {
    load();
  }, [load]);

  // 진행 중인 적재가 있으면 끝날 때까지 2초마다 다시 읽는다.
  const running = jobs.some((j) => j.status === "running");
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(load, 2000);
    return () => window.clearInterval(timer);
  }, [running, load]);

  const run = async (action: () => Promise<unknown>, done: string) => {
    setError("");
    setNotice("");
    try {
      await action();
      setNotice(done);
      await load();
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const upload = (ev: FormEvent) => {
    ev.preventDefault();
    const files = Array.from(fileInput.current?.files ?? []);
    if (files.length === 0) return;
    run(async () => {
      for (const f of files) await api.uploadDocument(f);
      if (fileInput.current) fileInput.current.value = "";
    }, `적재 접수 ${files.length}건`);
  };

  const addUrl = (ev: FormEvent) => {
    ev.preventDefault();
    if (!url.trim()) return;
    run(async () => {
      await api.ingestUrl(url.trim());
      setUrl("");
    }, "적재 접수 1건");
  };

  const open = async (doc: Doc) => {
    setSelected(doc);
    setChunks([]);
    try {
      setChunks((await api.document(doc.id)).chunks);
    } catch (e) {
      setError((e as Error).message);
    }
  };

  const exclude = (doc: Doc) => {
    if (!window.confirm(`문서 검색 제외: ${doc.title}`)) return;
    run(async () => {
      await api.excludeDocument(doc.id);
      if (selected?.id === doc.id) setSelected(null);
    }, "검색 제외 완료");
  };

  return (
    <div className="split">
      <section className="pane">
        <h2>문서 등록</h2>
        <div className="forms">
          <form onSubmit={upload}>
            <input ref={fileInput} type="file" multiple accept=".md,.markdown,.txt,.pdf" aria-label="파일" />
            <button type="submit">파일 등록</button>
          </form>
          <form onSubmit={addUrl}>
            <input value={url} onChange={(e) => setUrl(e.target.value)} placeholder="웹 주소 입력 (https://)" aria-label="웹 주소" />
            <button type="submit" disabled={!url.trim()}>
              주소 등록
            </button>
          </form>
          <p className="sub">지원 형식: 마크다운(.md), 텍스트(.txt), PDF, 웹 페이지</p>
        </div>
        {error && <p className="error bar">{error}</p>}
        {notice && <p className="notice bar">{notice}</p>}

        <h2>문서</h2>
        <div className="scroll">
          {docs.length === 0 ? (
            <p className="empty">등록된 문서 없음</p>
          ) : (
            <table className="tbl">
              <thead>
                <tr>
                  <th>제목</th>
                  <th>종류</th>
                  <th className="num">판</th>
                  <th className="num">글자</th>
                  <th className="num">조각</th>
                  <th className="num">토큰</th>
                  <th>등록</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {docs.map((d) => (
                  <tr key={d.id} className={`clickable ${selected?.id === d.id ? "selected" : ""}`} onClick={() => open(d)}>
                    <td>
                      <div className="hit-title">{d.title}</div>
                      <div className="sub">{d.source_uri}</div>
                    </td>
                    <td className="nowrap">{SOURCE_LABEL[d.source_type] ?? d.source_type}</td>
                    <td className="num">{d.version}</td>
                    <td className="num">{d.chars.toLocaleString()}</td>
                    <td className="num">{d.chunks}</td>
                    <td className="num">{d.tokens.toLocaleString()}</td>
                    <td className="nowrap">{dateTime(d.created_at)}</td>
                    <td>
                      <button
                        type="button"
                        className="small nowrap"
                        onClick={(e) => {
                          e.stopPropagation();
                          exclude(d);
                        }}
                      >
                        검색 제외
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}

          <h2 className="inner">적재 이력</h2>
          {jobs.length === 0 ? (
            <p className="empty">적재 이력 없음</p>
          ) : (
            <table className="tbl">
              <thead>
                <tr>
                  <th className="num">번호</th>
                  <th>상태</th>
                  <th>출처</th>
                  <th className="num">조각</th>
                  <th>시작</th>
                  <th>오류</th>
                </tr>
              </thead>
              <tbody>
                {jobs.map((j) => (
                  <tr key={j.id}>
                    <td className="num">{j.id}</td>
                    <td className={j.status === "failed" ? "error nowrap" : "nowrap"}>{JOB_LABEL[j.status]}</td>
                    <td>
                      <div className="hit-title">{j.title ?? j.source_uri}</div>
                      {j.title && <div className="sub">{j.source_uri}</div>}
                    </td>
                    <td className="num">{j.chunk_count ?? "-"}</td>
                    <td className="nowrap">{dateTime(j.started_at)}</td>
                    <td className="error">{j.error ?? ""}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      </section>

      <section className="pane">
        <h2>
          조각
          {selected && (
            <span className="sub">
              {" "}
              {selected.title} · {chunks.length}개
            </span>
          )}
        </h2>
        <div className="scroll">
          {!selected && <p className="empty">문서 선택</p>}
          {chunks.map((c) => (
            <div key={c.id} className="chunk">
              <div className="chunk-head">
                <span>#{c.seq}</span>
                <span>{location(c) || "제목 없음"}</span>
                <span className="sub">
                  {c.token_count}토큰 · 글자 {c.char_start}~{c.char_end}
                </span>
              </div>
              <pre className="text">{c.content}</pre>
            </div>
          ))}
        </div>
      </section>
    </div>
  );
}
