#!/bin/bash
# 서버 실행 방식(개발용): 소스(crates/)가 바뀌면 다시 빌드하고, 빌드가 성공했을 때만 새 실행 파일로 바꾼다.
#   - 빌드 과정과 오류는 logs/build.log 에 남는다 (터미널에서: tail -f logs/build.log)
#   - 빌드가 실패하면 이전 실행 파일로 계속 동작한다
#   - 에이전트 실행·문서 적재가 도는 중이면 끝날 때까지 교체를 미룬다(에이전트가 자기 소스를 고치는 중에 끊기지 않게)
#   - 새 서버가 뜨지 못하면 이전 실행 파일로 되돌린다
#   - 만든 실행 파일은 bin/ 에 둔다: 서버, 터미널 명령창(agent-scratch), 명령 실행기
set -u
cd /work
mkdir -p bin logs run
SERVER_PID=""
NAMES="agent-scratch-server agent-scratch agent-scratch-runner"
STAMP=/tmp/build.stamp      # 마지막 빌드를 시작한 시각 표시
SOCK=run/api.sock

log() { echo "[$(date +%T)] $*" >> logs/build.log; }

# 마지막 빌드 시작 뒤에 소스가 또 바뀌었는가
changed() { [ ! -e "$STAMP" ] || [ -n "$(find crates Cargo.toml -newer "$STAMP" -print -quit 2>/dev/null)" ]; }

build() {
  touch "$STAMP"
  echo "[$(date +%T)] 빌드 시작" > logs/build.log
  if cargo build --workspace >> logs/build.log 2>&1; then
    log "빌드 성공"
    return 0
  fi
  log "빌드 실패 — 이전 실행 파일로 계속 동작"
  return 1
}

health() { curl -sf -m 5 --unix-socket "$SOCK" http://x/api/health 2>/dev/null; }

# 서버가 돌리는 작업 수(에이전트 실행 + 문서 적재). 서버가 응답하지 않으면 0으로 본다.
busy() {
  local n
  n=$(health | grep -o '"busy":[0-9]*' | cut -d: -f2)
  echo "${n:-0}"
}

start_server() {
  if [ -n "$SERVER_PID" ]; then kill "$SERVER_PID" 2>/dev/null; wait "$SERVER_PID" 2>/dev/null; fi
  ./bin/agent-scratch-server &
  SERVER_PID=$!
}

# 새 서버가 40초 안에 응답하는지 본다. 그 전에 죽으면 바로 실패.
came_up() {
  for _ in $(seq 40); do
    sleep 1
    kill -0 "$SERVER_PID" 2>/dev/null || return 1
    health >/dev/null && return 0
  done
  return 1
}

# 빌드한 실행 파일을 bin/ 에 넣고 서버를 새로 띄운다. 내용이 같은 파일은 건드리지 않는다.
deploy() {
  local name swapped=""
  for name in $NAMES; do
    cmp -s "target/debug/$name" "bin/$name" && continue
    [ -e "bin/$name" ] && cp -p "bin/$name" "bin/$name.prev"
    cp "target/debug/$name" "bin/$name.new" && mv "bin/$name.new" "bin/$name"   # 실행 중에도 안전하게 바꿔치기
    swapped="$swapped $name"
  done
  case "$swapped" in
    *agent-scratch-server*) ;;
    *) [ -n "$SERVER_PID" ] && kill -0 "$SERVER_PID" 2>/dev/null && { log "적용 완료(서버 변경 없음, 바뀐 파일:${swapped:- 없음})"; return 0; } ;;
  esac
  start_server
  if came_up; then
    log "적용 완료 — 새 서버 동작 중(바뀐 파일:$swapped)"
    return 0
  fi
  log "새 서버 시작 실패 — 이전 실행 파일로 되돌림"
  for name in $swapped; do
    [ -e "bin/$name.prev" ] && cp -p "bin/$name.prev" "bin/$name.new" && mv "bin/$name.new" "bin/$name"
  done
  start_server
  came_up || log "이전 서버도 시작 실패 — 사람이 확인해야 함"
  return 1
}

trap 'kill "$SERVER_PID" 2>/dev/null; exit 0' TERM INT

# 처음 켤 때: 빌드되면 새 파일로, 안 되면 있던 파일로 띄운다.
if build; then deploy; elif [ -x bin/agent-scratch-server ]; then start_server; fi

while true; do
  if ! changed; then
    # 소스나 의존성 목록이 바뀔 때까지 기다린다(놓친 변경에 대비해 30초마다 다시 확인)
    inotifywait -q -r -t 30 -e close_write,create,delete,move crates Cargo.toml >/dev/null 2>&1
    sleep 1   # 연달아 저장한 것을 한 번으로 묶는다
    continue
  fi
  build || continue
  # 돌고 있는 작업이 끝날 때까지 교체를 미룬다. 기다리는 사이 소스가 또 바뀌면 다시 빌드부터 한다.
  waited=""
  while [ "$(busy)" != "0" ] && ! changed; do
    [ -z "$waited" ] && log "실행 중인 작업이 끝나면 새 서버로 바꿈" && waited=1
    sleep 2
  done
  changed && continue
  deploy
done
