FROM node:22-bookworm-slim

ENV NODE_PATH=/opt/deps/node_modules \
    MONGOMS_DOWNLOAD_DIR=/opt/mongo-cache \
    PATH=/opt/deps/node_modules/.bin:$PATH

RUN apt-get update \
    && apt-get install -y --no-install-recommends libcurl4 ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /opt/deps /opt/mongo-cache

WORKDIR /workspace
