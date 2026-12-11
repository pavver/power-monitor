# Remote support server and Cloudflare Tunnel in one container; nothing is
# published, the tunnel is the only way in. Build from the repository root,
# since the server shares power-core:
#   docker build -f server/Dockerfile -t svitlo-remote .
# or `docker compose up -d --build` in server/ (see compose.yaml).

FROM rust:1.98.1-slim-bookworm AS build
# The admin is a Leptos app that server/build.rs builds with trunk to wasm.
# wasm-bindgen (at the version admin/Cargo.lock has) and wasm-opt (the
# binaryen trunk asks for) come in this cached layer, so trunk takes them
# from PATH instead of downloading them on every build: a slow download
# failed whole builds.
ARG TRUNK=0.22.0
ARG WASM_BINDGEN=0.2.130
ARG BINARYEN=131
RUN apt-get update \
    && apt-get install -y --no-install-recommends curl ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add wasm32-unknown-unknown \
    && curl -fsSL --retry 5 --retry-all-errors "https://github.com/trunk-rs/trunk/releases/download/v${TRUNK}/trunk-x86_64-unknown-linux-gnu.tar.gz" \
    | tar -xz -C /usr/local/bin trunk \
    && curl -fsSL --retry 5 --retry-all-errors "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/${WASM_BINDGEN}/wasm-bindgen-${WASM_BINDGEN}-x86_64-unknown-linux-musl.tar.gz" \
    | tar -xz --strip-components=1 -C /usr/local/bin "wasm-bindgen-${WASM_BINDGEN}-x86_64-unknown-linux-musl/wasm-bindgen" \
    && mkdir /opt/binaryen \
    && curl -fsSL --retry 5 --retry-all-errors "https://github.com/WebAssembly/binaryen/releases/download/version_${BINARYEN}/binaryen-version_${BINARYEN}-x86_64-linux.tar.gz" \
    | tar -xz --strip-components=1 -C /opt/binaryen \
    && ln -s /opt/binaryen/bin/wasm-opt /usr/local/bin/wasm-opt \
    && wasm-bindgen --version && wasm-opt --version
WORKDIR /src
COPY autotext autotext
COPY power-core power-core
COPY server server
RUN cd server && cargo build --release --locked

FROM cloudflare/cloudflared:2026.9.3 AS cloudflared

FROM debian:bookworm-20261005-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --home-dir /data svitlo \
    && mkdir /data && chown svitlo /data
COPY --from=build /src/server/target/release/remote-server /usr/local/bin/
COPY --from=cloudflared /usr/local/bin/cloudflared /usr/local/bin/
COPY server/entrypoint.sh /usr/local/bin/
# Only the tunnel reaches the server.
ENV BIND=127.0.0.1:8080 DATA_DIR=/data
VOLUME /data
USER svitlo
ENTRYPOINT ["entrypoint.sh"]
