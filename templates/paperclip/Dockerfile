FROM docker.io/library/node:24-slim
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates curl ripgrep python3 && rm -rf /var/lib/apt/lists/*
RUN npm i -g paperclipai@2026.1202.0 opencode-ai@1.19.6 && npm cache clean --force
COPY --chmod=755 entrypoint.sh /entrypoint.sh
ENV HOME=/home/sandbox
# embedded Postgres refuses to run as root
RUN mkdir -p /home/sandbox && chown node:node /home/sandbox
USER node
ENTRYPOINT ["/entrypoint.sh"]
