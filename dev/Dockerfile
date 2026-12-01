# Agent Scratch 서버 빌드·실행용(개발 방식). 소스가 바뀌면 이 컨테이너 안에서 다시 빌드한다.
FROM rust:1.100-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends inotify-tools cmake clang pkg-config \
    && rm -rf /var/lib/apt/lists/*
ENV CARGO_HOME=/cargo
WORKDIR /work
