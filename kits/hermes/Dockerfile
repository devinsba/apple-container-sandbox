FROM docker.io/library/python:3.13-slim
RUN apt-get update && apt-get install -y --no-install-recommends git ca-certificates curl ripgrep && rm -rf /var/lib/apt/lists/*
RUN pip install --no-cache-dir hermes-agent==0.19.0
COPY --chmod=755 entrypoint.sh /entrypoint.sh
ENV HOME=/home/sandbox
ENTRYPOINT ["/entrypoint.sh"]
