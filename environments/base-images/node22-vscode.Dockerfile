FROM codercom/code-server@sha256:b38b1610d4571f3d63ef45ee6382ec5737fc333224f3e2e5a10e53bcead028ea

USER root
RUN apt-get update \
    && apt-get install -y --no-install-recommends nodejs npm ca-certificates \
    && rm -rf /var/lib/apt/lists/*

RUN mkdir -p /workspace && chown -R coder:coder /workspace
USER coder
WORKDIR /workspace
