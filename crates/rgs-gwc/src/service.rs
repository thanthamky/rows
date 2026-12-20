use crate::gridset::GridSetRegistry;
use crate::mvt::encode_mvt_tile;
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use dashmap::DashMap;
use rgs_core::catalog::atomic_write;
use rgs_core::xml_util::xml_escape;
use rgs_core::{CrsRegistry, LayerType};
use rgs_ows::{query_param, wms::render_map_bytes, AppServices};
use rgs_store::QueryOptions;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum SeedTaskStatus {
    Pending,
    Running,
    Completed,
    Aborted,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeedTask {
    pub id: String,
    pub layer: String,
    pub gridset: String,
    pub format: String,
    pub zoom_start: u8,
    pub zoom_stop: u8,
    pub operation: String, // "seed" | "reseed" | "truncate"
    pub status: SeedTaskStatus,
    pub tiles_total: u64,
    pub tiles_done: u64,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub message: Option<String>,
}

pub struct GwcManager {
    pub svc: Arc<AppServices>,
    pub gridsets: Arc<GridSetRegistry>,
    pub cache_dir: PathBuf,
    pub cache_hits: AtomicU64,
    pub cache_misses: AtomicU64,
    pub tasks: DashMap<String, SeedTask>,
    hot_tiles: DashMap<String, bytes::Bytes>,
    hot_bytes: AtomicU64,
    inflight: DashMap<String, Arc<tokio::sync::Mutex<()>>>,
    dir_stats_cache: std::sync::Mutex<Option<(std::time::Instant, u64, u64)>>,
    layer_epochs: std::sync::Mutex<BTreeMap<String, String>>,
}

const MAX_HOT_CACHE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_HOT_TILE_BYTES: usize = 512 * 1024;

impl GwcManager {
    pub fn new(svc: Arc<AppServices>) -> Self {
        let cache_dir = svc.cache_dir.clone();
        let _ = fs::create_dir_all(&cache_dir);
        let init_epochs = read_gwc_epochs(&cache_dir);
        Self {
            svc,
            gridsets: Arc::new(GridSetRegistry::new()),
            cache_dir,
            cache_hits: AtomicU64::new(0),
            cache_misses: AtomicU64::new(0),
            tasks: DashMap::new(),
            hot_tiles: DashMap::new(),
            hot_bytes: AtomicU64::new(0),
            inflight: DashMap::new(),
            dir_stats_cache: std::sync::Mutex::new(None),
            layer_epochs: std::sync::Mutex::new(init_epochs),
        }
    }

    fn evict_hot_prefix(&self, safe_layer: &str) {
        let prefix = format!("{safe_layer}|");
        let mut freed = 0u64;
        self.hot_tiles.retain(|k, v| {
            if k.starts_with(&prefix) {
                freed += v.len() as u64;
                false
            } else {
                true
            }
        });
        if freed > 0 {
            let mut cur = self.hot_bytes.load(Ordering::Relaxed);
            loop {
                let next = cur.saturating_sub(freed);
                match self.hot_bytes.compare_exchange_weak(cur, next, Ordering::Relaxed, Ordering::Relaxed) {
                    Ok(_) => break,
                    Err(actual) => cur = actual,
                }
            }
        }
    }

    /// Synchronizes per-layer truncation epochs across replicas sharing `cache_dir`.
    pub fn sync_cluster_epochs(&self) -> usize {
        let disk = read_gwc_epochs(&self.cache_dir);
        if disk.is_empty() {
            return 0;
        }
        let mut changed = Vec::new();
        {
            let mut seen = self.layer_epochs.lock().unwrap_or_else(|e| e.into_inner());
            for (layer, tok) in disk {
                if seen.get(&layer) != Some(&tok) {
                    seen.insert(layer.clone(), tok);
                    changed.push(layer);
                }
            }
        }
        for safe_layer in &changed {
            self.evict_hot_prefix(safe_layer);
        }
        if !changed.is_empty() {
            if let Ok(mut guard) = self.dir_stats_cache.lock() {
                *guard = None;
            }
        }
        changed.len()
    }

    pub fn clear_hot_cache(&self) {
        self.hot_tiles.clear();
        self.hot_bytes.store(0, Ordering::Relaxed);
        if let Ok(mut guard) = self.dir_stats_cache.lock() {
            *guard = None;
        }
    }

    fn hot_put(&self, key: String, data: bytes::Bytes) {
        if data.len() > MAX_HOT_TILE_BYTES {
            return;
        }
        let add = data.len() as u64;
        if self.hot_bytes.load(Ordering::Relaxed) + add > MAX_HOT_CACHE_BYTES {
            // Simple bounded clear keeps RAM strictly capped under heavy tile churn.
            self.hot_tiles.clear();
            self.hot_bytes.store(0, Ordering::Relaxed);
        }
        if let Some(prev) = self.hot_tiles.insert(key, data) {
            self.hot_bytes.fetch_sub(prev.len() as u64, Ordering::Relaxed);
        }
        self.hot_bytes.fetch_add(add, Ordering::Relaxed);
    }

    pub fn tile_path(&self, layer: &str, gridset: &str, z: u8, x: u64, y: u64, ext: &str) -> PathBuf {
        let safe_layer = layer.replace(':', "_").replace('/', "_");
        let safe_gs = gridset.replace(':', "_");
        self.cache_dir
            .join(safe_layer)
            .join(safe_gs)
            .join(z.to_string())
            .join(x.to_string())
            .join(format!("{y}.{ext}"))
    }

    pub fn cache_stats(&self) -> (u64, u64, u64, u64) {
        let hits = self.cache_hits.load(Ordering::Relaxed);
        let misses = self.cache_misses.load(Ordering::Relaxed);
        let (files, bytes) = {
            let mut guard = self.dir_stats_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((at, f, b)) = *guard {
                if at.elapsed() < std::time::Duration::from_secs(5) {
                    (f, b)
                } else {
                    let (f, b) = dir_size(&self.cache_dir);
                    *guard = Some((std::time::Instant::now(), f, b));
                    (f, b)
                }
            } else {
                let (f, b) = dir_size(&self.cache_dir);
                *guard = Some((std::time::Instant::now(), f, b));
                (f, b)
            }
        };
        (hits, misses, files, bytes)
    }

    pub fn truncate_layer(&self, layer: &str) -> u64 {
        let safe_layer = layer.replace(':', "_").replace('/', "_");
        self.evict_hot_prefix(&safe_layer);
        let dir = self.cache_dir.join(&safe_layer);
        let (files, _) = dir_size(&dir);
        if dir.exists() {
            let _ = fs::remove_dir_all(&dir);
        }
        if let Ok(mut guard) = self.dir_stats_cache.lock() {
            *guard = None;
        }
        // Broadcast per-layer epoch so sibling containers evict only this layer from RAM cache.
        let tok = format!(
            "{}-{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
            Uuid::new_v4().simple()
        );
        let mut map = read_gwc_epochs(&self.cache_dir);
        map.insert(safe_layer.clone(), tok.clone());
        if let Ok(json) = serde_json::to_vec(&map) {
            let _ = atomic_write(&self.cache_dir.join(".rgs_gwc_epochs.json"), &json);
        }
        if let Ok(mut seen) = self.layer_epochs.lock() {
            seen.insert(safe_layer, tok);
        }
        files
    }

    pub async fn get_or_render_tile(
        &self,
        layer_name: &str,
        gridset_name: &str,
        z: u8,
        col: u64,
        row_top_down: u64,
        ext: &str,
        auth: &rgs_security::AuthContext,
    ) -> Result<(Vec<u8>, &'static str, bool), (StatusCode, String)> {
        let Some(gs) = self.gridsets.get(gridset_name) else {
            return Err((StatusCode::BAD_REQUEST, format!("Unknown GridSet '{gridset_name}'")));
        };
        let Some(layer) = self.svc.catalog.find_layer(layer_name) else {
            return Err((StatusCode::NOT_FOUND, format!("Layer '{layer_name}' not found")));
        };
        if !self.svc.security.can_access_layer(auth, &layer.workspace, &layer.name, "r") {
            return Err((StatusCode::FORBIDDEN, "Forbidden".into()));
        }

        let norm_ext = ext.to_lowercase();
        let ct = match norm_ext.as_str() {
            "pbf" | "mvt" => "application/vnd.mapbox-vector-tile",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            _ => "image/png",
        };
        let safe_layer = layer.prefixed_name().replace(':', "_").replace('/', "_");
        let hot_key = format!("{safe_layer}|{}|{z}|{col}|{row_top_down}|{norm_ext}", gs.name);
        if let Some(hit) = self.hot_tiles.get(&hot_key) {
            self.cache_hits.fetch_add(1, Ordering::Relaxed);
            return Ok((hit.value().to_vec(), ct, true));
        }

        let path = self.tile_path(&layer.prefixed_name(), &gs.name, z, col, row_top_down, &norm_ext);
        if path.exists() {
            if let Ok(bytes) = fs::read(&path) {
                self.hot_put(hot_key, bytes::Bytes::from(bytes.clone()));
                self.cache_hits.fetch_add(1, Ordering::Relaxed);
                return Ok((bytes, ct, true));
            }
        }

        // Singleflight coalescing: only one concurrent task renders a given cold tile.
        let gate = self
            .inflight
            .entry(hot_key.clone())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone();
        let _guard = gate.lock().await;

        if let Some(hit) = self.hot_tiles.get(&hot_key) {
            self.cache_hits.fetch_add(1, Ordering::Relaxed);
            return Ok((hit.value().to_vec(), ct, true));
        }
        if path.exists() {
            if let Ok(bytes) = fs::read(&path) {
                self.hot_put(hot_key.clone(), bytes::Bytes::from(bytes.clone()));
                self.inflight.remove(&hot_key);
                self.cache_hits.fetch_add(1, Ordering::Relaxed);
                return Ok((bytes, ct, true));
            }
        }

        self.cache_misses.fetch_add(1, Ordering::Relaxed);

        let bbox = gs.tile_bbox_top_down(z, col, row_top_down);
        let bytes = if norm_ext == "pbf" || norm_ext == "mvt" {
            if layer.layer_type != LayerType::Vector {
                self.inflight.remove(&hot_key);
                return Err((StatusCode::BAD_REQUEST, "Vector tiles require a vector layer".into()));
            }
            let opts = QueryOptions {
                bbox: Some(bbox.clone()),
                target_crs: Some(CrsRegistry::normalize_code(&gs.srs)),
                ..Default::default()
            };
            let fc = self
                .svc
                .query_vector_layer(&layer, &opts)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
            encode_mvt_tile(&layer.name, &fc.features, &bbox)
        } else {
            let fmt = if norm_ext == "jpg" || norm_ext == "jpeg" {
                "image/jpeg"
            } else if norm_ext == "gif" {
                "image/gif"
            } else {
                "image/png"
            };
            let (img, _) = render_map_bytes(
                &self.svc,
                None,
                &[layer.prefixed_name()],
                &[],
                &bbox,
                gs.tile_width,
                gs.tile_height,
                fmt,
                norm_ext == "png",
                None,
                None,
                None,
                auth,
            )
            .await?;
            img
        };

        let _ = atomic_write(&path, &bytes);
        self.hot_put(hot_key.clone(), bytes::Bytes::from(bytes.clone()));
        self.inflight.remove(&hot_key);
        Ok((bytes, ct, false))
    }

    pub fn start_seed_task(
        self: &Arc<Self>,
        layer: String,
        gridset: String,
        format: String,
        zoom_start: u8,
        zoom_stop: u8,
        operation: String,
    ) -> SeedTask {
        let id = Uuid::new_v4().simple().to_string()[..12].to_string();
        let z0 = zoom_start.min(zoom_stop).min(12);
        let z1 = zoom_stop.max(z0).min(12);
        let gs = self.gridsets.get(&gridset).unwrap_or_else(|| self.gridsets.get("EPSG:4326").unwrap());
        let mut total = 0u64;
        if let Some(l) = self.svc.catalog.find_layer(&layer) {
            let bb = self.svc.layer_bbox_in_crs(&l, &gs.srs);
            for z in z0..=z1 {
                let (c0, r0, c1, r1) = tile_range_for_bbox(&gs, z, &bb);
                total += (c1 - c0 + 1) * (r1 - r0 + 1);
            }
        }
        let task = SeedTask {
            id: id.clone(),
            layer: layer.clone(),
            gridset: gs.name.clone(),
            format: format.clone(),
            zoom_start: z0,
            zoom_stop: z1,
            operation: operation.clone(),
            status: SeedTaskStatus::Running,
            tiles_total: total.min(2000),
            tiles_done: 0,
            started_at: chrono::Utc::now().to_rfc3339(),
            finished_at: None,
            message: None,
        };
        self.tasks.insert(id.clone(), task.clone());

        let me = self.clone();
        tokio::spawn(async move {
            if operation.eq_ignore_ascii_case("truncate") {
                let removed = me.truncate_layer(&layer);
                if let Some(mut t) = me.tasks.get_mut(&id) {
                    t.status = SeedTaskStatus::Completed;
                    t.tiles_done = removed;
                    t.tiles_total = removed;
                    t.finished_at = Some(chrono::Utc::now().to_rfc3339());
                    t.message = Some(format!("Truncated {removed} cached tile(s)"));
                }
                return;
            }
            if operation.eq_ignore_ascii_case("reseed") {
                me.truncate_layer(&layer);
            }
            let ext = match format.to_lowercase().as_str() {
                s if s.contains("pbf") || s.contains("mvt") => "pbf",
                s if s.contains("jpeg") || s.contains("jpg") => "jpg",
                _ => "png",
            };
            let admin_auth = rgs_security::AuthContext {
                username: "gwc-seeder".into(),
                roles: ["ADMIN".to_string()].into_iter().collect(),
                authenticated: true,
                method: rgs_security::AuthMethod::Session,
                csrf_token: None,
            };
            let mut done = 0u64;
            if let Some(l) = me.svc.catalog.find_layer(&layer) {
                let bb = me.svc.layer_bbox_in_crs(&l, &gs.srs);
                'outer: for z in z0..=z1 {
                    let (c0, r0, c1, r1) = tile_range_for_bbox(&gs, z, &bb);
                    for col in c0..=c1 {
                        for row in r0..=r1 {
                            if done >= 2000 {
                                break 'outer;
                            }
                            if let Some(cur) = me.tasks.get(&id) {
                                if cur.status == SeedTaskStatus::Aborted {
                                    break 'outer;
                                }
                            }
                            let _ = me.get_or_render_tile(&layer, &gs.name, z, col, row, ext, &admin_auth).await;
                            done += 1;
                            if let Some(mut t) = me.tasks.get_mut(&id) {
                                t.tiles_done = done;
                            }
                        }
                    }
                }
            }
            if let Some(mut t) = me.tasks.get_mut(&id) {
                if t.status == SeedTaskStatus::Running {
                    t.status = SeedTaskStatus::Completed;
                }
                t.finished_at = Some(chrono::Utc::now().to_rfc3339());
                t.message = Some(format!("Processed {done} tile(s)"));
            }
        });

        task
    }
}

fn tile_range_for_bbox(gs: &crate::gridset::GridSet, z: u8, bb: &rgs_core::BoundingBox) -> (u64, u64, u64, u64) {
    let (cols, rows) = gs.matrix_dims(z);
    let tw = gs.extent.width() / cols.max(1) as f64;
    let th = gs.extent.height() / rows.max(1) as f64;
    let c0 = (((bb.minx - gs.extent.minx) / tw).floor() as i64).clamp(0, cols as i64 - 1) as u64;
    let c1 = (((bb.maxx - gs.extent.minx) / tw).floor() as i64).clamp(0, cols as i64 - 1) as u64;
    let r0 = (((gs.extent.maxy - bb.maxy) / th).floor() as i64).clamp(0, rows as i64 - 1) as u64;
    let r1 = (((gs.extent.maxy - bb.miny) / th).floor() as i64).clamp(0, rows as i64 - 1) as u64;
    (c0.min(c1), r0.min(r1), c0.max(c1), r0.max(r1))
}

fn dir_size(path: &PathBuf) -> (u64, u64) {
    let mut files = 0u64;
    let mut bytes = 0u64;
    if let Ok(entries) = fs::read_dir(path) {
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                let (f, b) = dir_size(&p);
                files += f;
                bytes += b;
            } else if let Ok(md) = e.metadata() {
                files += 1;
                bytes += md.len();
            }
        }
    }
    (files, bytes)
}

pub fn gwc_router(gwc: Arc<GwcManager>) -> Router {
    Router::new()
        .route("/gwc/service/wmts", get(wmts_kvp))
        .route("/gwc/service/wmts/rest/{layer}/{style}/{tms}/{z}/{row}/{col}", get(wmts_rest_tile))
        .route("/gwc/service/tms/1.0.0", get(tms_root))
        .route("/gwc/service/tms/1.0.0/{layer_spec}/{z}/{x}/{y_ext}", get(tms_tile))
        .route("/gwc/service/xyz/{layer}/{z}/{x}/{y_ext}", get(xyz_tile))
        .route("/gwc/service/wms", get(wmsc_proxy))
        .route("/gwc/rest/layers", get(rest_layers))
        .route("/gwc/rest/gridsets", get(rest_gridsets))
        .route("/gwc/rest/seed/{layer}", post(rest_seed).get(rest_seed_status))
        .route("/gwc/rest/masstruncate", post(rest_masstruncate))
        .with_state(gwc)
}

fn tile_response(bytes: Vec<u8>, ct: &'static str, cache_hit: bool) -> Response {
    let etag = format!("\"{}\"", hex::encode(&Sha256::digest(&bytes)[..8]));
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, ct.to_string()),
            (header::CACHE_CONTROL, "public, max-age=3600".to_string()),
            (header::ETAG, etag),
            (header::HeaderName::from_static("geowebcache-cache-result"), if cache_hit { "HIT" } else { "MISS" }.to_string()),
        ],
        bytes,
    )
        .into_response()
}

async fn wmts_kvp(
    State(gwc): State<Arc<GwcManager>>,
    headers: HeaderMap,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    let req = query_param(&params, "request").unwrap_or("GetCapabilities").to_uppercase();
    let auth = gwc.svc.authenticate(&headers, &params);
    if req == "GETCAPABILITIES" {
        return wmts_capabilities(&gwc, &headers, &auth);
    }
    if req == "GETTILE" {
        let layer = query_param(&params, "layer").unwrap_or("");
        let tms = query_param(&params, "tilematrixset").unwrap_or("EPSG:900913");
        let tm_raw = query_param(&params, "tilematrix").unwrap_or("0");
        let z: u8 = tm_raw.rsplit(':').next().and_then(|s| s.parse().ok()).unwrap_or(0);
        let row: u64 = query_param(&params, "tilerow").and_then(|s| s.parse().ok()).unwrap_or(0);
        let col: u64 = query_param(&params, "tilecol").and_then(|s| s.parse().ok()).unwrap_or(0);
        let fmt = query_param(&params, "format").unwrap_or("image/png");
        let ext = if fmt.contains("pbf") || fmt.contains("mvt") { "pbf" } else if fmt.contains("jpeg") { "jpg" } else { "png" };
        return match gwc.get_or_render_tile(layer, tms, z, col, row, ext, &auth).await {
            Ok((b, ct, hit)) => tile_response(b, ct, hit),
            Err((s, m)) => (s, m).into_response(),
        };
    }
    (StatusCode::BAD_REQUEST, format!("Unsupported WMTS request: {req}")).into_response()
}

async fn wmts_rest_tile(
    State(gwc): State<Arc<GwcManager>>,
    Path((layer, _style, tms, z, row, col)): Path<(String, String, String, u8, u64, u64)>,
    headers: HeaderMap,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    let auth = gwc.svc.authenticate(&headers, &params);
    let fmt = query_param(&params, "format").unwrap_or("image/png");
    let ext = if fmt.contains("pbf") || fmt.contains("mvt") { "pbf" } else if fmt.contains("jpeg") { "jpg" } else { "png" };
    match gwc.get_or_render_tile(&layer, &tms, z, col, row, ext, &auth).await {
        Ok((b, ct, hit)) => tile_response(b, ct, hit),
        Err((s, m)) => (s, m).into_response(),
    }
}

fn wmts_capabilities(gwc: &GwcManager, headers: &HeaderMap, auth: &rgs_security::AuthContext) -> Response {
    let base = gwc.svc.base_url(headers);
    let layers = gwc.svc.catalog.read(|d| {
        d.layers
            .values()
            .filter(|l| l.enabled && l.advertised && l.gwc_enabled)
            .filter(|l| gwc.svc.security.can_access_layer(auth, &l.workspace, &l.name, "r"))
            .cloned()
            .collect::<Vec<_>>()
    });
    let mut layer_xml = String::new();
    for l in &layers {
        let bb = gwc.svc.layer_bbox_in_crs(l, "EPSG:4326");
        layer_xml.push_str(&format!(
            r#"    <Layer>
      <ows:Title>{0}</ows:Title>
      <ows:Identifier>{0}</ows:Identifier>
      <ows:WGS84BoundingBox><ows:LowerCorner>{1} {2}</ows:LowerCorner><ows:UpperCorner>{3} {4}</ows:UpperCorner></ows:WGS84BoundingBox>
      <Style isDefault="true"><ows:Identifier>{5}</ows:Identifier></Style>
      <Format>image/png</Format>
      <Format>image/jpeg</Format>
      <Format>application/vnd.mapbox-vector-tile</Format>
      <TileMatrixSetLink><TileMatrixSet>EPSG:4326</TileMatrixSet></TileMatrixSetLink>
      <TileMatrixSetLink><TileMatrixSet>EPSG:900913</TileMatrixSet></TileMatrixSetLink>
      <ResourceURL format="image/png" resourceType="tile" template="{6}/gwc/service/wmts/rest/{0}/{{style}}/{{TileMatrixSet}}/{{TileMatrix}}/{{TileRow}}/{{TileCol}}?format=image/png"/>
      <ResourceURL format="application/vnd.mapbox-vector-tile" resourceType="tile" template="{6}/gwc/service/wmts/rest/{0}/{{style}}/{{TileMatrixSet}}/{{TileMatrix}}/{{TileRow}}/{{TileCol}}?format=application/vnd.mapbox-vector-tile"/>
    </Layer>
"#,
            xml_escape(&l.prefixed_name()),
            bb.minx, bb.miny, bb.maxx, bb.maxy,
            xml_escape(&l.default_style),
            xml_escape(&base)
        ));
    }
    let mut tms_xml = String::new();
    for gs in gwc.gridsets.list() {
        let mut matrices = String::new();
        for z in 0..gs.levels.min(18) {
            let (mw, mh) = gs.matrix_dims(z);
            matrices.push_str(&format!(
                "<TileMatrix><ows:Identifier>{}:{z}</ows:Identifier><ScaleDenominator>{:.4}</ScaleDenominator><TopLeftCorner>{} {}</TopLeftCorner><TileWidth>{}</TileWidth><TileHeight>{}</TileHeight><MatrixWidth>{mw}</MatrixWidth><MatrixHeight>{mh}</MatrixHeight></TileMatrix>",
                gs.name, gs.scale_denominator(z), gs.extent.minx, gs.extent.maxy, gs.tile_width, gs.tile_height
            ));
        }
        tms_xml.push_str(&format!(
            "<TileMatrixSet><ows:Identifier>{}</ows:Identifier><ows:SupportedCRS>{}</ows:SupportedCRS>{matrices}</TileMatrixSet>\n",
            xml_escape(&gs.name), xml_escape(&gs.srs)
        ));
    }
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<Capabilities xmlns="http://www.opengis.net/wmts/1.0" xmlns:ows="http://www.opengis.net/ows/1.1" version="1.0.0">
  <ows:ServiceIdentification><ows:Title>ROWS WMTS (GWC)</ows:Title><ows:ServiceType>OGC WMTS</ows:ServiceType><ows:ServiceTypeVersion>1.0.0</ows:ServiceTypeVersion></ows:ServiceIdentification>
  <Contents>
{layer_xml}{tms_xml}  </Contents>
</Capabilities>"#
    );
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response()
}

async fn tms_root(State(gwc): State<Arc<GwcManager>>, headers: HeaderMap) -> Response {
    let base = gwc.svc.base_url(&headers);
    let layers = gwc.svc.catalog.read(|d| d.layers.values().filter(|l| l.enabled).cloned().collect::<Vec<_>>());
    let mut items = String::new();
    for l in &layers {
        items.push_str(&format!(
            r#"<TileMap title="{0}" srs="EPSG:900913" profile="global-mercator" href="{1}/gwc/service/tms/1.0.0/{0}@EPSG:900913@png"/>"#,
            xml_escape(&l.prefixed_name()),
            xml_escape(&base)
        ));
    }
    let xml = format!(r#"<?xml version="1.0" encoding="UTF-8"?><TileMapService version="1.0.0"><TileMaps>{items}</TileMaps></TileMapService>"#);
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml")], xml).into_response()
}

async fn tms_tile(
    State(gwc): State<Arc<GwcManager>>,
    Path((layer_spec, z, x, y_ext)): Path<(String, u8, u64, String)>,
    headers: HeaderMap,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    let auth = gwc.svc.authenticate(&headers, &params);
    let parts: Vec<&str> = layer_spec.split('@').collect();
    let layer = parts[0];
    let gs_name = parts.get(1).copied().unwrap_or("EPSG:900913");
    let (y_str, ext) = y_ext.rsplit_once('.').unwrap_or((&y_ext, "png"));
    let y: u64 = y_str.parse().unwrap_or(0);
    let Some(gs) = gwc.gridsets.get(gs_name) else {
        return (StatusCode::BAD_REQUEST, "Unknown GridSet").into_response();
    };
    let (_, rows) = gs.matrix_dims(z);
    let top_down_row = rows.saturating_sub(1).saturating_sub(y);
    match gwc.get_or_render_tile(layer, gs_name, z, x, top_down_row, ext, &auth).await {
        Ok((b, ct, hit)) => tile_response(b, ct, hit),
        Err((s, m)) => (s, m).into_response(),
    }
}

async fn xyz_tile(
    State(gwc): State<Arc<GwcManager>>,
    Path((layer, z, x, y_ext)): Path<(String, u8, u64, String)>,
    headers: HeaderMap,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    let auth = gwc.svc.authenticate(&headers, &params);
    let (y_str, ext) = y_ext.rsplit_once('.').unwrap_or((&y_ext, "png"));
    let y: u64 = y_str.parse().unwrap_or(0);
    match gwc.get_or_render_tile(&layer, "EPSG:900913", z, x, y, ext, &auth).await {
        Ok((b, ct, hit)) => tile_response(b, ct, hit),
        Err((s, m)) => (s, m).into_response(),
    }
}

async fn wmsc_proxy(
    State(gwc): State<Arc<GwcManager>>,
    headers: HeaderMap,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    rgs_ows::wms::handle_wms(gwc.svc.clone(), None, headers, params, None).await
}

async fn rest_layers(State(gwc): State<Arc<GwcManager>>) -> impl IntoResponse {
    let names: Vec<String> = gwc.svc.catalog.read(|d| d.layers.values().filter(|l| l.gwc_enabled).map(|l| l.prefixed_name()).collect());
    Json(names)
}

async fn rest_gridsets(State(gwc): State<Arc<GwcManager>>) -> impl IntoResponse {
    Json(gwc.gridsets.list())
}

#[derive(Deserialize)]
struct SeedRequestBody {
    #[serde(default = "def_gs")]
    gridset: String,
    #[serde(default = "def_fmt")]
    format: String,
    #[serde(default)]
    zoom_start: u8,
    #[serde(default = "def_zstop")]
    zoom_stop: u8,
    #[serde(default = "def_op")]
    operation: String,
}
fn def_gs() -> String { "EPSG:900913".into() }
fn def_fmt() -> String { "image/png".into() }
fn def_zstop() -> u8 { 4 }
fn def_op() -> String { "seed".into() }

async fn rest_seed(
    State(gwc): State<Arc<GwcManager>>,
    Path(layer): Path<String>,
    headers: HeaderMap,
    Json(req): Json<SeedRequestBody>,
) -> Response {
    let auth = gwc.svc.authenticate(&headers, &BTreeMap::new());
    if !gwc.svc.security.can_access_rest(&auth, "/gwc/rest/seed", "POST") {
        return (StatusCode::FORBIDDEN, "Admin required").into_response();
    }
    let clean = layer.strip_suffix(".json").unwrap_or(&layer).to_string();
    let task = gwc.start_seed_task(clean, req.gridset, req.format, req.zoom_start, req.zoom_stop, req.operation);
    (StatusCode::ACCEPTED, Json(task)).into_response()
}

async fn rest_seed_status(State(gwc): State<Arc<GwcManager>>, Path(layer): Path<String>) -> impl IntoResponse {
    let clean = layer.strip_suffix(".json").unwrap_or(&layer);
    let tasks: Vec<SeedTask> = gwc
        .tasks
        .iter()
        .filter(|e| e.layer == clean)
        .map(|e| e.value().clone())
        .collect();
    Json(tasks)
}

async fn rest_masstruncate(
    State(gwc): State<Arc<GwcManager>>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let auth = gwc.svc.authenticate(&headers, &BTreeMap::new());
    if !gwc.svc.security.can_access_rest(&auth, "/gwc/rest/masstruncate", "POST") {
        return (StatusCode::FORBIDDEN, "Admin required").into_response();
    }
    let removed = if let Ok(v) = serde_json::from_str::<serde_json::Value>(&body) {
        if let Some(layer) = v.get("layer").and_then(|s| s.as_str()) {
            gwc.truncate_layer(layer)
        } else {
            0
        }
    } else {
        0
    };
    Json(serde_json::json!({ "truncated": removed })).into_response()
}

fn read_gwc_epochs(cache_dir: &std::path::Path) -> BTreeMap<String, String> {
    let p = cache_dir.join(".rgs_gwc_epochs.json");
    let Ok(bytes) = fs::read(p) else {
        return BTreeMap::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}
