use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use rgs_core::{parse_cql, AttributeValue, BoundingBox, CrsRegistry, Feature, LayerType, StyleFormat, StyleInfo};
use rgs_gwc::GwcManager;
use rgs_ows::{query_param, wms::render_map_bytes, AppServices};
use rgs_store::QueryOptions;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

pub fn ogcapi_router(svc: Arc<AppServices>, gwc: Arc<GwcManager>) -> Router {
    let state = Arc::new(OgcApiState { svc, gwc });
    Router::new()
        .route("/ogc", get(ogc_hub))
        .route("/ogc/features/v1", get(features_landing))
        .route("/ogc/features/v1/conformance", get(features_conformance))
        .route("/ogc/features/v1/api", get(features_openapi))
        .route("/ogc/features/v1/collections", get(features_collections))
        .route("/ogc/features/v1/collections/{id}", get(features_collection_detail))
        .route("/ogc/features/v1/collections/{id}/queryables", get(features_queryables))
        .route("/ogc/features/v1/collections/{id}/items", get(features_items).post(features_create_item))
        .route("/ogc/features/v1/collections/{id}/items/{fid}", get(features_single_item).delete(features_delete_item))
        // Tiles v1
        .route("/ogc/tiles/v1", get(tiles_landing))
        .route("/ogc/tiles/v1/conformance", get(tiles_conformance))
        .route("/ogc/tiles/v1/tileMatrixSets", get(tiles_matrix_sets))
        .route("/ogc/tiles/v1/tileMatrixSets/{id}", get(tiles_matrix_set_detail))
        .route("/ogc/tiles/v1/collections", get(tiles_collections))
        .route("/ogc/tiles/v1/collections/{id}/tiles", get(tiles_collection_tilesets))
        .route("/ogc/tiles/v1/collections/{id}/tiles/{tms}/{z}/{row}/{col}", get(tiles_get_tile))
        // Coverages v1
        .route("/ogc/coverages/v1", get(coverages_landing))
        .route("/ogc/coverages/v1/collections", get(coverages_collections))
        .route("/ogc/coverages/v1/collections/{id}", get(coverages_detail))
        .route("/ogc/coverages/v1/collections/{id}/coverage", get(coverages_get_data))
        // Maps v1
        .route("/ogc/maps/v1", get(maps_landing))
        .route("/ogc/maps/v1/collections", get(maps_collections))
        .route("/ogc/maps/v1/collections/{id}/map", get(maps_get_map))
        .route("/ogc/maps/v1/collections/{id}/styles/{style}/map", get(maps_get_styled_map))
        // Styles v1
        .route("/ogc/styles/v1", get(styles_landing))
        .route("/ogc/styles/v1/styles", get(styles_list).post(styles_create))
        .route("/ogc/styles/v1/styles/{id}", get(styles_get).put(styles_update).delete(styles_delete))
        .with_state(state)
}

struct OgcApiState {
    svc: Arc<AppServices>,
    gwc: Arc<GwcManager>,
}

fn wants_html(headers: &HeaderMap, params: &BTreeMap<String, String>) -> bool {
    if let Some(f) = query_param(params, "f") {
        return f.eq_ignore_ascii_case("html");
    }
    headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|a| a.contains("text/html") && !a.contains("application/json"))
        .unwrap_or(false)
}

fn html_page(title: &str, body: &str) -> Response {
    Html(format!(
        r#"<!DOCTYPE html><html><head><meta charset="utf-8"><title>{title} — ROWS OGC API</title>
<style>body{{font-family:system-ui,sans-serif;max-width:980px;margin:0 auto;padding:24px;background:#f8fafc;color:#1e293b}}
a{{color:#0369a1;text-decoration:none}}a:hover{{text-decoration:underline}}
.card{{background:#fff;border:1px solid #cbd5e1;border-radius:8px;padding:16px;margin:12px 0}}
table{{border-collapse:collapse;width:100%}}th,td{{text-align:left;padding:8px;border-bottom:1px solid #e2e8f0;font-size:13px}}
code,pre{{background:#f1f5f9;padding:2px 6px;border-radius:4px;font-size:12px}}</style></head>
<body><h1>{title}</h1>{body}<p style="margin-top:24px;font-size:12px;color:#64748b"><a href="../web/">← Back to Web UI</a></p></body></html>"#
    )).into_response()
}

async fn ogc_hub(State(st): State<Arc<OgcApiState>>, headers: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    let base = st.svc.base_url(&headers);
    let data = json!({
        "title": "ROWS OGC API Hub",
        "apis": [
            { "id": "features", "title": "OGC API - Features v1", "href": format!("{base}/ogc/features/v1") },
            { "id": "tiles", "title": "OGC API - Tiles v1", "href": format!("{base}/ogc/tiles/v1") },
            { "id": "coverages", "title": "OGC API - Coverages v1", "href": format!("{base}/ogc/coverages/v1") },
            { "id": "maps", "title": "OGC API - Maps v1", "href": format!("{base}/ogc/maps/v1") },
            { "id": "styles", "title": "OGC API - Styles v1", "href": format!("{base}/ogc/styles/v1") },
        ]
    });
    if wants_html(&headers, &p) {
        return html_page("OGC API Hub", &format!(
            "<div class='card'><ul>\
            <li><a href='{base}/ogc/features/v1?f=html'><strong>OGC API - Features v1</strong></a> — Vector collections, CQL filtering, GeoJSON/CSV/HTML, CRUD</li>\
            <li><a href='{base}/ogc/tiles/v1'><strong>OGC API - Tiles v1</strong></a> — Raster PNG &amp; Vector MVT tiles</li>\
            <li><a href='{base}/ogc/coverages/v1'><strong>OGC API - Coverages v1</strong></a> — Raster coverages &amp; GeoTIFF subsets</li>\
            <li><a href='{base}/ogc/maps/v1'><strong>OGC API - Maps v1</strong></a> — Rendered map images</li>\
            <li><a href='{base}/ogc/styles/v1'><strong>OGC API - Styles v1</strong></a> — SLD &amp; MBStyle management</li>\
            </ul></div>"
        ));
    }
    Json(data).into_response()
}

// --- OGC API - Features v1 ---

async fn features_landing(State(st): State<Arc<OgcApiState>>, headers: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    let base = format!("{}/ogc/features/v1", st.svc.base_url(&headers));
    let body = json!({
        "title": "ROWS OGC API - Features",
        "description": "Access vector features using OGC API - Features Part 1 (Core), Part 2 (CRS), Part 3 (Filtering), and Part 4 (CRUD).",
        "links": [
            { "href": format!("{base}"), "rel": "self", "type": "application/json", "title": "This document" },
            { "href": format!("{base}/api"), "rel": "service-desc", "type": "application/vnd.oai.openapi+json;version=3.0", "title": "OpenAPI 3.0 definition" },
            { "href": format!("{base}/conformance"), "rel": "conformance", "type": "application/json", "title": "Conformance classes" },
            { "href": format!("{base}/collections"), "rel": "data", "type": "application/json", "title": "Feature collections" },
        ]
    });
    if wants_html(&headers, &p) {
        return html_page("OGC API - Features v1", &format!(
            "<div class='card'><p>Core + CRS + CQL Filtering + CRUD.</p><ul>\
            <li><a href='{base}/collections?f=html'>Collections (HTML)</a> / <a href='{base}/collections'>JSON</a></li>\
            <li><a href='{base}/conformance'>Conformance</a></li>\
            <li><a href='{base}/api'>OpenAPI 3.0 Schema</a></li>\
            </ul></div>"
        ));
    }
    Json(body).into_response()
}

async fn features_conformance() -> impl IntoResponse {
    Json(json!({
        "conformsTo": [
            "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/core",
            "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/oas30",
            "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/html",
            "http://www.opengis.net/spec/ogcapi-features-1/1.0/conf/geojson",
            "http://www.opengis.net/spec/ogcapi-features-2/1.0/conf/crs",
            "http://www.opengis.net/spec/ogcapi-features-3/1.0/conf/filter",
            "http://www.opengis.net/spec/ogcapi-features-4/1.0/conf/create-replace-delete"
        ]
    }))
}

async fn features_openapi(State(st): State<Arc<OgcApiState>>, headers: HeaderMap) -> Response {
    let base = format!("{}/ogc/features/v1", st.svc.base_url(&headers));
    let spec = json!({
        "openapi": "3.0.3",
        "info": { "title": "ROWS OGC API - Features", "version": "1.0.0" },
        "servers": [{ "url": base }],
        "paths": {
            "/": { "get": { "summary": "Landing page" } },
            "/conformance": { "get": { "summary": "Conformance classes" } },
            "/collections": { "get": { "summary": "List collections" } },
            "/collections/{collectionId}": { "get": { "summary": "Describe collection" } },
            "/collections/{collectionId}/queryables": { "get": { "summary": "Collection queryables" } },
            "/collections/{collectionId}/items": {
                "get": { "summary": "Query features (bbox, limit, offset, filter, crs, f)" },
                "post": { "summary": "Insert feature (authenticated write)" }
            },
            "/collections/{collectionId}/items/{featureId}": {
                "get": { "summary": "Get single feature" },
                "delete": { "summary": "Delete feature (authenticated write)" }
            }
        }
    });
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/vnd.oai.openapi+json;version=3.0")],
        spec.to_string(),
    ).into_response()
}

fn collection_json(st: &OgcApiState, base: &str, l: &rgs_core::LayerInfo) -> Value {
    let bb = st.svc.layer_bbox_in_crs(l, "EPSG:4326");
    let (title, desc) = st
        .svc
        .resolve_feature_type(l)
        .map(|f| (f.title, f.abstract_text))
        .unwrap_or_else(|| (l.name.clone(), String::new()));
    let id = l.prefixed_name();
    json!({
        "id": id,
        "title": title,
        "description": desc,
        "extent": {
            "spatial": {
                "bbox": [[bb.minx, bb.miny, bb.maxx, bb.maxy]],
                "crs": "http://www.opengis.net/def/crs/OGC/1.3/CRS84"
            }
        },
        "itemType": "feature",
        "crs": [
            "http://www.opengis.net/def/crs/OGC/1.3/CRS84",
            "http://www.opengis.net/def/crs/EPSG/0/4326",
            "http://www.opengis.net/def/crs/EPSG/0/3857"
        ],
        "links": [
            { "href": format!("{base}/collections/{id}"), "rel": "self", "type": "application/json" },
            { "href": format!("{base}/collections/{id}/items"), "rel": "items", "type": "application/geo+json" },
            { "href": format!("{base}/collections/{id}/items?f=html"), "rel": "items", "type": "text/html" },
            { "href": format!("{base}/collections/{id}/queryables"), "rel": "http://www.opengis.net/def/rel/ogc/1.0/queryables", "type": "application/schema+json" },
        ]
    })
}

async fn features_collections(State(st): State<Arc<OgcApiState>>, headers: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    let auth = st.svc.authenticate(&headers, &p);
    let base = format!("{}/ogc/features/v1", st.svc.base_url(&headers));
    let layers = st.svc.catalog.read(|d| {
        d.layers
            .values()
            .filter(|l| l.enabled && l.advertised && l.layer_type == LayerType::Vector)
            .filter(|l| st.svc.security.can_access_layer(&auth, &l.workspace, &l.name, "r"))
            .cloned()
            .collect::<Vec<_>>()
    });
    if wants_html(&headers, &p) {
        let mut rows = String::new();
        for l in &layers {
            let id = l.prefixed_name();
            rows.push_str(&format!(
                "<tr><td><strong>{id}</strong></td><td><a href='{base}/collections/{id}/items?f=html&limit=20'>Browse HTML</a> | <a href='{base}/collections/{id}/items?limit=20'>GeoJSON</a> | <a href='{base}/collections/{id}/queryables'>Queryables</a></td></tr>"
            ));
        }
        return html_page("Feature Collections", &format!("<div class='card'><table><tr><th>Collection</th><th>Links</th></tr>{rows}</table></div>"));
    }
    let cols: Vec<Value> = layers.iter().map(|l| collection_json(&st, &base, l)).collect();
    Json(json!({ "collections": cols, "links": [{ "href": format!("{base}/collections"), "rel": "self", "type": "application/json" }] })).into_response()
}

async fn features_collection_detail(State(st): State<Arc<OgcApiState>>, Path(id): Path<String>, headers: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    let auth = st.svc.authenticate(&headers, &p);
    let base = format!("{}/ogc/features/v1", st.svc.base_url(&headers));
    let Some(layer) = st.svc.catalog.find_layer(&id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "code": "NotFound", "description": format!("Collection '{id}' not found") }))).into_response();
    };
    if !st.svc.security.can_access_layer(&auth, &layer.workspace, &layer.name, "r") {
        return (StatusCode::FORBIDDEN, "Forbidden").into_response();
    }
    Json(collection_json(&st, &base, &layer)).into_response()
}

async fn features_queryables(State(st): State<Arc<OgcApiState>>, Path(id): Path<String>, headers: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    let auth = st.svc.authenticate(&headers, &p);
    let Some(layer) = st.svc.catalog.find_layer(&id) else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    if !st.svc.security.can_access_layer(&auth, &layer.workspace, &layer.name, "r") {
        return (StatusCode::FORBIDDEN, "Forbidden").into_response();
    }
    let Ok(fc) = st.svc.query_vector_layer(&layer, &QueryOptions { max_features: Some(0), ..Default::default() }).await else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Failed to inspect schema").into_response();
    };
    let mut props = serde_json::Map::new();
    props.insert(fc.schema.geometry_column, json!({ "$ref": "https://geojson.org/schema/Geometry.json" }));
    for a in &fc.schema.attributes {
        props.insert(a.name.clone(), json!({ "type": a.kind.json_schema_type() }));
    }
    Json(json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": format!("{}/ogc/features/v1/collections/{id}/queryables", st.svc.base_url(&headers)),
        "type": "object",
        "title": layer.prefixed_name(),
        "properties": props,
    })).into_response()
}

async fn features_items(State(st): State<Arc<OgcApiState>>, Path(id): Path<String>, headers: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    let auth = st.svc.authenticate(&headers, &p);
    let Some(layer) = st.svc.catalog.find_layer(&id) else {
        return (StatusCode::NOT_FOUND, "Collection not found").into_response();
    };
    if !st.svc.security.can_access_layer(&auth, &layer.workspace, &layer.name, "r") {
        return (StatusCode::FORBIDDEN, "Forbidden").into_response();
    }
    let limit = query_param(&p, "limit").and_then(|s| s.parse::<usize>().ok()).unwrap_or(50).min(10000);
    let offset = query_param(&p, "offset").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    let bbox = query_param(&p, "bbox").and_then(|s| {
        let nums: Vec<f64> = s.split(',').filter_map(|n| n.trim().parse().ok()).collect();
        let bcrs = query_param(&p, "bbox-crs").map(CrsRegistry::normalize_code).unwrap_or_else(|| "EPSG:4326".into());
        if nums.len() >= 4 { Some(BoundingBox::new(nums[0], nums[1], nums[2], nums[3], bcrs)) } else { None }
    });
    let filter = query_param(&p, "filter").and_then(|s| parse_cql(s).ok());
    let target_crs = query_param(&p, "crs").map(CrsRegistry::normalize_code);
    let opts = QueryOptions { bbox, filter, max_features: Some(limit), start_index: offset, target_crs, ..Default::default() };

    let fc = match st.svc.query_vector_layer(&layer, &opts).await {
        Ok(c) => c,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };

    if query_param(&p, "f").map(|f| f.eq_ignore_ascii_case("csv")).unwrap_or(false) {
        return rgs_ows::wfs::encode_feature_collection(&fc, &layer, "csv");
    }
    if wants_html(&headers, &p) {
        let cols: Vec<String> = fc.schema.attributes.iter().take(8).map(|a| a.name.clone()).collect();
        let th: String = cols.iter().map(|c| format!("<th>{c}</th>")).collect();
        let mut rows = String::new();
        for f in &fc.features {
            let tds: String = cols.iter().map(|c| format!("<td>{}</td>", rgs_core::xml_util::xml_escape(&f.get_property(c).map(|v| v.as_string_lossy()).unwrap_or_default()))).collect();
            rows.push_str(&format!("<tr><td>{}</td>{tds}</tr>", rgs_core::xml_util::xml_escape(&f.id)));
        }
        return html_page(&format!("Items: {id}"), &format!("<div class='card'><p>Returned {} / {}</p><table><tr><th>ID</th>{th}</tr>{rows}</table></div>", fc.features.len(), fc.total_matched.unwrap_or(fc.features.len())));
    }
    let mut gj = fc.to_geojson();
    gj["timeStamp"] = json!(chrono::Utc::now().to_rfc3339());
    let base = format!("{}/ogc/features/v1/collections/{id}/items", st.svc.base_url(&headers));
    let mut links = vec![json!({ "href": format!("{base}?limit={limit}&offset={offset}"), "rel": "self", "type": "application/geo+json" })];
    if offset + fc.features.len() < fc.total_matched.unwrap_or(0) {
        links.push(json!({ "href": format!("{base}?limit={limit}&offset={}", offset + limit), "rel": "next", "type": "application/geo+json" }));
    }
    gj["links"] = json!(links);
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/geo+json; charset=utf-8")], gj.to_string()).into_response()
}

async fn features_single_item(State(st): State<Arc<OgcApiState>>, Path((id, fid)): Path<(String, String)>, headers: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    let auth = st.svc.authenticate(&headers, &p);
    let Some(layer) = st.svc.catalog.find_layer(&id) else {
        return (StatusCode::NOT_FOUND, "Collection not found").into_response();
    };
    if !st.svc.security.can_access_layer(&auth, &layer.workspace, &layer.name, "r") {
        return (StatusCode::FORBIDDEN, "Forbidden").into_response();
    }
    let opts = QueryOptions { filter: Some(rgs_core::Filter::FeatureIds(vec![fid.clone()])), max_features: Some(1), ..Default::default() };
    match st.svc.query_vector_layer(&layer, &opts).await {
        Ok(fc) if !fc.features.is_empty() => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/geo+json; charset=utf-8")],
            rgs_core::feature_to_geojson(&fc.features[0]).to_string(),
        ).into_response(),
        Ok(_) => (StatusCode::NOT_FOUND, format!("Feature '{fid}' not found")).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn features_create_item(State(st): State<Arc<OgcApiState>>, Path(id): Path<String>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    let auth = st.svc.authenticate(&headers, &BTreeMap::new());
    let Some(layer) = st.svc.catalog.find_layer(&id) else {
        return (StatusCode::NOT_FOUND, "Collection not found").into_response();
    };
    if !st.svc.security.can_access_layer(&auth, &layer.workspace, &layer.name, "w") {
        return (StatusCode::FORBIDDEN, "Write access denied").into_response();
    }
    let Some(ft) = st.svc.resolve_feature_type(&layer) else { return (StatusCode::NOT_FOUND, "FeatureType missing").into_response() };
    let Some(ds) = st.svc.catalog.read(|d| d.data_stores.get(&format!("{}:{}", ft.workspace, ft.store)).cloned()) else {
        return (StatusCode::NOT_FOUND, "DataStore missing").into_response();
    };
    let Ok(store) = st.svc.stores.get_vector_store(&ds).await else { return (StatusCode::INTERNAL_SERVER_ERROR, "Store open failed").into_response() };

    let geom: Option<geo_types::Geometry<f64>> = body
        .get("geometry")
        .and_then(|g| serde_json::from_value::<geojson::Geometry>(g.clone()).ok())
        .and_then(|g| g.try_into().ok());
    let mut props = BTreeMap::new();
    if let Some(obj) = body.get("properties").and_then(|p| p.as_object()) {
        for (k, v) in obj {
            props.insert(k.clone(), AttributeValue::from_json(v));
        }
    }
    match store.insert(&ft.native_name, vec![Feature::new("", geom, props)]).await {
        Ok(ids) => {
            let new_id = ids.first().cloned().unwrap_or_default();
            (StatusCode::CREATED, [(header::LOCATION, format!("/ogc/features/v1/collections/{id}/items/{new_id}"))], Json(json!({ "id": new_id }))).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn features_delete_item(State(st): State<Arc<OgcApiState>>, Path((id, fid)): Path<(String, String)>, headers: HeaderMap) -> Response {
    let auth = st.svc.authenticate(&headers, &BTreeMap::new());
    let Some(layer) = st.svc.catalog.find_layer(&id) else { return (StatusCode::NOT_FOUND, "Collection not found").into_response() };
    if !st.svc.security.can_access_layer(&auth, &layer.workspace, &layer.name, "w") {
        return (StatusCode::FORBIDDEN, "Write access denied").into_response();
    }
    let Some(ft) = st.svc.resolve_feature_type(&layer) else { return (StatusCode::NOT_FOUND, "Missing FeatureType").into_response() };
    let Some(ds) = st.svc.catalog.read(|d| d.data_stores.get(&format!("{}:{}", ft.workspace, ft.store)).cloned()) else {
        return (StatusCode::NOT_FOUND, "Missing DataStore").into_response();
    };
    let Ok(store) = st.svc.stores.get_vector_store(&ds).await else { return (StatusCode::INTERNAL_SERVER_ERROR, "Store error").into_response() };
    match store.delete(&ft.native_name, &rgs_core::Filter::FeatureIds(vec![fid])).await {
        Ok(0) => (StatusCode::NOT_FOUND, "Feature not found").into_response(),
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

// --- OGC API - Tiles v1 ---

async fn tiles_landing(State(st): State<Arc<OgcApiState>>, headers: HeaderMap) -> impl IntoResponse {
    let base = format!("{}/ogc/tiles/v1", st.svc.base_url(&headers));
    Json(json!({
        "title": "ROWS OGC API - Tiles",
        "links": [
            { "href": base, "rel": "self", "type": "application/json" },
            { "href": format!("{base}/conformance"), "rel": "conformance", "type": "application/json" },
            { "href": format!("{base}/tileMatrixSets"), "rel": "http://www.opengis.net/def/rel/ogc/1.0/tiling-schemes", "type": "application/json" },
            { "href": format!("{base}/collections"), "rel": "data", "type": "application/json" },
        ]
    }))
}

async fn tiles_conformance() -> impl IntoResponse {
    Json(json!({ "conformsTo": [
        "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/core",
        "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/tileset",
        "http://www.opengis.net/spec/ogcapi-tiles-1/1.0/conf/tilesets-list",
    ]}))
}

async fn tiles_matrix_sets(State(st): State<Arc<OgcApiState>>) -> impl IntoResponse {
    Json(json!({ "tileMatrixSets": st.gwc.gridsets.list() }))
}

async fn tiles_matrix_set_detail(State(st): State<Arc<OgcApiState>>, Path(id): Path<String>) -> Response {
    match st.gwc.gridsets.get(&id) {
        Some(gs) => Json(gs).into_response(),
        None => (StatusCode::NOT_FOUND, "TileMatrixSet not found").into_response(),
    }
}

async fn tiles_collections(State(st): State<Arc<OgcApiState>>, headers: HeaderMap) -> impl IntoResponse {
    let base = format!("{}/ogc/tiles/v1", st.svc.base_url(&headers));
    let cols: Vec<Value> = st.svc.catalog.read(|d| {
        d.layers.values().filter(|l| l.enabled && l.gwc_enabled).map(|l| json!({
            "id": l.prefixed_name(),
            "title": l.name,
            "links": [
                { "href": format!("{base}/collections/{}/tiles", l.prefixed_name()), "rel": "http://www.opengis.net/def/rel/ogc/1.0/tilesets-map" },
                { "href": format!("{base}/collections/{}/tiles/WebMercatorQuad/{{tileMatrix}}/{{tileRow}}/{{tileCol}}?f=png", l.prefixed_name()), "rel": "item", "type": "image/png" },
                { "href": format!("{base}/collections/{}/tiles/WebMercatorQuad/{{tileMatrix}}/{{tileRow}}/{{tileCol}}?f=pbf", l.prefixed_name()), "rel": "item", "type": "application/vnd.mapbox-vector-tile" },
            ]
        })).collect()
    });
    Json(json!({ "collections": cols }))
}

async fn tiles_collection_tilesets(State(st): State<Arc<OgcApiState>>, Path(id): Path<String>, headers: HeaderMap) -> impl IntoResponse {
    let base = format!("{}/ogc/tiles/v1", st.svc.base_url(&headers));
    Json(json!({
        "tilesets": [
            { "title": format!("{id} PNG WebMercatorQuad"), "tileMatrixSetId": "WebMercatorQuad", "dataType": "map", "links": [{ "href": format!("{base}/collections/{id}/tiles/WebMercatorQuad/{{z}}/{{y}}/{{x}}?f=png"), "rel": "item", "type": "image/png" }] },
            { "title": format!("{id} MVT WebMercatorQuad"), "tileMatrixSetId": "WebMercatorQuad", "dataType": "vector", "links": [{ "href": format!("{base}/collections/{id}/tiles/WebMercatorQuad/{{z}}/{{y}}/{{x}}?f=pbf"), "rel": "item", "type": "application/vnd.mapbox-vector-tile" }] },
        ]
    }))
}

async fn tiles_get_tile(
    State(st): State<Arc<OgcApiState>>,
    Path((id, tms, z, row, col)): Path<(String, String, u8, u64, u64)>,
    headers: HeaderMap,
    Query(p): Query<BTreeMap<String, String>>,
) -> Response {
    let auth = st.svc.authenticate(&headers, &p);
    let ext = query_param(&p, "f").unwrap_or("png");
    match st.gwc.get_or_render_tile(&id, &tms, z, col, row, ext, &auth).await {
        Ok((bytes, ct, _)) => (StatusCode::OK, [(header::CONTENT_TYPE, ct)], bytes).into_response(),
        Err((s, m)) => (s, m).into_response(),
    }
}

// --- OGC API - Coverages v1 ---

async fn coverages_landing(State(st): State<Arc<OgcApiState>>, headers: HeaderMap) -> impl IntoResponse {
    let base = format!("{}/ogc/coverages/v1", st.svc.base_url(&headers));
    Json(json!({
        "title": "ROWS OGC API - Coverages",
        "links": [
            { "href": base, "rel": "self" },
            { "href": format!("{base}/collections"), "rel": "data" },
        ]
    }))
}

async fn coverages_collections(State(st): State<Arc<OgcApiState>>, headers: HeaderMap) -> impl IntoResponse {
    let base = format!("{}/ogc/coverages/v1", st.svc.base_url(&headers));
    let cols: Vec<Value> = st.svc.catalog.read(|d| {
        d.layers.values().filter(|l| l.enabled && l.layer_type == LayerType::Raster).map(|l| {
            let bb = st.svc.layer_bbox_in_crs(l, "EPSG:4326");
            json!({
                "id": l.prefixed_name(),
                "title": l.name,
                "extent": { "spatial": { "bbox": [[bb.minx, bb.miny, bb.maxx, bb.maxy]] } },
                "links": [{ "href": format!("{base}/collections/{}/coverage", l.prefixed_name()), "rel": "http://www.opengis.net/def/rel/ogc/1.0/coverage" }]
            })
        }).collect()
    });
    Json(json!({ "collections": cols }))
}

async fn coverages_detail(State(st): State<Arc<OgcApiState>>, Path(id): Path<String>) -> Response {
    let Some(layer) = st.svc.catalog.find_layer(&id) else { return (StatusCode::NOT_FOUND, "Coverage not found").into_response() };
    let bb = st.svc.layer_bbox_in_crs(&layer, "EPSG:4326");
    Json(json!({ "id": layer.prefixed_name(), "title": layer.name, "extent": { "spatial": { "bbox": [[bb.minx, bb.miny, bb.maxx, bb.maxy]] } } })).into_response()
}

async fn coverages_get_data(State(st): State<Arc<OgcApiState>>, Path(id): Path<String>, headers: HeaderMap, Query(mut p): Query<BTreeMap<String, String>>) -> Response {
    p.insert("service".into(), "WCS".into());
    p.insert("request".into(), "GetCoverage".into());
    p.insert("version".into(), "2.0.1".into());
    p.insert("coverageId".into(), id);
    rgs_ows::wcs::handle_wcs(st.svc.clone(), None, headers, p, None).await
}

// --- OGC API - Maps v1 ---

async fn maps_landing(State(st): State<Arc<OgcApiState>>, headers: HeaderMap) -> impl IntoResponse {
    let base = format!("{}/ogc/maps/v1", st.svc.base_url(&headers));
    Json(json!({
        "title": "ROWS OGC API - Maps",
        "links": [
            { "href": base, "rel": "self" },
            { "href": format!("{base}/collections"), "rel": "data" },
        ]
    }))
}

async fn maps_collections(State(st): State<Arc<OgcApiState>>, headers: HeaderMap) -> impl IntoResponse {
    let base = format!("{}/ogc/maps/v1", st.svc.base_url(&headers));
    let cols: Vec<Value> = st.svc.catalog.read(|d| {
        d.layers.values().filter(|l| l.enabled).map(|l| json!({
            "id": l.prefixed_name(),
            "title": l.name,
            "links": [{ "href": format!("{base}/collections/{}/map?width=512&height=512&f=png", l.prefixed_name()), "rel": "http://www.opengis.net/def/rel/ogc/1.0/map", "type": "image/png" }]
        })).collect()
    });
    Json(json!({ "collections": cols }))
}

async fn maps_get_map(State(st): State<Arc<OgcApiState>>, Path(id): Path<String>, headers: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    render_ogcapi_map(&st, &id, None, &headers, &p).await
}

async fn maps_get_styled_map(State(st): State<Arc<OgcApiState>>, Path((id, style)): Path<(String, String)>, headers: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    render_ogcapi_map(&st, &id, Some(style), &headers, &p).await
}

async fn render_ogcapi_map(st: &OgcApiState, id: &str, style: Option<String>, headers: &HeaderMap, p: &BTreeMap<String, String>) -> Response {
    let auth = st.svc.authenticate(headers, p);
    let Some(layer) = st.svc.catalog.find_layer(id) else { return (StatusCode::NOT_FOUND, "Collection not found").into_response() };
    let crs = query_param(p, "crs").map(CrsRegistry::normalize_code).unwrap_or_else(|| "EPSG:4326".into());
    let bbox = query_param(p, "bbox").and_then(|s| {
        let nums: Vec<f64> = s.split(',').filter_map(|v| v.trim().parse().ok()).collect();
        if nums.len() >= 4 { Some(BoundingBox::new(nums[0], nums[1], nums[2], nums[3], &crs)) } else { None }
    }).unwrap_or_else(|| st.svc.layer_bbox_in_crs(&layer, &crs));
    let w: u32 = query_param(p, "width").and_then(|s| s.parse().ok()).unwrap_or(512).clamp(1, 2048);
    let h: u32 = query_param(p, "height").and_then(|s| s.parse().ok()).unwrap_or(512).clamp(1, 2048);
    let f = query_param(p, "f").unwrap_or("image/png");
    let styles = style.map(|s| vec![s]).unwrap_or_default();
    match render_map_bytes(&st.svc, None, &[layer.prefixed_name()], &styles, &bbox, w, h, f, true, None, None, None, &auth).await {
        Ok((b, ct)) => (StatusCode::OK, [(header::CONTENT_TYPE, ct)], b).into_response(),
        Err((s, m)) => (s, m).into_response(),
    }
}

// --- OGC API - Styles v1 ---

async fn styles_landing(State(st): State<Arc<OgcApiState>>, headers: HeaderMap) -> impl IntoResponse {
    let base = format!("{}/ogc/styles/v1", st.svc.base_url(&headers));
    Json(json!({ "title": "ROWS OGC API - Styles", "links": [{ "href": format!("{base}/styles"), "rel": "styles" }] }))
}

async fn styles_list(State(st): State<Arc<OgcApiState>>, headers: HeaderMap) -> impl IntoResponse {
    let base = format!("{}/ogc/styles/v1", st.svc.base_url(&headers));
    let styles: Vec<Value> = st.svc.catalog.read(|d| {
        d.styles.values().map(|s| json!({
            "id": s.prefixed_name(),
            "title": s.name,
            "format": s.format.as_str(),
            "links": [{ "href": format!("{base}/styles/{}", s.prefixed_name()), "rel": "stylesheet" }]
        })).collect()
    });
    Json(json!({ "styles": styles }))
}

async fn styles_get(State(st): State<Arc<OgcApiState>>, Path(id): Path<String>) -> Response {
    match st.svc.catalog.read_style_content(&id) {
        Ok((info, content)) => {
            let ct = match info.format {
                StyleFormat::Sld => "application/vnd.ogc.sld+xml",
                StyleFormat::MbStyle => "application/vnd.mapbox.style+json",
                StyleFormat::Css => "application/vnd.geoserver.geocss+css",
            };
            (StatusCode::OK, [(header::CONTENT_TYPE, ct)], content).into_response()
        }
        Err(_) => (StatusCode::NOT_FOUND, "Style not found").into_response(),
    }
}

async fn styles_create(State(st): State<Arc<OgcApiState>>, headers: HeaderMap, body: String) -> Response {
    let auth = st.svc.authenticate(&headers, &BTreeMap::new());
    if !auth.is_admin() {
        return (StatusCode::FORBIDDEN, "Admin required").into_response();
    }
    let name = format!("style_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let format = if body.trim_start().starts_with('{') { StyleFormat::MbStyle } else { StyleFormat::Sld };
    if let Err(e) = rgs_style::validate_style(&body, format) {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    let info = StyleInfo { id: rgs_core::new_id("StyleInfoImpl"), name: name.clone(), workspace: None, filename: format!("{name}.{}", format.extension()), format, language_version: "1.0.0".into(), legend_url: None };
    let _ = st.svc.catalog.upsert_style(info, &body);
    (StatusCode::CREATED, Json(json!({ "id": name }))).into_response()
}

async fn styles_update(State(st): State<Arc<OgcApiState>>, Path(id): Path<String>, headers: HeaderMap, body: String) -> Response {
    let auth = st.svc.authenticate(&headers, &BTreeMap::new());
    if !auth.is_admin() {
        return (StatusCode::FORBIDDEN, "Admin required").into_response();
    }
    let Some(info) = st.svc.catalog.find_style(&id) else { return (StatusCode::NOT_FOUND, "Style not found").into_response() };
    if let Err(e) = rgs_style::validate_style(&body, info.format) {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }
    let _ = st.svc.catalog.upsert_style(info, &body);
    StatusCode::NO_CONTENT.into_response()
}

async fn styles_delete(State(st): State<Arc<OgcApiState>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    let auth = st.svc.authenticate(&headers, &BTreeMap::new());
    if !auth.is_admin() {
        return (StatusCode::FORBIDDEN, "Admin required").into_response();
    }
    match st.svc.catalog.delete_style(&id) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (StatusCode::NOT_FOUND, e.to_string()).into_response(),
    }
}

#[allow(dead_code)]
fn _keep_verbs() {
    let _ = (post(styles_create), put(styles_update), delete(styles_delete));
}
