// 백엔드 API 응답 모양. 화면은 이 값들을 표시만 하고 따로 계산하지 않는다.

export type RunStatus = "running" | "done" | "failed" | "cancelled";

export interface Run {
  id: string;
  question: string;
  model: string;
  status: RunStatus;
  step_count: number;
  input_tokens: number;
  output_tokens: number;
  started_at: string;
  finished_at: string | null;
  error: string | null;
  answer?: string | null;
  tool_calls?: number;
  session_id: string | null; // 이어지는 대화 묶음(세션 기능 전의 실행은 null)
  session_turn: number | null; // 세션 안에서 몇 번째 질문인지
}

export type EventKind =
  | "run_start"
  | "llm_request"
  | "llm_response"
  | "tool_call"
  | "tool_result"
  | "retrieval"
  | "final"
  | "error";

export interface TraceEvent {
  id: number;
  seq: number;
  step: number;
  kind: EventKind;
  name: string | null;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  payload: any;
  duration_ms: number | null;
  created_at: string;
}

export interface Hit {
  chunk_id: number;
  document_id: number;
  title: string;
  heading_path: string[];
  page_from: number | null;
  page_to: number | null;
  token_count: number;
  content: string;
  vector_rank: number | null;
  vector_score: number | null;
  keyword_rank: number | null;
  keyword_score: number | null;
  fused_score: number | null;
  rerank_score: number | null;
  final_rank: number | null;
}

export interface Doc {
  id: number;
  source_type: string;
  source_uri: string;
  version: number;
  is_current: boolean;
  title: string;
  chars: number;
  chunks: number;
  tokens: number;
  created_at: string;
}

export interface Chunk {
  id: number;
  seq: number;
  heading_path: string[];
  page_from: number | null;
  page_to: number | null;
  char_start: number;
  char_end: number;
  token_count: number;
  content: string;
}

export interface IngestJob {
  id: number;
  source_type: string;
  source_uri: string;
  status: "running" | "done" | "skipped" | "failed";
  document_id: number | null;
  chunk_count: number | null;
  error: string | null;
  started_at: string;
  finished_at: string | null;
  title: string | null;
}

export interface ToolDef {
  type: "function";
  function: { name: string; description: string; parameters: unknown };
}

export interface Config {
  agent_profile: {
    name: string;
    version: number;
    model: string;
    system_prompt: string;
    max_steps: number;
    max_tokens: number;
    temperature: number;
    history_max_tokens: number;
  };
  search_profile: {
    name: string;
    version: number;
    vector_k: number;
    keyword_k: number;
    rrf_k: number;
    rerank_model: string | null;
    final_k: number;
  };
  chunk_profile: { name: string; version: number; method: string; max_tokens: number; overlap_tokens: number };
  embedding_model: { name: string; dim: number };
  agent_models: string[];
  tools: ToolDef[];
}

export interface SearchResponse {
  query: string;
  profile: { name: string; version: number; keyword_terms: string[]; final_k: number };
  timings_ms: Record<string, number>;
  candidates: Hit[];
}
