#!/bin/sh
set -eu

DATA_DIR="${GEOSERVER_DATA_DIR:-/var/lib/rustgeoserver/data}"
CACHE_DIR="${GEOSERVER_CACHE_DIR:-/var/lib/rustgeoserver/gwc_cache}"
mkdir -p "$DATA_DIR" "$CACHE_DIR"

LOCK_DIR="$DATA_DIR/.seed.lock"
DONE_FILE="$DATA_DIR/.seed.done"

if [ "${RUSTGEOSERVER_SEED_SAMPLE_DATA:-true}" = "true" ] && [ ! -f "$DATA_DIR/global.xml" ]; then
    # Atomic mkdir lock ensures only one container seeds a shared data_dir in swarm mode.
    if mkdir "$LOCK_DIR" 2>/dev/null; then
        trap 'rmdir "$LOCK_DIR" 2>/dev/null || true' EXIT INT TERM
        if [ ! -f "$DATA_DIR/global.xml" ] && [ -d /opt/rustgeoserver/sample_data ]; then
            echo "[entrypoint] Seeding initial GeoServer sample data directory into $DATA_DIR"
            cp -rn /opt/rustgeoserver/sample_data/* "$DATA_DIR/" || true
        fi
        date -u +%s > "$DONE_FILE"
        rmdir "$LOCK_DIR" 2>/dev/null || true
        trap - EXIT INT TERM
    else
        echo "[entrypoint] Waiting for another replica to finish seeding $DATA_DIR..."
        WAIT=0
        while [ ! -f "$DONE_FILE" ] && [ ! -f "$DATA_DIR/global.xml" ] && [ "$WAIT" -lt 60 ]; do
            sleep 0.5
            WAIT=$((WAIT + 1))
        done
        if [ ! -f "$DATA_DIR/global.xml" ]; then
            echo "[entrypoint] Warning: timed out waiting for seed lock; continuing." >&2
        fi
    fi
fi

exec /usr/local/bin/rustgeoserver
