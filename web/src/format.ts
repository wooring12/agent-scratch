import type { EventKind, Hit, RunStatus } from "./types";

export const STATUS_LABEL: Record<RunStatus, string> = {
  running: "실행 중",
  done: "완료",
  failed: "실패",
  cancelled: "중단",
};

export const KIND_LABEL: Record<EventKind, string> = {
  run_start: "실행 시작",
  llm_request: "모델 요청",
  llm_response: "모델 응답",
  tool_call: "툴 호출",
  tool_result: "툴 결과",
  retrieval: "검색",
  final: "최종 답",
  error: "오류",
};

export const SOURCE_LABEL: Record<string, string> = { markdown: "마크다운", text: "텍스트", pdf: "PDF", web: "웹" };

export const JOB_LABEL: Record<string, string> = { running: "진행 중", done: "완료", skipped: "변경 없음", failed: "실패" };

export function duration(ms: number | null | undefined): string {
  if (ms == null) return "";
  return ms < 1000 ? `${ms}ms` : `${(ms / 1000).toFixed(1)}s`;
}

export function clock(iso: string): string {
  const d = new Date(iso);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

export function dateTime(iso: string): string {
  const d = new Date(iso);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function score(value: number | null | undefined, digits = 3): string {
  return value == null ? "-" : value.toFixed(digits);
}

export function location(hit: Pick<Hit, "heading_path" | "page_from" | "page_to">): string {
  const parts: string[] = [];
  if (hit.heading_path.length) parts.push(hit.heading_path.join(" > "));
  if (hit.page_from != null) {
    parts.push(hit.page_from === hit.page_to ? `${hit.page_from}쪽` : `${hit.page_from}~${hit.page_to}쪽`);
  }
  return parts.join(", ");
}

export function pretty(value: unknown): string {
  return JSON.stringify(value, null, 2);
}

/** 모델이 보낸 인자 문자열을 보기 좋게 편다. JSON이 아니면 원문 그대로 둔다. */
export function prettyArguments(raw: string | null | undefined): string {
  if (!raw) return "";
  try {
    return pretty(JSON.parse(raw));
  } catch {
    return raw;
  }
}
