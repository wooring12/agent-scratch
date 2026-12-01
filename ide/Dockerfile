# Agent Scratch 전용 웹 IDE(code-server)와 웹 터미널(ttyd) 공용 이미지.
# 이 컨테이너에서는 agent-scratch 폴더만 보인다(PC의 다른 파일·키·Docker에는 닿지 않는다).
FROM codercom/code-server:4.145.2
USER root
RUN apt-get update && apt-get install -y --no-install-recommends jq less procps vim-tiny nano curl ca-certificates \
    && rm -rf /var/lib/apt/lists/*
# 웹 터미널(ttyd 1.7.7). 공식 배포 파일을 체크섬으로 확인한다.
RUN curl -fsSL -o /usr/local/bin/ttyd https://github.com/tsl0922/ttyd/releases/download/1.7.7/ttyd.x86_64 \
    && echo "8a217c968aba172e0dbf3f34447218dc015bc4d5e59bf51db2f2cd12b7be4f55  /usr/local/bin/ttyd" | sha256sum -c - \
    && chmod 755 /usr/local/bin/ttyd
# 명령창 실행 파일은 프로젝트의 bin/ 에 있다(서버 컨테이너가 빌드해 넣는다). 짧은 이름 scratch 로도 부를 수 있게 한다.
RUN printf '#!/bin/sh\nexec /work/agent-scratch/bin/agent-scratch "$@"\n' > /usr/local/bin/scratch \
    && cp /usr/local/bin/scratch /usr/local/bin/agent-scratch && chmod 755 /usr/local/bin/scratch /usr/local/bin/agent-scratch
USER 1000
WORKDIR /work/agent-scratch
ENTRYPOINT ["/usr/bin/dumb-init", "--", "code-server"]
CMD ["--bind-addr", "0.0.0.0:8080", "--auth", "password", "--disable-telemetry", "--disable-update-check", "/work/agent-scratch"]
