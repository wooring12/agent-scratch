-- 처음 DB를 만들 때 한 번만 실행된다(데이터 폴더가 비어 있을 때).
CREATE EXTENSION IF NOT EXISTS vector;   -- 벡터 자료형과 유사도 검색(pgvector)
CREATE EXTENSION IF NOT EXISTS pg_trgm;  -- 글자 일부 일치 검색(한국어 키워드 검색 보조)
