# ---- Stage 1: Build RustGeoServer release binary ----
FROM rust:1-bookworm AS builder

WORKDIR /build
RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config \
    libssl-dev \
    build-essential \
    && rm -rf /var/lib/apt/lists/*

COPY Cargo.toml Cargo.lock* ./
COPY i18n ./i18n
COPY crates ./crates

RUN cargo build --release --bin rustgeoserver

# ---- Stage 2: Minimal production runtime with GDAL/OGR + PROJ + Fonts ----
FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    gdal-bin \
    proj-bin \
    libssl3 \
    fonts-dejavu-core \
    fonts-liberation \
    && rm -rf /var/lib/apt/lists/*

RUN useradd -r -u 1000 -m -d /opt/rustgeoserver rustgeoserver

WORKDIR /opt/rustgeoserver
COPY --chown=rustgeoserver:rustgeoserver --from=builder /build/target/release/rustgeoserver /usr/local/bin/rustgeoserver
COPY --chown=rustgeoserver:rustgeoserver sample_data /opt/rustgeoserver/sample_data
COPY --chown=rustgeoserver:rustgeoserver i18n /opt/rustgeoserver/i18n
COPY --chown=rustgeoserver:rustgeoserver docker/entrypoint.sh /usr/local/bin/entrypoint.sh

RUN chmod +x /usr/local/bin/entrypoint.sh && \
    mkdir -p /var/lib/rustgeoserver/data /var/lib/rustgeoserver/gwc_cache && \
    chown rustgeoserver:rustgeoserver /var/lib/rustgeoserver /var/lib/rustgeoserver/data /var/lib/rustgeoserver/gwc_cache

ENV GEOSERVER_DATA_DIR=/var/lib/rustgeoserver/data \
    GEOSERVER_CACHE_DIR=/var/lib/rustgeoserver/gwc_cache \
    GEOSERVER_HOST=0.0.0.0 \
    GEOSERVER_PORT=8080 \
    APP_CONTEXT_PATH= \
    PROXY_BASE_URL= \
    GEOSERVER_ADMIN_USER=admin \
    GEOSERVER_ADMIN_PASSWORD=geoserver \
    I18N_DIR=/opt/rustgeoserver/i18n \
    DEFAULT_LANG=en \
    RUSTGEOSERVER_SEED_SAMPLE_DATA=true \
    RUST_LOG=info

EXPOSE 8080
VOLUME ["/var/lib/rustgeoserver/data", "/var/lib/rustgeoserver/gwc_cache"]

HEALTHCHECK --interval=15s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -sf http://127.0.0.1:${GEOSERVER_PORT}/healthz || exit 1

USER rustgeoserver
ENTRYPOINT ["/usr/local/bin/entrypoint.sh"]
