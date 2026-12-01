//! DB 조회 도우미.
//!
//! 화면에 그대로 내보낼 목록은 PostgreSQL이 JSON으로 만들어 주게 한다.
//! (행마다 Rust 구조체를 따로 두지 않아도 되고, 시각·UUID 표기도 DB가 맞춰 준다)

use sqlx::AssertSqlSafe;

// sqlx는 실행 중에 조립한 SQL 글을 그대로는 받지 않는다(주입 사고 방지). 아래 두 함수가 만드는 SQL은
// 소스에 적어 둔 고정 글만 이어 붙인 것이고, 사용자 입력은 항상 $1, $2 … 자리로 따로 넘긴다.
// 그래서 "확인했음" 표시(AssertSqlSafe)를 붙여 돌려준다. 이 함수들에 사용자 입력을 넣으면 안 된다.

/// `SELECT …` 한 덩어리를 받아 "행들의 JSON 배열" 하나를 돌려주는 SQL로 감싼다.
pub fn rows_sql(select: &str) -> AssertSqlSafe<String> {
    AssertSqlSafe(format!("SELECT coalesce(jsonb_agg(to_jsonb(t)), '[]'::jsonb) FROM ({select}) t"))
}

/// `SELECT …` 한 덩어리를 받아 "행마다 JSON 하나"를 돌려주는 SQL로 감싼다.
pub fn row_sql(select: &str) -> AssertSqlSafe<String> {
    AssertSqlSafe(format!("SELECT to_jsonb(t) FROM ({select}) t"))
}

/// pgvector가 읽는 글자 표현. SQL에서는 `$n::vector` 로 받는다.
pub fn vector_literal(values: &[f32]) -> String {
    let parts: Vec<String> = values.iter().map(|v| v.to_string()).collect();
    format!("[{}]", parts.join(","))
}
