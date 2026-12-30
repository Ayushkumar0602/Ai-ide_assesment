FROM mongo:7-jammy AS mongobin

FROM node:22-bookworm-slim

COPY --from=mongobin /usr/bin/mongod /usr/local/bin/mongod

ENV NODE_PATH=/opt/deps/node_modules \
    MONGOMS_SYSTEM_BINARY=/usr/local/bin/mongod \
    MONGOMS_DOWNLOAD_DIR=/opt/mongo-cache \
    PATH=/opt/deps/node_modules/.bin:$PATH

RUN apt-get update \
    && apt-get install -y --no-install-recommends libcurl4 libssl3 ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 65532 sandbox \
    && useradd --uid 65532 --gid 65532 --create-home --shell /bin/sh sandbox \
    && mkdir -p /opt/deps /opt/mongo-cache /workspace \
    && chmod -R a+rX /opt/deps /opt/mongo-cache

WORKDIR /workspace
