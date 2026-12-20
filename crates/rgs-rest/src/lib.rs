use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use rgs_core::{
    new_id, BoundingBox, CoverageInfo, CoverageStoreInfo, DataStoreInfo, FeatureTypeInfo,
    LayerGroupEntry, LayerGroupInfo, LayerGroupMode, LayerInfo, LayerType, ProjectionPolicy,
    StyleFormat, StyleInfo, WorkspaceInfo,
};
use rgs_gwc::GwcManager;
use rgs_ows::{query_param, AppServices};
use rgs_security::{LayerRule, RestRule, ServiceRule};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::sync::Arc;
use sysinfo::System;

pub fn rest_router(svc: Arc<AppServices>, gwc: Arc<GwcManager>) -> Router {
    let st = Arc::new(RestState { svc, gwc });
    Router::new()
        .route("/rest/about/version", get(about_version))
        .route("/rest/about/version.json", get(about_version))
        .route("/rest/about/status", get(about_status))
        .route("/rest/about/system-status", get(about_system_status))
        .route("/rest/reload", post(reload_catalog))
        .route("/rest/reset", post(reload_catalog))
        .route("/rest/settings", get(get_settings).put(put_settings))
        .route("/rest/services/{service}/settings", get(get_service_settings).put(put_service_settings))
        // Workspaces
        .route("/rest/workspaces", get(list_workspaces).post(create_workspace))
        .route("/rest/workspaces.json", get(list_workspaces).post(create_workspace))
        .route("/rest/workspaces/{ws}", get(get_workspace).delete(delete_workspace))
        // Namespaces
        .route("/rest/namespaces", get(list_namespaces))
        // DataStores
        .route("/rest/workspaces/{ws}/datastores", get(list_datastores).post(create_datastore))
        .route("/rest/workspaces/{ws}/datastores/{ds}", get(get_datastore).delete(delete_datastore))
        .route("/rest/workspaces/{ws}/datastores/{ds}/featuretypes", get(list_featuretypes).post(create_featuretype))
        .route("/rest/workspaces/{ws}/datastores/{ds}/file.{ext}", put(upload_datastore_file))
        // CoverageStores
        .route("/rest/workspaces/{ws}/coveragestores", get(list_coveragestores).post(create_coveragestore))
        .route("/rest/workspaces/{ws}/coveragestores/{cs}/file.{ext}", put(upload_coveragestore_file))
        // Layers
        .route("/rest/layers", get(list_layers))
        .route("/rest/layers.json", get(list_layers))
        .route("/rest/layers/{layer}", get(get_layer).put(update_layer).delete(delete_layer))
        // LayerGroups
        .route("/rest/layergroups", get(list_layergroups).post(create_layergroup))
        .route("/rest/layergroups/{lg}", get(get_layergroup).delete(delete_layergroup))
        // Styles
        .route("/rest/styles", get(list_styles).post(create_style))
        .route("/rest/styles.json", get(list_styles).post(create_style))
        .route("/rest/styles/{style}", get(get_style).put(update_style).delete(delete_style))
        // Security REST
        .route("/rest/security/usergroup/users", get(sec_list_users).post(sec_create_user))
        .route("/rest/security/usergroup/user/{username}", delete(sec_delete_user))
        .route("/rest/security/roles", get(sec_list_roles).post(sec_create_role))
        .route("/rest/security/acl/layers", get(sec_get_layers_acl).put(sec_put_layers_acl))
        .route("/rest/security/acl/services", get(sec_get_services_acl).put(sec_put_services_acl))
        .route("/rest/security/acl/rest", get(sec_get_rest_acl).put(sec_put_rest_acl))
        // Data dir resource API
        .route("/rest/resource/{*path}", get(resource_get).put(resource_put).delete(resource_delete))
        .with_state(st)
}

struct RestState {
    svc: Arc<AppServices>,
    gwc: Arc<GwcManager>,
}

fn strip_ext(s: &str) -> &str {
    s.strip_suffix(".json")
        .or_else(|| s.strip_suffix(".xml"))
        .or_else(|| s.strip_suffix(".sld"))
        .unwrap_or(s)
}

fn require_rest_auth(st: &RestState, headers: &HeaderMap, path: &str, method: &str) -> Result<rgs_security::AuthContext, Response> {
    let auth = st.svc.authenticate(headers, &BTreeMap::new());
    if !st.svc.security.can_access_rest(&auth, path, method) {
        if !auth.authenticated {
            return Err((
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, "Basic realm=\"ROWS\"")],
                "Authentication required",
            ).into_response());
        }
        return Err((StatusCode::FORBIDDEN, "Forbidden").into_response());
    }
    Ok(auth)
}

async fn about_version(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/about/version", "GET") { return r; }
    Json(json!({
        "about": {
            "resource": [
                { "@name": "ROWS (Rust OGC Web Service)", "Version": env!("CARGO_PKG_VERSION"), "Build-Timestamp": "2026-12-19", "Engine": "Rust/Axum/GeoRust" },
                { "@name": "GDAL", "Version": rgs_store::gdal_fallback::gdal_version().unwrap_or_else(|| "unavailable".into()) },
            ]
        }
    })).into_response()
}

async fn about_status(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/about/status", "GET") { return r; }
    let (hits, misses, files, bytes) = st.gwc.cache_stats();
    let (ws, ds, cs, l, lg, s) = st.svc.catalog.read(|d| (d.workspaces.len(), d.data_stores.len(), d.coverage_stores.len(), d.layers.len(), d.layer_groups.len(), d.styles.len()));
    Json(json!({
        "status": {
            "workspaces": ws,
            "dataStores": ds,
            "coverageStores": cs,
            "layers": l,
            "layerGroups": lg,
            "styles": s,
            "gwc": { "hits": hits, "misses": misses, "cachedTiles": files, "cachedBytes": bytes },
            "requests": st.svc.stats.snapshot(),
            "activeSessions": st.svc.security.sessions.active_count(),
        }
    })).into_response()
}

async fn about_system_status(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/about/system-status", "GET") { return r; }
    let mut sys = System::new();
    sys.refresh_memory();
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    Json(json!({
        "metrics": [
            { "name": "MEMORY_TOTAL_BYTES", "value": sys.total_memory() },
            { "name": "MEMORY_USED_BYTES", "value": sys.used_memory() },
            { "name": "CPU_COUNT", "value": cpus },
            { "name": "UPTIME_SECONDS", "value": st.svc.stats.uptime_seconds() },
        ]
    })).into_response()
}

async fn reload_catalog(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/reload", "POST") { return r; }
    st.svc.stores.clear_cache();
    if let Err(e) = st.svc.catalog.reload() {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    let _ = st.svc.security.reload();
    st.svc.audit.record("rest", "System", "Reloaded", "Catalog", "Reloaded via REST /reload");
    (StatusCode::OK, "Reloaded").into_response()
}

async fn get_settings(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/settings", "GET") { return r; }
    let g = st.svc.catalog.read(|d| d.global.clone());
    Json(json!({ "global": g })).into_response()
}

async fn put_settings(State(st): State<Arc<RestState>>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/settings", "PUT") { return r; }
    let mut g = st.svc.catalog.read(|d| d.global.clone());
    if let Some(proxy) = body.pointer("/global/proxy_base_url").and_then(|v| v.as_str()) {
        g.proxy_base_url = if proxy.is_empty() { None } else { Some(proxy.to_string()) };
    }
    if let Some(nd) = body.pointer("/global/num_decimals").and_then(|v| v.as_u64()) {
        g.num_decimals = nd as u32;
    }
    let _ = st.svc.catalog.save_global(&g);
    StatusCode::OK.into_response()
}

async fn get_service_settings(State(st): State<Arc<RestState>>, Path(service): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/services", "GET") { return r; }
    let s = strip_ext(&service).to_lowercase();
    let info = st.svc.catalog.read(|d| match s.as_str() {
        "wms" => Some(d.services.wms.clone()),
        "wfs" => Some(d.services.wfs.clone()),
        "wcs" => Some(d.services.wcs.clone()),
        "wmts" => Some(d.services.wmts.clone()),
        "csw" => Some(d.services.csw.clone()),
        "wps" => Some(d.services.wps.clone()),
        "ogcapi" => Some(d.services.ogcapi.clone()),
        _ => None,
    });
    match info {
        Some(i) => Json(json!({ s: i })).into_response(),
        None => (StatusCode::NOT_FOUND, "Unknown service").into_response(),
    }
}

async fn put_service_settings(State(st): State<Arc<RestState>>, Path(service): Path<String>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/services", "PUT") { return r; }
    let s = strip_ext(&service).to_lowercase();
    let mut info = match st.svc.catalog.read(|d| match s.as_str() {
        "wms" => Some(d.services.wms.clone()),
        "wfs" => Some(d.services.wfs.clone()),
        "wcs" => Some(d.services.wcs.clone()),
        "wmts" => Some(d.services.wmts.clone()),
        "csw" => Some(d.services.csw.clone()),
        "wps" => Some(d.services.wps.clone()),
        "ogcapi" => Some(d.services.ogcapi.clone()),
        _ => None,
    }) {
        Some(i) => i,
        None => return (StatusCode::NOT_FOUND, "Unknown service").into_response(),
    };
    let root = body.get(&s).unwrap_or(&body);
    if let Some(en) = root.get("enabled").and_then(|v| v.as_bool()) { info.enabled = en; }
    if let Some(t) = root.get("title").and_then(|v| v.as_str()) { info.title = t.to_string(); }
    if let Some(a) = root.get("abstract_text").or_else(|| root.get("abstrct")).and_then(|v| v.as_str()) { info.abstract_text = a.to_string(); }
    let _ = st.svc.catalog.save_service(&info);
    StatusCode::OK.into_response()
}

// --- Workspaces & Namespaces ---

async fn list_workspaces(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "GET") { return r; }
    let pfx = st.svc.effective_prefix(&headers);
    let list: Vec<Value> = st.svc.catalog.read(|d| {
        d.workspaces.values().map(|w| json!({ "name": w.name, "isolated": w.isolated, "href": format!("{pfx}/rest/workspaces/{}.json", w.name) })).collect()
    });
    Json(json!({ "workspaces": { "workspace": list } })).into_response()
}

async fn get_workspace(State(st): State<Arc<RestState>>, Path(ws): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "GET") { return r; }
    let name = strip_ext(&ws);
    match st.svc.catalog.read(|d| d.workspaces.get(name).cloned()) {
        Some(w) => Json(json!({ "workspace": w })).into_response(),
        None => (StatusCode::NOT_FOUND, "Workspace not found").into_response(),
    }
}

async fn create_workspace(State(st): State<Arc<RestState>>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "POST") { return r; }
    let name = body.pointer("/workspace/name").or_else(|| body.get("name")).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    if name.is_empty() { return (StatusCode::BAD_REQUEST, "Workspace name required").into_response(); }
    let isolated = body.pointer("/workspace/isolated").and_then(|v| v.as_bool()).unwrap_or(false);
    let uri = body.pointer("/workspace/uri").and_then(|v| v.as_str()).map(|s| s.to_string());
    let ws = WorkspaceInfo { id: new_id("WorkspaceInfoImpl"), name: name.clone(), isolated, is_default: false, date_created: Some(chrono::Utc::now().to_rfc3339()), date_modified: None };
    match st.svc.catalog.upsert_workspace(ws, uri) {
        Ok(_) => {
            st.svc.audit.record("rest", "Workspace", "Created", &name, "Created via REST API");
            (StatusCode::CREATED, name).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn delete_workspace(State(st): State<Arc<RestState>>, Path(ws): Path<String>, Query(p): Query<BTreeMap<String, String>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "DELETE") { return r; }
    let recurse = query_param(&p, "recurse").map(|v| v == "true").unwrap_or(false);
    match st.svc.catalog.delete_workspace(strip_ext(&ws), recurse) {
        Ok(_) => StatusCode::OK.into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn list_namespaces(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/namespaces", "GET") { return r; }
    let list: Vec<Value> = st.svc.catalog.read(|d| d.namespaces.values().map(|n| json!({ "name": n.prefix, "uri": n.uri })).collect());
    Json(json!({ "namespaces": { "namespace": list } })).into_response()
}

// --- DataStores & FeatureTypes ---

async fn list_datastores(State(st): State<Arc<RestState>>, Path(ws): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "GET") { return r; }
    let list: Vec<Value> = st.svc.catalog.read(|d| {
        d.data_stores.values().filter(|s| s.workspace == ws).map(|s| json!({ "name": s.name, "type": s.store_type, "enabled": s.enabled })).collect()
    });
    Json(json!({ "dataStores": { "dataStore": list } })).into_response()
}

async fn get_datastore(State(st): State<Arc<RestState>>, Path((ws, ds)): Path<(String, String)>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "GET") { return r; }
    let key = format!("{ws}:{}", strip_ext(&ds));
    match st.svc.catalog.read(|d| d.data_stores.get(&key).cloned()) {
        Some(s) => Json(json!({ "dataStore": s })).into_response(),
        None => (StatusCode::NOT_FOUND, "DataStore not found").into_response(),
    }
}

async fn create_datastore(State(st): State<Arc<RestState>>, Path(ws): Path<String>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "POST") { return r; }
    let root = body.get("dataStore").unwrap_or(&body);
    let name = root.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let store_type = root.get("type").and_then(|v| v.as_str()).unwrap_or("PostGIS").to_string();
    let mut params = BTreeMap::new();
    if let Some(obj) = root.get("connectionParameters").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            params.insert(k.clone(), v.as_str().map(|s| s.to_string()).unwrap_or_else(|| v.to_string()));
        }
    }
    let ds = DataStoreInfo { id: new_id("DataStoreInfoImpl"), name: name.clone(), workspace: ws.clone(), description: String::new(), store_type, enabled: true, connection_parameters: params, metadata: BTreeMap::new() };
    match st.svc.catalog.upsert_datastore(ds) {
        Ok(_) => {
            st.svc.audit.record("rest", "Store", "Created", format!("{ws}:{name}"), "Created DataStore via REST");
            (StatusCode::CREATED, name).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn delete_datastore(State(st): State<Arc<RestState>>, Path((ws, ds)): Path<(String, String)>, Query(p): Query<BTreeMap<String, String>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "DELETE") { return r; }
    let recurse = query_param(&p, "recurse").map(|v| v == "true").unwrap_or(false);
    let name = strip_ext(&ds);
    st.svc.stores.invalidate(&format!("{ws}:{name}"));
    match st.svc.catalog.delete_datastore(&ws, name, recurse) {
        Ok(_) => StatusCode::OK.into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn list_featuretypes(State(st): State<Arc<RestState>>, Path((ws, ds)): Path<(String, String)>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "GET") { return r; }
    let list: Vec<Value> = st.svc.catalog.read(|d| {
        d.feature_types.values().filter(|f| f.workspace == ws && f.store == ds).map(|f| json!({ "name": f.name, "title": f.title, "srs": f.srs })).collect()
    });
    Json(json!({ "featureTypes": { "featureType": list } })).into_response()
}

async fn create_featuretype(State(st): State<Arc<RestState>>, Path((ws, ds)): Path<(String, String)>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "POST") { return r; }
    let root = body.get("featureType").unwrap_or(&body);
    let name = root.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    let native = root.get("nativeName").and_then(|v| v.as_str()).unwrap_or(&name).to_string();
    let title = root.get("title").and_then(|v| v.as_str()).unwrap_or(&name).to_string();
    let Some(ds_info) = st.svc.catalog.read(|d| d.data_stores.get(&format!("{ws}:{ds}")).cloned()) else {
        return (StatusCode::NOT_FOUND, "DataStore not found").into_response();
    };
    let (bbox, srs, geom_type) = match st.svc.stores.get_vector_store(&ds_info).await {
        Ok(store) => {
            let bb = store.bounds(&native).await.unwrap_or_default();
            let gtype = store.describe(&native).await.map(|s| s.geometry_type).unwrap_or_else(|_| "Polygon".into());
            (bb.clone(), bb.crs, gtype)
        }
        Err(_) => (BoundingBox::default(), "EPSG:4326".into(), "Polygon".into()),
    };
    let ll = st.svc.crs.transform_bbox(&bbox, "EPSG:4326").unwrap_or_else(|_| bbox.clone());
    let ft_id = new_id("FeatureTypeInfoImpl");
    let default_style = if geom_type.to_lowercase().contains("point") { "point" } else if geom_type.to_lowercase().contains("line") { "line" } else { "polygon" };
    let ft = FeatureTypeInfo { id: ft_id.clone(), name: name.clone(), native_name: native, workspace: ws.clone(), store: ds, namespace_id: None, title, abstract_text: String::new(), keywords: vec![], native_crs: None, srs, native_bbox: bbox, lat_lon_bbox: ll, projection_policy: ProjectionPolicy::ForceDeclared, enabled: true, advertised: true, max_features: 0, num_decimals: 0, cql_filter: None, attributes: vec![], metadata: BTreeMap::new(), sql_view: None };
    let layer = LayerInfo { id: new_id("LayerInfoImpl"), name: name.clone(), workspace: ws.clone(), layer_type: LayerType::Vector, resource_id: ft_id, resource_name: name.clone(), default_style: default_style.into(), styles: vec![], enabled: true, advertised: true, queryable: true, path: "/".into(), attribution_title: None, attribution_href: None, gwc_enabled: true, gwc_gridsets: vec!["EPSG:4326".into(), "EPSG:900913".into()], gwc_formats: vec!["image/png".into(), "application/vnd.mapbox-vector-tile".into()], metadata: BTreeMap::new() };
    match st.svc.catalog.upsert_featuretype_and_layer(ft, layer) {
        Ok(_) => {
            st.svc.audit.record("rest", "Layer", "Created", format!("{ws}:{name}"), "Published FeatureType via REST");
            (StatusCode::CREATED, name).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn upload_datastore_file(State(st): State<Arc<RestState>>, Path((ws, ds, ext)): Path<(String, String, String)>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "PUT") { return r; }
    let upload_dir = st.svc.catalog.data_dir.join("data/uploads").join(&ws).join(&ds);
    let _ = std::fs::create_dir_all(&upload_dir);
    let ext_l = ext.to_lowercase();
    let target_path = if ext_l == "zip" {
        let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(body.as_ref())) else {
            return (StatusCode::BAD_REQUEST, "Invalid ZIP archive").into_response();
        };
        let mut shp_file = None;
        for i in 0..archive.len() {
            let Ok(mut f) = archive.by_index(i) else { continue };
            let fname = match f.enclosed_name() { Some(p) => p.to_path_buf(), None => continue };
            let out_p = upload_dir.join(fname.file_name().unwrap_or_default());
            let mut buf = Vec::new();
            let _ = f.read_to_end(&mut buf);
            let _ = std::fs::write(&out_p, &buf);
            if out_p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("shp")).unwrap_or(false) {
                shp_file = Some(out_p);
            }
        }
        shp_file.unwrap_or(upload_dir)
    } else {
        let out_p = upload_dir.join(format!("{ds}.{ext_l}"));
        let _ = std::fs::write(&out_p, &body);
        out_p
    };
    let mut params = BTreeMap::new();
    params.insert("url".into(), target_path.to_string_lossy().to_string());
    let store_type = match ext_l.as_str() {
        "geojson" | "json" => "GeoJSON",
        "gpkg" => "GeoPackage",
        "shp" | "zip" => "Shapefile",
        _ => "GDAL/OGR",
    };
    let ds_info = DataStoreInfo { id: new_id("DataStoreInfoImpl"), name: ds.clone(), workspace: ws.clone(), description: "Uploaded dataset".into(), store_type: store_type.into(), enabled: true, connection_parameters: params, metadata: BTreeMap::new() };
    let _ = st.svc.catalog.upsert_datastore(ds_info.clone());
    st.svc.stores.invalidate(&format!("{ws}:{ds}"));
    if let Ok(store) = st.svc.stores.get_vector_store(&ds_info).await {
        for lname in store.list_layers().await.unwrap_or_default() {
            let bb = store.bounds(&lname).await.unwrap_or_default();
            let ll = st.svc.crs.transform_bbox(&bb, "EPSG:4326").unwrap_or_else(|_| bb.clone());
            let ft_id = new_id("FeatureTypeInfoImpl");
            let ft = FeatureTypeInfo { id: ft_id.clone(), name: lname.clone(), native_name: lname.clone(), workspace: ws.clone(), store: ds.clone(), namespace_id: None, title: lname.clone(), abstract_text: String::new(), keywords: vec![], native_crs: None, srs: bb.crs.clone(), native_bbox: bb, lat_lon_bbox: ll, projection_policy: ProjectionPolicy::ForceDeclared, enabled: true, advertised: true, max_features: 0, num_decimals: 0, cql_filter: None, attributes: vec![], metadata: BTreeMap::new(), sql_view: None };
            let layer = LayerInfo { id: new_id("LayerInfoImpl"), name: lname.clone(), workspace: ws.clone(), layer_type: LayerType::Vector, resource_id: ft_id, resource_name: lname, default_style: "polygon".into(), styles: vec![], enabled: true, advertised: true, queryable: true, path: "/".into(), attribution_title: None, attribution_href: None, gwc_enabled: true, gwc_gridsets: vec!["EPSG:4326".into(), "EPSG:900913".into()], gwc_formats: vec!["image/png".into(), "application/vnd.mapbox-vector-tile".into()], metadata: BTreeMap::new() };
            let _ = st.svc.catalog.upsert_featuretype_and_layer(ft, layer);
        }
    }
    st.svc.audit.record("rest", "Store", "Uploaded", format!("{ws}:{ds}"), format!("Uploaded {store_type} file"));
    (StatusCode::CREATED, "Uploaded and published").into_response()
}

// --- CoverageStores ---

async fn list_coveragestores(State(st): State<Arc<RestState>>, Path(ws): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "GET") { return r; }
    let list: Vec<Value> = st.svc.catalog.read(|d| {
        d.coverage_stores.values().filter(|s| s.workspace == ws).map(|s| json!({ "name": s.name, "type": s.store_type, "url": s.url })).collect()
    });
    Json(json!({ "coverageStores": { "coverageStore": list } })).into_response()
}

async fn create_coveragestore(State(st): State<Arc<RestState>>, Path(ws): Path<String>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "POST") { return r; }
    let root = body.get("coverageStore").unwrap_or(&body);
    let name = root.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let url = root.get("url").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let cs = CoverageStoreInfo { id: new_id("CoverageStoreInfoImpl"), name: name.clone(), workspace: ws, description: String::new(), store_type: root.get("type").and_then(|v| v.as_str()).unwrap_or("GeoTIFF").into(), enabled: true, url, metadata: BTreeMap::new() };
    let _ = st.svc.catalog.upsert_coveragestore(cs);
    (StatusCode::CREATED, name).into_response()
}

async fn upload_coveragestore_file(State(st): State<Arc<RestState>>, Path((ws, cs, ext)): Path<(String, String, String)>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/workspaces", "PUT") { return r; }
    let dir = st.svc.catalog.data_dir.join("coverages/uploads").join(&ws);
    let _ = std::fs::create_dir_all(&dir);
    let target = dir.join(format!("{cs}.{ext}"));
    let _ = std::fs::write(&target, &body);
    let cs_info = CoverageStoreInfo { id: new_id("CoverageStoreInfoImpl"), name: cs.clone(), workspace: ws.clone(), description: "Uploaded GeoTIFF".into(), store_type: "GeoTIFF".into(), enabled: true, url: target.to_string_lossy().to_string(), metadata: BTreeMap::new() };
    let _ = st.svc.catalog.upsert_coveragestore(cs_info.clone());
    st.svc.stores.invalidate(&format!("{ws}:{cs}"));
    if let Ok(store) = st.svc.stores.get_raster_store(&cs_info).await {
        if let Ok((bb, crs, w, h, bands)) = store.metadata().await {
            let ll = st.svc.crs.transform_bbox(&bb, "EPSG:4326").unwrap_or_else(|_| bb.clone());
            let cid = new_id("CoverageInfoImpl");
            let cov = CoverageInfo { id: cid.clone(), name: cs.clone(), native_name: cs.clone(), workspace: ws.clone(), store: cs.clone(), namespace_id: None, title: cs.clone(), abstract_text: String::new(), keywords: vec![], native_crs: None, srs: crs, native_bbox: bb, lat_lon_bbox: ll, native_format: "GeoTIFF".into(), supported_formats: vec!["GeoTIFF".into(), "PNG".into(), "JPEG".into()], default_interpolation: "nearest neighbor".into(), enabled: true, advertised: true, grid_width: w as u32, grid_height: h as u32, bands: bands as u32, metadata: BTreeMap::new() };
            let layer = LayerInfo { id: new_id("LayerInfoImpl"), name: cs.clone(), workspace: ws, layer_type: LayerType::Raster, resource_id: cid, resource_name: cs, default_style: "raster".into(), styles: vec![], enabled: true, advertised: true, queryable: true, path: "/".into(), attribution_title: None, attribution_href: None, gwc_enabled: true, gwc_gridsets: vec!["EPSG:4326".into(), "EPSG:900913".into()], gwc_formats: vec!["image/png".into()], metadata: BTreeMap::new() };
            let _ = st.svc.catalog.upsert_coverage_and_layer(cov, layer);
        }
    }
    (StatusCode::CREATED, "Coverage uploaded and published").into_response()
}

// --- Layers & LayerGroups ---

async fn list_layers(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/layers", "GET") { return r; }
    let list: Vec<Value> = st.svc.catalog.read(|d| {
        d.layers.values().map(|l| json!({ "name": l.prefixed_name(), "type": l.layer_type.as_str(), "defaultStyle": l.default_style, "enabled": l.enabled })).collect()
    });
    Json(json!({ "layers": { "layer": list } })).into_response()
}

async fn get_layer(State(st): State<Arc<RestState>>, Path(layer): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/layers", "GET") { return r; }
    match st.svc.catalog.find_layer(strip_ext(&layer)) {
        Some(l) => Json(json!({ "layer": l })).into_response(),
        None => (StatusCode::NOT_FOUND, "Layer not found").into_response(),
    }
}

async fn update_layer(State(st): State<Arc<RestState>>, Path(layer): Path<String>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/layers", "PUT") { return r; }
    let Some(mut l) = st.svc.catalog.find_layer(strip_ext(&layer)) else { return (StatusCode::NOT_FOUND, "Layer not found").into_response() };
    let root = body.get("layer").unwrap_or(&body);
    if let Some(ds) = root.pointer("/defaultStyle/name").or_else(|| root.get("default_style")).and_then(|v| v.as_str()) {
        l.default_style = ds.to_string();
    }
    if let Some(en) = root.get("enabled").and_then(|v| v.as_bool()) { l.enabled = en; }
    if let Some(adv) = root.get("advertised").and_then(|v| v.as_bool()) { l.advertised = adv; }
    let _ = st.svc.catalog.save_layer(l);
    StatusCode::OK.into_response()
}

async fn delete_layer(State(st): State<Arc<RestState>>, Path(layer): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/layers", "DELETE") { return r; }
    match st.svc.catalog.delete_layer(strip_ext(&layer)) {
        Ok(_) => StatusCode::OK.into_response(),
        Err(e) => (StatusCode::NOT_FOUND, e.to_string()).into_response(),
    }
}

async fn list_layergroups(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/layergroups", "GET") { return r; }
    let list: Vec<Value> = st.svc.catalog.read(|d| d.layer_groups.values().map(|g| json!({ "name": g.prefixed_name(), "mode": g.mode.as_str() })).collect());
    Json(json!({ "layerGroups": { "layerGroup": list } })).into_response()
}

async fn get_layergroup(State(st): State<Arc<RestState>>, Path(lg): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/layergroups", "GET") { return r; }
    match st.svc.catalog.find_layer_group(strip_ext(&lg)) {
        Some(g) => Json(json!({ "layerGroup": g })).into_response(),
        None => (StatusCode::NOT_FOUND, "LayerGroup not found").into_response(),
    }
}

async fn create_layergroup(State(st): State<Arc<RestState>>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/layergroups", "POST") { return r; }
    let root = body.get("layerGroup").unwrap_or(&body);
    let name = root.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let layers: Vec<LayerGroupEntry> = root.get("layers").and_then(|v| v.as_array()).map(|arr| {
        arr.iter().filter_map(|x| x.as_str().map(|s| LayerGroupEntry { layer_name: s.to_string(), style_name: None, is_group: false })).collect()
    }).unwrap_or_default();
    let lg = LayerGroupInfo { id: new_id("LayerGroupInfoImpl"), name: name.clone(), workspace: None, title: name.clone(), abstract_text: String::new(), mode: LayerGroupMode::Single, query_disabled: false, publishables: layers, bounds: BoundingBox::default(), enabled: true, advertised: true };
    let _ = st.svc.catalog.upsert_layer_group(lg);
    (StatusCode::CREATED, name).into_response()
}

async fn delete_layergroup(State(st): State<Arc<RestState>>, Path(lg): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/layergroups", "DELETE") { return r; }
    match st.svc.catalog.delete_layer_group(strip_ext(&lg)) {
        Ok(_) => StatusCode::OK.into_response(),
        Err(e) => (StatusCode::NOT_FOUND, e.to_string()).into_response(),
    }
}

// --- Styles ---

async fn list_styles(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/styles", "GET") { return r; }
    let list: Vec<Value> = st.svc.catalog.read(|d| d.styles.values().map(|s| json!({ "name": s.prefixed_name(), "format": s.format.as_str(), "filename": s.filename })).collect());
    Json(json!({ "styles": { "style": list } })).into_response()
}

async fn get_style(State(st): State<Arc<RestState>>, Path(style): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/styles", "GET") { return r; }
    let is_sld = style.ends_with(".sld") || headers.get(header::ACCEPT).and_then(|v| v.to_str().ok()).map(|a| a.contains("sld")).unwrap_or(false);
    match st.svc.catalog.read_style_content(strip_ext(&style)) {
        Ok((info, content)) => {
            if is_sld {
                (StatusCode::OK, [(header::CONTENT_TYPE, "application/vnd.ogc.sld+xml")], content).into_response()
            } else {
                Json(json!({ "style": info })).into_response()
            }
        }
        Err(_) => (StatusCode::NOT_FOUND, "Style not found").into_response(),
    }
}

async fn create_style(State(st): State<Arc<RestState>>, Query(p): Query<BTreeMap<String, String>>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/styles", "POST") { return r; }
    let name = query_param(&p, "name").unwrap_or("custom_style").to_string();
    let format = if body.trim_start().starts_with('{') { StyleFormat::MbStyle } else if body.trim_start().starts_with('<') { StyleFormat::Sld } else { StyleFormat::Css };
    let info = StyleInfo { id: new_id("StyleInfoImpl"), name: name.clone(), workspace: None, filename: format!("{name}.{}", format.extension()), format, language_version: "1.0.0".into(), legend_url: None };
    let _ = st.svc.catalog.upsert_style(info, &body);
    (StatusCode::CREATED, name).into_response()
}

async fn update_style(State(st): State<Arc<RestState>>, Path(style): Path<String>, headers: HeaderMap, body: String) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/styles", "PUT") { return r; }
    let Some(info) = st.svc.catalog.find_style(strip_ext(&style)) else { return (StatusCode::NOT_FOUND, "Style not found").into_response() };
    let _ = st.svc.catalog.upsert_style(info, &body);
    StatusCode::OK.into_response()
}

async fn delete_style(State(st): State<Arc<RestState>>, Path(style): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/styles", "DELETE") { return r; }
    match st.svc.catalog.delete_style(strip_ext(&style)) {
        Ok(_) => StatusCode::OK.into_response(),
        Err(e) => (StatusCode::NOT_FOUND, e.to_string()).into_response(),
    }
}

// --- Security REST API ---

async fn sec_list_users(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/security", "GET") { return r; }
    let users: Vec<Value> = st.svc.security.list_users().into_iter().map(|(u, roles)| json!({ "userName": u.username, "enabled": u.enabled, "roles": roles })).collect();
    Json(json!({ "users": users })).into_response()
}

async fn sec_create_user(State(st): State<Arc<RestState>>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/security", "POST") { return r; }
    let root = body.get("user").unwrap_or(&body);
    let u = root.get("userName").or_else(|| root.get("username")).and_then(|v| v.as_str()).unwrap_or("");
    let p = root.get("password").and_then(|v| v.as_str()).unwrap_or("");
    match st.svc.security.create_user(u, p, true) {
        Ok(_) => (StatusCode::CREATED, "User created").into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

async fn sec_delete_user(State(st): State<Arc<RestState>>, Path(username): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/security", "DELETE") { return r; }
    match st.svc.security.delete_user(&username) {
        Ok(_) => StatusCode::OK.into_response(),
        Err(e) => (StatusCode::NOT_FOUND, e.to_string()).into_response(),
    }
}

async fn sec_list_roles(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/security", "GET") { return r; }
    let roles: Vec<String> = st.svc.security.list_roles().into_iter().map(|r| r.id).collect();
    Json(json!({ "roles": roles })).into_response()
}

async fn sec_create_role(State(st): State<Arc<RestState>>, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/security", "POST") { return r; }
    let role = body.get("role").and_then(|v| v.as_str()).unwrap_or("");
    let _ = st.svc.security.ensure_role(role, None);
    StatusCode::CREATED.into_response()
}

async fn sec_get_layers_acl(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/security", "GET") { return r; }
    let r = st.svc.security.rules();
    Json(json!({ "mode": r.mode.as_str(), "rules": r.layers })).into_response()
}

async fn sec_put_layers_acl(State(st): State<Arc<RestState>>, headers: HeaderMap, Json(body): Json<Vec<LayerRule>>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/security", "PUT") { return r; }
    let mut rules = st.svc.security.rules();
    rules.layers = body;
    let _ = st.svc.security.save_rules(&rules);
    StatusCode::OK.into_response()
}

async fn sec_get_services_acl(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/security", "GET") { return r; }
    Json(st.svc.security.rules().services).into_response()
}

async fn sec_put_services_acl(State(st): State<Arc<RestState>>, headers: HeaderMap, Json(body): Json<Vec<ServiceRule>>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/security", "PUT") { return r; }
    let mut rules = st.svc.security.rules();
    rules.services = body;
    let _ = st.svc.security.save_rules(&rules);
    StatusCode::OK.into_response()
}

async fn sec_get_rest_acl(State(st): State<Arc<RestState>>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/security", "GET") { return r; }
    Json(st.svc.security.rules().rest).into_response()
}

async fn sec_put_rest_acl(State(st): State<Arc<RestState>>, headers: HeaderMap, Json(body): Json<Vec<RestRule>>) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/security", "PUT") { return r; }
    let mut rules = st.svc.security.rules();
    rules.rest = body;
    let _ = st.svc.security.save_rules(&rules);
    StatusCode::OK.into_response()
}

// --- Data Directory Resource API (path-traversal safe!) ---

fn safe_resource_path(base: &std::path::Path, rel: &str) -> Option<std::path::PathBuf> {
    if rel.contains("..") { return None; }
    let clean = rel.trim_start_matches('/');
    let p = base.join(clean);
    if p.starts_with(base) { Some(p) } else { None }
}

async fn resource_get(State(st): State<Arc<RestState>>, Path(rel): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/resource", "GET") { return r; }
    let Some(p) = safe_resource_path(&st.svc.catalog.data_dir, &rel) else { return (StatusCode::BAD_REQUEST, "Invalid path").into_response() };
    if p.is_dir() {
        let mut names = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&p) {
            for e in rd.flatten() { names.push(e.file_name().to_string_lossy().to_string()); }
        }
        names.sort();
        return Json(json!({ "directory": rel, "entries": names })).into_response();
    }
    match std::fs::read(&p) {
        Ok(bytes) => {
            let mime = mime_guess::from_path(&p).first_or_octet_stream().to_string();
            (StatusCode::OK, [(header::CONTENT_TYPE, mime)], bytes).into_response()
        }
        Err(_) => (StatusCode::NOT_FOUND, "Resource not found").into_response(),
    }
}

async fn resource_put(State(st): State<Arc<RestState>>, Path(rel): Path<String>, headers: HeaderMap, body: Bytes) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/resource", "PUT") { return r; }
    let Some(p) = safe_resource_path(&st.svc.catalog.data_dir, &rel) else { return (StatusCode::BAD_REQUEST, "Invalid path").into_response() };
    if let Some(parent) = p.parent() { let _ = std::fs::create_dir_all(parent); }
    match std::fs::write(&p, &body) {
        Ok(_) => StatusCode::OK.into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn resource_delete(State(st): State<Arc<RestState>>, Path(rel): Path<String>, headers: HeaderMap) -> Response {
    if let Err(r) = require_rest_auth(&st, &headers, "/rest/resource", "DELETE") { return r; }
    let Some(p) = safe_resource_path(&st.svc.catalog.data_dir, &rel) else { return (StatusCode::BAD_REQUEST, "Invalid path").into_response() };
    let res = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
    match res {
        Ok(_) => StatusCode::OK.into_response(),
        Err(e) => (StatusCode::NOT_FOUND, e.to_string()).into_response(),
    }
}

#[allow(dead_code)]
fn _keep_imports() {
    let _ = (post(reload_catalog), put(put_settings), delete(delete_workspace));
}
