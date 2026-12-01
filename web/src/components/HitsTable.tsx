import { Fragment, useState } from "react";
import { location, score } from "../format";
import type { Hit } from "../types";

/** 검색 후보 표. 조각마다 벡터·키워드·합산·재순위 단계에서 받은 순위와 점수를 나란히 보여준다. */
export function HitsTable({ hits }: { hits: Hit[] }) {
  const [open, setOpen] = useState<number | null>(null);

  if (hits.length === 0) return <p className="empty">검색 후보 없음</p>;

  return (
    <table className="tbl hits">
      <thead>
        <tr>
          <th className="num">최종</th>
          <th>문서 · 위치</th>
          <th className="num">벡터</th>
          <th className="num">키워드</th>
          <th className="num">합산</th>
          <th className="num">재순위</th>
          <th className="num">토큰</th>
        </tr>
      </thead>
      <tbody>
        {hits.map((h) => (
          <Fragment key={h.chunk_id}>
            <tr
              className={`${h.final_rank == null ? "dropped" : ""} ${open === h.chunk_id ? "selected" : ""} clickable`}
              onClick={() => setOpen(open === h.chunk_id ? null : h.chunk_id)}
            >
              <td className="num">{h.final_rank ?? "탈락"}</td>
              <td>
                <div className="hit-title">{h.title}</div>
                <div className="sub">{location(h) || `조각 ${h.chunk_id}`}</div>
              </td>
              <td className="num">
                {h.vector_rank ?? "-"}
                <div className="sub">{score(h.vector_score)}</div>
              </td>
              <td className="num">
                {h.keyword_rank ?? "-"}
                <div className="sub">{score(h.keyword_score)}</div>
              </td>
              <td className="num">{score(h.fused_score, 4)}</td>
              <td className="num strong">{score(h.rerank_score)}</td>
              <td className="num">{h.token_count}</td>
            </tr>
            {open === h.chunk_id && (
              <tr className="hit-body">
                <td colSpan={7}>
                  <pre className="text">{h.content}</pre>
                </td>
              </tr>
            )}
          </Fragment>
        ))}
      </tbody>
    </table>
  );
}
