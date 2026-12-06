FROM docker.io/library/node:22-slim
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates curl ripgrep python3 && rm -rf /var/lib/apt/lists/*
RUN npm i -g @mariozechner/pi-coding-agent@0.73.1 && npm cache clean --force

COPY --chmod=755 entrypoint.sh /entrypoint.sh
ENV HOME=/home/sandbox
ENTRYPOINT ["/entrypoint.sh"]
