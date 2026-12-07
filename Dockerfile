# syntax=docker/dockerfile:1

# ---- web (React + Vite, pnpm) -------------------------------------------
FROM node:26-bookworm-slim AS web
WORKDIR /web
# Same pnpm as CI and the lockfile (corepack would pick a different version).
RUN npm install -g pnpm@12.14.0
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile
COPY web/ ./
RUN pnpm build

# ---- server (Rust) --------------------------------------------------------
FROM rust:1-bookworm AS server
WORKDIR /src
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
COPY server/Cargo.toml server/Cargo.lock server/build.rs ./
# cache dependencies
RUN mkdir src && echo 'fn main() {}' > src/main.rs && cargo build --release && rm -rf src target/release/deps/peltymail*
COPY server/src ./src
RUN cargo build --release

# ---- runtime --------------------------------------------------------------
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libssl3 tini \
    && rm -rf /var/lib/apt/lists/* \
    && useradd -r -u 10001 -m -d /app peltymail \
    && mkdir -p /data && chown peltymail /data
WORKDIR /app
COPY --from=server /src/target/release/peltymail /app/peltymail
COPY --from=web /web/dist /app/web
ENV PELTYMAIL_BIND=0.0.0.0:8080 \
    PELTYMAIL_SELF_UPDATE=false \
    PELTYMAIL_DATA_DIR=/data \
    PELTYMAIL_WEB_DIR=/app/web \
    RUST_LOG=peltymail=info
USER peltymail
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s CMD ["/bin/sh", "-c", "exec 3<>/dev/tcp/127.0.0.1/8080 && printf 'GET /api/ready HTTP/1.0\\r\\n\\r\\n' >&3 && grep -q ready <&3"]
ENTRYPOINT ["/usr/bin/tini", "--"]
CMD ["/app/peltymail"]
