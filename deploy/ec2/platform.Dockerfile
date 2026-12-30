# Builds Amazon Linux 2023 (linux/arm64) release binaries + static web portal bundles.
FROM node:22-alpine AS frontend-builder
WORKDIR /src
RUN npm install -g pnpm@10.6.5
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml tsconfig.base.json ./
COPY packages ./packages
COPY apps ./apps
RUN pnpm install --frozen-lockfile && pnpm -r build

FROM amazonlinux:2023 AS rust-builder
RUN dnf install -y --allowerasing gcc make tar gzip xz perl curl-minimal ca-certificates \
    && dnf clean all
ENV RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
    | sh -s -- -y --no-modify-path --profile minimal --default-toolchain 1.100.1
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates ./crates
COPY agents ./agents
COPY ide ./ide
COPY services ./services
RUN cargo build --release -p control-plane-bootstrap -p edge-gateway -p practice-service \
    && strip target/release/control-plane-bootstrap target/release/edge-gateway target/release/practice-service

FROM alpine:3.21 AS bundle
WORKDIR /opt/cloud-ide-bundle
COPY --from=rust-builder /src/target/release/control-plane-bootstrap ./bin/control-plane-bootstrap
COPY --from=rust-builder /src/target/release/edge-gateway ./bin/edge-gateway
COPY --from=rust-builder /src/target/release/practice-service ./bin/practice-service
COPY --from=frontend-builder /src/apps/recruiter-console/dist ./web/recruiter-console
COPY --from=frontend-builder /src/apps/candidate-portal/dist ./web/candidate-portal
COPY --from=frontend-builder /src/apps/practice-portal/dist ./web/practice-portal
COPY deploy/ec2/Caddyfile ./Caddyfile
CMD ["/bin/sh", "-c", "cp -r /opt/cloud-ide-bundle/* /out/"]
