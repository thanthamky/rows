<p align="center">
  <img src="crates/rgs-web/assets/icon/icon-128.png" width="96" height="96" alt="ROWS — Rust OGC Web Service" />
</p>

<h1 align="center">ROWS</h1>
<h3 align="center">Rust OGC Web Service</h3>

<p align="center">
  <strong>Fast. Less Memory. Lightweight OGC Web Service.</strong><br/>
  If you can use GeoServer, <strong>ROWS</strong> is your production-grade alternative for serving enterprise organization GIS data.
</p>

<p align="center">
  <img alt="Status" src="https://img.shields.io/badge/status-soft%20launch%20v0.1.0-0284c7" />
  <img alt="Memory" src="https://img.shields.io/badge/RAM-42%C3%97%20less%20than%20GeoServer-059669" />
  <img alt="Capabilities" src="https://img.shields.io/badge/WMS%20GetCaps-40%C3%97%20faster-4f46e5" />
  <img alt="Container" src="https://img.shields.io/badge/docker-388%20MB%20(2.6%C3%97%20smaller)-0ea5e9" />
  <img alt="Binary" src="https://img.shields.io/badge/binary-25%20MB%20(7.1%C3%97%20smaller)-7c3aed" />
  <img alt="Tests" src="https://img.shields.io/badge/tests-39%2F39%20passing-059669" />
  <img alt="i18n" src="https://img.shields.io/badge/i18n-EN%20%7C%20TH-0d9488" />
  <img alt="License" src="https://img.shields.io/badge/license-GPL--2.0--or--later-64748b" />
</p>

---

## Faster. Smaller. Built for Enterprise GIS.

Stop paying for gigabytes of idle JVM memory just to serve your organization's maps, vector layers, and rasters.

**ROWS (Rust OGC Web Service)** brings the core **GeoServer** workflow (`data_dir`, OGC standards, SLD styling, `users.xml`, PostGIS, REST API, tile caching) into **one stripped 25 MB Rust binary** — delivering instant startup, zero GC pauses, a modern rounded portal, and drop-in multi-container Swarm scaling.

| Highlight | ROWS `v0.1.0` | GeoServer `2.27.4` | Advantage |
| --- | ---: | ---: | --- |
| **Warm container RAM** | **133.7 MiB** | 5.54 GiB | **42× less memory** |
| **WMS `GetCapabilities 1.3.0`** | **0.77 ms** *(37.5 KB)* | 30.74 ms *(141.3 KB)*\* | **40× faster** |
| **Web Portal `/web/`** | **1.00 ms** *(full HTML)* | 31.15 ms *(302 redirect only)* | **31× faster** |
| **Compiled artifact** | **25 MB** native binary | 178 MB WAR *(excl. JVM/Tomcat)* | **7.1× smaller** |
| **OS threads (PIDs)** | **25** | 85 | **3.4× fewer threads** |
| **Docker image size** | **388 MB** *(~112 MB w/o GDAL)* | 1.02 GB | **2.6× smaller** |
| **Vector WMS `GetMap` *(512×320)*** | **6.19 ms** | — | Single-digit ms |
| **Float Raster NDVI *(512×512)*** | **16.05 ms** | — | Full `Spectral_r` ramp |

> **Even 5× ROWS containers + Nginx load balancer (`456.6 MiB` total RAM) use ~12× less memory than a single GeoServer container.**

*\*GeoServer's capabilities XML on our test host carries more GeoNode layers (~3.8× larger payload), which accounts for part of the latency difference.*

---

## Why Teams Switch to ROWS

- **Production-Grade GeoServer Alternative** — Keep your existing GeoServer `data_dir` XML (`global.xml`, `workspaces/`, `styles/`, `layergroups/`), real SLD stylesheets, and **`digest1:`** (Jasypt SHA-256) password hashes — plus `argon2:` and `plain:` encoders.
- **Multi-Container & Swarm Ready *(Featured)*** — Run **3, 5, or *N* identical containers** mounting one shared `data_dir` and `gwc_cache` behind Nginx with **zero Redis** and **zero sticky cookies**. Catalog changes, security rules, audit history, login/logout sessions, and per-layer GWC tile invalidations sync automatically.
- **One-Page Quick Publish** — Skip the tedious *Workspace → Store → Layer → Style* wizard. Drop multi-file **Shapefiles** (`.shp+.dbf+.shx+.prj`), **GeoJSON**, **GeoPackage**, **GeoTIFF** (single or ImageMosaic), **ZIP**, **KML/GPX/DXF**, or **CSV** into `/web/upload` (or `POST /rest/publish`) and serve live OGC endpoints immediately.
- **Enterprise-Ready Modern Portal** — ArcGIS Online-inspired rounded UI with **Light & Dark themes**, **role-based sidebars & dashboards** (*Anonymous* → Version/Ownership + Public Gallery, *Member* → Accessible Gallery + Tools, *Admin* → Full Executive Portal), **EN/TH multilingual** support (`i18n/*.json`), SLD upload with rendered legend column, pagination/search/filters, and offline OpenLayers 10 preview (OSM basemap toggle, CQL filter, clicked-pixel popup pin) — **zero external CDN dependencies**.
- **Reverse-Proxy Native** — Clean root URLs (`/web/`, `/wms`, `/wfs`, `/ogc`, `/rest`) that transparently run behind any subpath such as `https://maps.yourorg.com/mymapservice/wms` via `X-Forwarded-Prefix`, `APP_CONTEXT_PATH`, or `PROXY_BASE_URL`.
- **Full Open-Standards Stack** — **WMS** 1.1.1/1.3.0, **WFS** 1.0/1.1/2.0 + **WFS-T**, **WCS** 1.0/1.1/2.0.1, **WMTS/TMS/XYZ/WMS-C**, pure-Rust **Mapbox Vector Tiles (`.pbf`)**, **CSW** 2.0.2, **WPS** 1.0.0, **OGC API** (*Features, Tiles, Coverages, Maps, Styles*), and GeoServer-compatible **REST API**.

---

## Rapid Deploy with Docker

> Published & live on Docker Hub: **`thanthamky/rows:latest`** (`388 MB` image, **`~146 MB`** compressed download). Tested cold boot to `/healthz 200` in **0.35 s** at **5.9 MiB** idle RAM.

### 1. Single Container — Zero Clone *(Fastest, with sample data)*

```bash
docker run -d \
  --name rows \
  --restart unless-stopped \
  -p 18080:8080 \
  -v rows_data:/var/lib/rustgeoserver/data \
  -v rows_gwc:/var/lib/rustgeoserver/gwc_cache \
  thanthamky/rows:latest
```

*Default login on the seeded sample dataset is `admin` / `geoserver` — change the password immediately in **Administration → Users & Groups** for exposed deployments.*

### 2. Clean Production Container *(Blank `data_dir` + custom admin credentials)*

```bash
docker run -d \
  --name rows \
  --restart unless-stopped \
  -p 18080:8080 \
  -v rows_data:/var/lib/rustgeoserver/data \
  -v rows_gwc:/var/lib/rustgeoserver/gwc_cache \
  -e RUSTGEOSERVER_SEED_SAMPLE_DATA=false \
  -e GEOSERVER_ADMIN_USER=myadmin \
  -e GEOSERVER_ADMIN_PASSWORD=change-me-strong \
  thanthamky/rows:latest
```

### 3. Mount Your Existing GeoServer `data_dir`

```bash
docker run -d \
  --name rows \
  --restart unless-stopped \
  -p 18080:8080 \
  -v /path/to/geoserver/data_dir:/var/lib/rustgeoserver/data \
  -v rows_gwc:/var/lib/rustgeoserver/gwc_cache \
  -e RUSTGEOSERVER_SEED_SAMPLE_DATA=false \
  thanthamky/rows:latest
```

### 4. Build & Run Full Stack (ROWS + PostGIS)

```bash
git clone https://github.com/thanthamky/rows.git
cd rows
docker compose up -d --build
```

### Verify Deployment

```bash
curl -sf http://localhost:18080/healthz
# {"catalog_rev":2,"instance":"...","service":"rustgeoserver","status":"ok"}
```

| Service | URL | Notes |
| --- | --- | --- |
| **ROWS Web Portal** | `http://localhost:18080/web/` | Sample login: `admin` / `geoserver` |
| **Quick Publish** | `http://localhost:18080/web/upload` | Multi-file drag & drop uploader |
| **OGC API Hub** | `http://localhost:18080/ogc` | Interactive HTML + OpenAPI 3.0 |
| **Health & Metrics** | `http://localhost:18080/healthz` · `/metrics` | JSON health + Prometheus scrape |
| **PostGIS** *(Compose)* | `127.0.0.1:15432` | Pre-seeded `cities`, `parcels`, `roads` |

> Default host ports (`18080`, `19080`, `19180`, `15432`) avoid colliding with existing `8080` / `5432` GeoServer or PostgreSQL services.

### Publish Enterprise GIS Data in One `curl` Call

```bash
curl -u admin:geoserver -X POST http://localhost:18080/rest/publish \
  -F "workspace=org" \
  -F "new_workspace=org" \
  -F "name=parcels" \
  -F "title=Organization Parcels" \
  -F "conflict=overwrite" \
  -F "files=@parcels.shp" \
  -F "files=@parcels.dbf" \
  -F "files=@parcels.shx" \
  -F "files=@parcels.prj"
```

Immediately live at `/wms`, `/wfs`, `/ogc/features/v1/collections/org:parcels/items`, `/gwc/service/xyz/org:parcels/{z}/{x}/{y}.png`, and `/web/preview?layer=org:parcels`.

---

## Multi-Container / Swarm Mode (Featured)

Scale ROWS across **3, 5, or *N* containers** sharing a single `data_dir` and `gwc_cache` behind Nginx HTTP/1.1 `keepalive` load balancing — **no Redis, no external session store, no sticky cookies**:

```mermaid
flowchart LR
  Users["GIS Clients / QGIS / Browsers"] --> LB["Nginx Load Balancer (rgs_lb :19180)"]
  LB --> N1["ROWS Node #1"]
  LB --> N2["ROWS Node #2"]
  LB --> N3["ROWS Node #3..N"]
  N1 --> Data["Shared data_dir + gwc_cache"]
  N2 --> Data
  N3 --> Data
  N1 -.-> PG["PostGIS (optional)"]
  N2 -.-> PG
  N3 -.-> PG
```

- **Atomic revision signals** (`.rgs_catalog_rev`, `.rgs_security_rev`, per-layer `.rgs_gwc_epochs.json`) keep every replica synced within `RGS_CLUSTER_SYNC_MS` (default `1000 ms`).
- **Shared sessions & HMAC secrets** (`security/.sessions/`, `RGS_SESSION_SECRET` / auto-created `security/.session_secret`) keep logins and logouts consistent across every replica.
- **Race-free simultaneous boot** via atomic `mkdir .seed.lock` in `docker/entrypoint.sh`.
- **Per-request node visibility** via `X-RGS-Instance` header and `/healthz` (`instance`, `catalog_rev`).

```bash
# 3 replicas behind Nginx LB (http://127.0.0.1:19180)
docker compose -f docker-compose.swarm.yml up -d --scale rustgeoserver_node=3
docker restart rgs_lb

# Scale to 5 replicas
docker compose -f docker-compose.swarm.yml up -d --scale rustgeoserver_node=5 --no-recreate
docker restart rgs_lb

# Or deploy directly to Docker Swarm
docker stack deploy -c docker-compose.swarm.yml rows
```

> **Tip:** Under Docker Compose, run `docker restart rgs_lb` after changing replica count so Nginx OSS immediately re-resolves all container IPs into its `keepalive` upstream pool.

### Measured Throughput: 1× vs. 3× vs. 5× *(Single 24-Core Host)*

Persistent HTTP/1.1 keep-alive benchmark, **0 errors** across every run, exact round-robin verified via `X-RGS-Instance`:

| Workload (`concurrency`, `requests`) | 1× Direct (`:18080`) | 3× Nginx LB (`:19180`) | 5× Nginx LB (`:19180`) |
| --- | ---: | ---: | ---: |
| `/healthz` (`c=64, n=2000`) | 6,944.7 req/s | **7,607.3 req/s** *(+9.5%)* | 7,429.2 req/s |
| `/web/` portal (`c=32, n=1000`) | 4,984.0 req/s | 6,026.3 req/s *(+20.9%)* | **6,041.1 req/s** *(+21.2%)* |
| WMS Vector `topp:states` 512×320 (`c=24, n=480`) | **2,158.8 req/s** | 1,966.7 req/s | 1,995.2 req/s |
| WMS Raster `ne:audit_ndvi` 512×512 (`c=16, n=240`) | **719.0 req/s** | 671.0 req/s | 654.4 req/s |
| **Total stack RAM** *(incl. Nginx LB)* | `127.2 MiB` | **`252.6 MiB`** | **`456.6 MiB`** |

*Cross-replica checks verified at both 3× and 5×:* login → all nodes authenticated (`6/6/6/6/6`), logout → revoked everywhere, `POST /rest/publish` on 1 node → synced & served via WFS on all nodes (`6/6/6/6/6`).

*On a single 24-core host, one ROWS container already utilizes all CPU cores via Tokio, so CPU-bound PNG rendering stays flat across 1×/3×/5× (~8% proxy hop overhead). Across multiple hosts in Swarm/Kubernetes, CPU scales horizontally while delivering HA failover and zero-downtime rolling deployments.*

---

## Architecture

```mermaid
flowchart TB
  Client["GIS Clients / QGIS / OpenLayers / Browser"] --> Server["rgs-server (Axum + Tower + Cluster Sync)"]
  Server --> Web["rgs-web (ArcGIS-style Portal, i18n, Quick Publish)"]
  Server --> Rest["rgs-rest (/rest/* Config API)"]
  Server --> Ows["rgs-ows (WMS, WFS/WFS-T, WCS, CSW, WPS)"]
  Server --> Gwc["rgs-gwc (WMTS, TMS, XYZ, MVT, Seeding)"]
  Server --> OgcApi["rgs-ogcapi (Features, Tiles, Coverages, Maps, Styles)"]
  Ows --> Style["rgs-style (SLD/CSS/MBStyle + tiny-skia/resvg/ab_glyph)"]
  Gwc --> Style
  Ows --> Store["rgs-store (GeoRust + PostGIS + GPKG + GDAL/OGR)"]
  Rest --> Core["rgs-core (XML Catalog, CRS, CQL/Filter, Audit)"]
  Web --> Core
  Server --> Sec["rgs-security (digest1/argon2, Shared Sessions, ACLs)"]
```

| Crate | Responsibility |
| --- | --- |
| `rgs-core` | GeoServer-compatible XML catalog, atomic writes + `.rgs_catalog_rev`, pure-Rust CRS registry (+ `cs2cs` fallback), CQL & OGC XML filter parser/PostGIS pushdown, audit log, stats |
| `rgs-security` | Users/groups/roles, `digest1:` / `argon2:` / `plain:` encoders, layer/service/REST ACLs, HTTP Basic, AuthKey, shared file-backed sessions, HMAC Remember-Me |
| `rgs-store` | PostGIS (`sqlx`, WFS-T pushdown), Shapefile (`rstar` index), GeoPackage (`rusqlite` + GPB/WKB), GeoJSON (writable), GeoTIFF, WorldImage, ArcGrid, ImageMosaic, cascaded WMS, GDAL/OGR fallback |
| `rgs-style` | SLD 1.0/1.1 parser, CSS & Mapbox GL Style JSON converters, anti-aliased `tiny-skia` + `resvg` + `ab_glyph` renderer, raster ColorMap ramps, haloed collision-avoiding labels, legends |
| `rgs-ows` | WMS 1.1.1/1.3.0, WFS 1.0/1.1/2.0 + WFS-T (`GeoJSON`, `GML`, `CSV`, `KML`, `SHAPE-ZIP`, `GPKG`), WCS 1.0/1.1/2.0.1, CSW 2.0.2, WPS 1.0.0 |
| `rgs-gwc` | Integrated tile cache (`HIT`/`MISS`/`ETag`), WMTS, TMS, XYZ, WMS-C, pure-Rust MVT `.pbf`, seed/reseed/truncate tasks, per-layer cross-replica invalidation |
| `rgs-ogcapi` | `/ogc` hub + Features v1 (CRUD, CQL, OpenAPI 3.0), Tiles v1, Coverages v1, Maps v1, Styles v1 |
| `rgs-rest` | GeoServer-compatible `/rest/*` API, file upload, traversal-safe `/rest/resource/*`, `POST /rest/publish` |
| `rgs-web` | Rounded portal UI, Light/Dark themes, EN/TH i18n (`i18n/` hot-reloadable), RBAC sidebars/dashboards, embedded OpenLayers 10, SLD uploader, Quick Publish wizard, custom icons |
| `rgs-server` | Production binary (`rustgeoserver` for drop-in compatibility), CORS, gzip, body limits, cluster sync loop, `X-RGS-Instance`, `/healthz`, `/readyz`, `/metrics` |

---

## Configuration

> Existing `GEOSERVER_*` environment variables and volume paths are preserved for effortless drop-in migration.

| Variable | Default | Purpose |
| --- | --- | --- |
| `GEOSERVER_DATA_DIR` | `/var/lib/rustgeoserver/data` | Persistent (or shared Swarm) catalog & data directory |
| `GEOSERVER_CACHE_DIR` | `/var/lib/rustgeoserver/gwc_cache` | Persistent (or shared Swarm) tile cache directory |
| `GEOSERVER_PORT` | `8080` | Container HTTP listen port |
| `APP_CONTEXT_PATH` | *(root)* | Optional subpath prefix (e.g. `/mymapservice`) |
| `PROXY_BASE_URL` | *(auto-detect)* | Explicit reverse-proxy base URL or path |
| `RGS_CLUSTER_SYNC_MS` | `1000` | Shared-`data_dir` sync interval in ms (min `200`) |
| `RGS_SESSION_SECRET` | *(auto-created)* | Shared HMAC key for Remember-Me tokens across replicas |
| `RGS_INSTANCE_ID` | `$HOSTNAME` | Override `X-RGS-Instance` response header |
| `RGS_MAX_UPLOAD_MB` | `500` | Max multipart upload limit (MB) |
| `I18N_DIR` | `/opt/rustgeoserver/i18n` | External locale JSON folder (`en.json`, `th.json`) |
| `DEFAULT_LANG` | `en` | Fallback UI language |
| `GEOSERVER_ADMIN_USER` | `admin` | Bootstrap admin username |
| `GEOSERVER_ADMIN_PASSWORD` | `geoserver` | Bootstrap admin password |
| `RUSTGEOSERVER_SEED_SAMPLE_DATA` | `true` | Seed sample dataset on first boot (lock-protected) |

### Reverse Proxy Subpath Example (`/mymapservice/`)

```bash
docker compose -f docker-compose.proxy.yml up -d
# Portal: http://localhost:19080/mymapservice/web/
# WMS:    http://localhost:19080/mymapservice/wms?SERVICE=WMS&REQUEST=GetCapabilities
```

---

## Soft-Launch Status & Honest Trade-Offs

**ROWS v0.1.0 (Soft Launch)** is tested (**39/39** unit + E2E tests) and built to serve standard enterprise OGC workloads reliably at a fraction of the hardware cost.

**Where ROWS beats GeoServer today:**
- **42× less RAM**, **40× faster capabilities**, **31× faster portal**, **7.1× smaller binary**, **2.6× smaller image**
- Zero JVM warmup/GC pauses, ideal for small containers, high-density hosting, and edge nodes
- Built-in One-Page Quick Publish, modern Dark/Light EN/TH portal, RBAC views, and zero-Redis Swarm scaling

**Where upstream GeoServer 2.x still leads:**
- Long-tail enterprise extensions (Oracle, SQL Server, ArcSDE, NetCDF, GRIB, GeoFence, Keycloak/OIDC/LDAP/SAML)
- Complex multi-rule SLD/CSS edge cases, app-schema GML, and extensive WPS libraries
- Decades of field-hardened edge-case coverage across legacy GIS clients

**Shared storage requirement:** Multi-container sync relies on POSIX atomic rename semantics on the shared `data_dir` (supported on Docker local volumes, ext4/xfs bind mounts, and NFSv4/EFS).

---

## Development & Verification

```bash
# Run all 39 unit & end-to-end tests
cargo test --workspace

# Smoke-check live endpoints
curl -s http://localhost:18080/healthz
curl -s "http://localhost:18080/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities" | head -n 5
curl -s "http://localhost:18080/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames=topp:states&outputFormat=application/json&count=2"
curl -s "http://localhost:18080/gwc/service/xyz/topp:states/2/0/1.pbf" -o tile.pbf
```

---

## Sample Data & License

Bundled `sample_data/` is derived from upstream GeoServer's official `data/release` dataset (`topp`, `sf`, `tiger`, `nurc`, `ne` workspaces). `docker/init-postgis.sql` seeds sample PostGIS tables on first boot.

Licensed under **GPL-2.0-or-later**.
