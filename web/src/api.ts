import type { Chunk, Config, Doc, Hit, IngestJob, Run, SearchResponse, TraceEvent } from "./types";

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`api${path}`, init); // 상대 경로: 현재 화면 주소 아래의 api/
  if (!res.ok) {
    let message = `요청 실패 (${res.status})`;
    try {
      const body = await res.json();
      message = typeof body.detail === "string" ? body.detail : JSON.stringify(body.detail);
    } catch {
      // 본문이 JSON이 아니면 상태 코드만 보여준다
    }
    throw new Error(message);
  }
  return res.json() as Promise<T>;
}

function postJson<T>(path: string, body: unknown): Promise<T> {
  return request<T>(path, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
}

export const api = {
  config: () => request<Config>("/config"),
  health: () => request<{ db: string; gateway?: string; models?: string[] }>("/health?deep=true"),

  runs: () => request<Run[]>("/runs?limit=100"),
  run: (id: string) => request<{ run: Run; events: TraceEvent[] }>(`/runs/${id}`),
  // sessionId 를 주면 그 세션의 이전 대화에 이어서 묻는다. null 이면 새 세션.
  createRun: (question: string, model: string, sessionId: string | null) =>
    postJson<{ run_id: string; session_id: string }>("/runs", { question, model, session_id: sessionId }),
  cancelRun: (id: string) => postJson<{ cancelled: boolean }>(`/runs/${id}/cancel`, {}),
  eventHits: (eventId: number) => request<Hit[]>(`/events/${eventId}/hits`),

  documents: () => request<Doc[]>("/documents"),
  document: (id: number) => request<{ document: Doc; chunks: Chunk[] }>(`/documents/${id}`),
  excludeDocument: (id: number) => postJson<{ excluded: boolean }>(`/documents/${id}/exclude`, {}),
  uploadDocument: (file: File) => {
    const form = new FormData();
    form.append("file", file);
    return request<{ job_id: number }>("/documents/upload", { method: "POST", body: form });
  },
  ingestUrl: (url: string) => postJson<{ job_id: number }>("/documents/url", { url }),
  ingestJobs: () => request<IngestJob[]>("/ingest-jobs"),

  search: (query: string, topK: number) => postJson<SearchResponse>("/search", { query, top_k: topK }),
};
