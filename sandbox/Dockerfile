# 에이전트가 셸 명령을 실행하는 공간. 이 안에서는 에이전트가 무엇이든 할 수 있다(sudo, 패키지 설치, 빌드).
# 비밀값·Docker·DB는 여기에 없다.
# 바탕은 서버 빌드용 이미지(agent-scratch-dev)다 — Rust 빌드 도구가 그대로 들어 있고, 층을 같이 써서 SSD를 더 쓰지 않는다.
#   먼저 `docker compose build server` 로 agent-scratch-dev:0.1 이 있어야 한다.
# 실행기(agent-scratch-runner)는 프로젝트의 bin/ 에서 읽기 전용으로 연결된다.
FROM agent-scratch-dev:0.1
RUN apt-get update && apt-get install -y --no-install-recommends \
      bash python3 python3-pip python3-venv curl ca-certificates git jq procps file unzip less sudo ripgrep patch \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd -g 1000 agent && useradd -u 1000 -g 1000 -d /work -M -s /bin/bash agent \
    && echo 'agent ALL=(ALL) NOPASSWD:ALL' > /etc/sudoers.d/agent && chmod 440 /etc/sudoers.d/agent \
    && git config --system --add safe.directory /src
WORKDIR /work
CMD ["/opt/as-bin/agent-scratch-runner"]
