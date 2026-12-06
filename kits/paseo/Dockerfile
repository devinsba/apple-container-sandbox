FROM docker.io/library/node:22-slim
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates curl ripgrep python3 && rm -rf /var/lib/apt/lists/*
RUN npm i -g @getpaseo/cli@0.19.2 opencode-ai@1.19.6 && npm cache clean --force
COPY --chmod=755 entrypoint.sh /entrypoint.sh
ENV HOME=/home/sandbox
ENTRYPOINT ["/entrypoint.sh"]
