# NexoraVault als Container.
#
#   docker run -d --name nexoravault -p 8090:8090 \
#     -v nexoravault-data:/data -v nexoravault-key:/key \
#     -e NV_PUBLIC_URL=https://vault.example.com \
#     ghcr.io/nexorahost/nexoravault:latest
#
# Zwei Volumes mit Absicht: /data (Dokumente, Datenbank) und /key (Schlüssel) getrennt sichern.

FROM node:22-bookworm-slim AS web
WORKDIR /src/web
RUN corepack enable
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN pnpm install --frozen-lockfile
COPY web/ ./
RUN pnpm build

FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY migrations ./migrations
COPY src ./src
COPY --from=web /src/web/dist ./web/dist
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates ocrmypdf tesseract-ocr tesseract-ocr-deu tesseract-ocr-eng poppler-utils tzdata \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --home /data nexoravault \
 && install -d -o nexoravault -g nexoravault -m 0700 /data /key
COPY --from=build /src/target/release/nexoravault /usr/local/bin/nexoravault
USER nexoravault
ENV TZ=Europe/Berlin NV_DOCKER=1 NV_LISTEN=0.0.0.0:8090 NV_DATA_DIR=/data NV_KEY_FILE=/key/key NV_TRUST_PROXY=false
VOLUME ["/data", "/key"]
EXPOSE 8090
HEALTHCHECK --interval=30s --timeout=5s CMD ["/bin/bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/8090 && printf 'GET /healthz HTTP/1.0\\r\\n\\r\\n' >&3 && grep -q ok <&3"]
ENTRYPOINT ["/usr/local/bin/nexoravault"]
