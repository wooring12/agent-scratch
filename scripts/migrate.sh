#!/usr/bin/env bash
# db/migrations/*.sql 중 아직 적용 안 된 파일을 이름 순서로 적용한다. 사용: scripts/migrate.sh
set -euo pipefail
cd "$(dirname "$0")/.."
psql() { docker exec -i agent-scratch-db psql -v ON_ERROR_STOP=1 -U agent_scratch -d agent_scratch "$@"; }
psql -q -c "CREATE TABLE IF NOT EXISTS public.schema_migration (filename text PRIMARY KEY, applied_at timestamptz NOT NULL DEFAULT now())" 2>/dev/null
for f in db/migrations/*.sql; do
  n=$(basename "$f")
  [ "$(psql -Atc "SELECT 1 FROM public.schema_migration WHERE filename = '$n'")" = 1 ] && { echo "skip  $n"; continue; }
  { echo "BEGIN;"; cat "$f"; echo "INSERT INTO public.schema_migration (filename) VALUES ('$n'); COMMIT;"; } | psql -q
  echo "apply $n"
done
