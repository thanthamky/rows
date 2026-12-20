pub mod i18n;
pub mod layout;
pub mod pages_admin;
pub mod pages_data;
pub mod publish;

use axum::{
    extract::{Multipart, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Form, Router,
};
use rgs_core::{
    new_id, BoundingBox, DataStoreInfo, LayerGroupEntry, LayerGroupInfo, LayerGroupMode,
    StyleFormat, StyleInfo, WorkspaceInfo,
};
use rgs_gwc::GwcManager;
use rgs_ows::AppServices;
use rgs_security::session::{REMEMBER_ME_COOKIE_NAME, SESSION_COOKIE_NAME};
use rgs_security::{AuthContext, LayerRule, ServiceRule};
use std::collections::BTreeMap;
use std::sync::Arc;

pub struct WebState {
    pub svc: Arc<AppServices>,
    pub gwc: Arc<GwcManager>,
}

pub fn web_router(svc: Arc<AppServices>, gwc: Arc<GwcManager>) -> Router {
    let st = Arc::new(WebState { svc, gwc });
    Router::new()
        .route("/j_spring_security_check", post(login_submit))
        .route("/j_spring_security_logout", post(logout_submit))
        .route("/web", get(|h: HeaderMap, State(st): State<Arc<WebState>>| async move {
            let pfx = st.svc.effective_prefix(&h);
            Redirect::temporary(&format!("{pfx}/web/"))
        }))
        .route("/web/", get(home))
        .route("/web/static/ol.js", get(static_ol_js))
        .route("/web/static/ol.css", get(static_ol_css))
        .route("/web/static/icon.png", get(static_icon_png))
        .route("/web/static/favicon.png", get(static_favicon_png))
        .route("/web/static/apple-touch-icon.png", get(static_apple_icon_png))
        .route("/web/status", get(status))
        .route("/web/status/reload", post(status_reload))
        .route("/web/system-status", get(system_status))
        .route("/web/logs", get(logs))
        .route("/web/contact", get(contact))
        .route("/web/preview", get(preview))
        .route("/web/workspaces", get(workspaces))
        .route("/web/workspaces/create", post(workspaces_create))
        .route("/web/workspaces/delete", post(workspaces_delete))
        .route("/web/stores", get(stores))
        .route("/web/stores/create", post(stores_create))
        .route("/web/stores/test", post(stores_test))
        .route("/web/stores/delete", post(stores_delete))
        .route("/web/layers", get(layers))
        .route("/web/layers/style", post(layers_set_style))
        .route("/web/layers/delete", post(layers_delete))
        .route("/web/layergroups", get(layergroups))
        .route("/web/layergroups/create", post(layergroups_create))
        .route("/web/layergroups/delete", post(layergroups_delete))
        .route("/web/styles", get(styles))
        .route("/web/styles/save", post(styles_save))
        .route("/web/styles/delete", post(styles_delete))
        .route("/web/upload", get(upload_page).post(upload_submit))
        .route("/web/publish", get(upload_page).post(upload_submit))
        .route("/web/i18n/reload", post(i18n_reload))
        .route("/web/services/{service}", get(service_page).post(service_save))
        .route("/web/settings/global", get(global_page).post(global_save))
        .route("/web/gwc/layers", get(gwc_layers))
        .route("/web/gwc/seed", post(gwc_seed))
        .route("/web/gwc/gridsets", get(gwc_gridsets))
        .route("/web/security/settings", get(sec_settings))
        .route("/web/security/users", get(sec_users))
        .route("/web/security/users/create", post(sec_users_create))
        .route("/web/security/users/delete", post(sec_users_delete))
        .route("/web/security/roles", get(sec_roles))
        .route("/web/security/roles/create", post(sec_roles_create))
        .route("/web/security/roles/delete", post(sec_roles_delete))
        .route("/web/security/data", get(sec_data).post(sec_data_save))
        .route("/web/security/services", get(sec_services).post(sec_services_save))
        .route("/web/security/rest", get(sec_rest))
        .route("/web/demos/requests", get(demo_requests))
        .route("/web/demos/srs", get(demo_srs))
        .route("/web/demos/reproject", get(demo_reproject))
        .layer(axum::middleware::from_fn_with_state(st.clone(), proxy_prefix_middleware))
        .with_state(st)
}

async fn proxy_prefix_middleware(
    State(st): State<Arc<WebState>>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let prefix = st.svc.effective_prefix(req.headers());
    let mut query_map = BTreeMap::new();
    if let Some(qs) = req.uri().query() {
        for pair in qs.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == "lang" {
                    query_map.insert("lang".to_string(), percent_encoding::percent_decode_str(v).decode_utf8_lossy().to_string());
                }
            }
        }
    }
    let (lang, set_lang_cookie) = i18n::resolve_lang(req.headers(), &query_map);
    let mut resp = i18n::CURRENT_LANG.scope(lang, next.run(req)).await;
    if let Some(c) = set_lang_cookie {
        let path_val = if prefix.is_empty() { "/".to_string() } else { format!("{prefix}/") };
        if let Ok(hv) = axum::http::HeaderValue::from_str(&format!(
            "rgs_lang={c}; Path={path_val}; Max-Age=31536000; SameSite=Lax"
        )) {
            resp.headers_mut().append(header::SET_COOKIE, hv);
        }
    }
    if prefix.is_empty() {
        return resp;
    }
    let is_html = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|ct| ct.contains("text/html"))
        .unwrap_or(false);
    if is_html {
        let (mut parts, body) = resp.into_parts();
        if let Ok(bytes) = axum::body::to_bytes(body, 16 * 1024 * 1024).await {
            if let Ok(html) = std::str::from_utf8(&bytes) {
                let rewritten = rgs_ows::context::rewrite_html_prefix(html, &prefix);
                parts.headers.remove(header::CONTENT_LENGTH);
                resp = Response::from_parts(parts, axum::body::Body::from(rewritten));
            } else {
                resp = Response::from_parts(parts, axum::body::Body::from(bytes));
            }
        } else {
            return (StatusCode::INTERNAL_SERVER_ERROR, "Response rewrite error").into_response();
        }
    }
    resp
}

async fn i18n_reload(State(st): State<Arc<WebState>>, h: HeaderMap) -> Response {
    let a = auth(&st, &h);
    if !a.is_admin() {
        return (StatusCode::FORBIDDEN, "Admin required").into_response();
    }
    let langs = i18n::reload_locales();
    (StatusCode::OK, axum::Json(serde_json::json!({ "ok": true, "locales": langs }))).into_response()
}

fn auth(st: &WebState, h: &HeaderMap) -> AuthContext {
    st.svc.authenticate(h, &BTreeMap::new())
}

const OL_JS: &str = include_str!("../assets/ol/ol.js");
const OL_CSS: &str = include_str!("../assets/ol/ol.css");
pub const ICON_128_PNG: &[u8] = include_bytes!("../assets/icon/icon-128.png");
pub const FAVICON_32_PNG: &[u8] = include_bytes!("../assets/icon/favicon-32.png");
pub const APPLE_ICON_PNG: &[u8] = include_bytes!("../assets/icon/apple-touch-icon.png");

async fn static_icon_png() -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=604800, immutable"),
        ],
        ICON_128_PNG,
    )
        .into_response()
}

async fn static_favicon_png() -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=604800, immutable"),
        ],
        FAVICON_32_PNG,
    )
        .into_response()
}

async fn static_apple_icon_png() -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=604800, immutable"),
        ],
        APPLE_ICON_PNG,
    )
        .into_response()
}

async fn static_ol_js() -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=604800, immutable"),
        ],
        OL_JS,
    )
        .into_response()
}

async fn static_ol_css() -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=604800, immutable"),
        ],
        OL_CSS,
    )
        .into_response()
}

async fn login_submit(State(st): State<Arc<WebState>>, h: HeaderMap, Form(form): Form<BTreeMap<String, String>>) -> Response {
    let pfx = st.svc.effective_prefix(&h);
    let cookie_path = if pfx.is_empty() { "/".to_string() } else { format!("{pfx}/") };
    let user = form.get("username").map(|s| s.as_str()).unwrap_or("");
    let pass = form.get("password").map(|s| s.as_str()).unwrap_or("");
    if let Some(ctx) = st.svc.security.authenticate_credentials(user, pass) {
        let sess = st.svc.security.sessions.create_session(&ctx.username, ctx.roles);
        let mut resp = Redirect::to(&format!("{pfx}/web/")).into_response();
        resp.headers_mut().append(
            header::SET_COOKIE,
            format!("{SESSION_COOKIE_NAME}={}; Path={cookie_path}; HttpOnly; SameSite=Lax", sess.id).parse().unwrap(),
        );
        if form.get("remember").is_some() {
            let tok = st.svc.security.sessions.issue_remember_me(&ctx.username, 14);
            resp.headers_mut().append(
                header::SET_COOKIE,
                format!("{REMEMBER_ME_COOKIE_NAME}={tok}; Path={cookie_path}; HttpOnly; SameSite=Lax; Max-Age=1209600").parse().unwrap(),
            );
        }
        return resp;
    }
    st.svc.logs.push("WARN", "security", format!("Failed login attempt for '{user}'"));
    Html(layout::render_layout("Login Failed", "Invalid username or password.", "home", &AuthContext::anonymous(), Some(("Invalid credentials", false)), &layout::admin_required_box())).into_response()
}

async fn logout_submit(State(st): State<Arc<WebState>>, h: HeaderMap) -> Response {
    let pfx = st.svc.effective_prefix(&h);
    let cookie_path = if pfx.is_empty() { "/".to_string() } else { format!("{pfx}/") };
    if let Some(sid) = rgs_security::session::parse_cookie(&h, SESSION_COOKIE_NAME) {
        st.svc.security.sessions.destroy_session(&sid);
    }
    let mut resp = Redirect::to(&format!("{pfx}/web/")).into_response();
    resp.headers_mut().append(header::SET_COOKIE, format!("{SESSION_COOKIE_NAME}=; Path={cookie_path}; HttpOnly; Max-Age=0").parse().unwrap());
    resp.headers_mut().append(header::SET_COOKIE, format!("{REMEMBER_ME_COOKIE_NAME}=; Path={cookie_path}; HttpOnly; Max-Age=0").parse().unwrap());
    resp
}

async fn home(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_home(&st.svc, &st.gwc, &auth(&st, &h)))
}
async fn status(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_status(&st.svc, &st.gwc, &auth(&st, &h), None))
}
async fn status_reload(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    let a = auth(&st, &h);
    let flash = if a.is_admin() {
        st.svc.stores.clear_cache();
        match st.svc.catalog.reload() {
            Ok(_) => {
                let _ = st.svc.security.reload();
                st.svc.audit.record(&a.username, "System", "Reloaded", "Catalog", "Reloaded catalog & security from disk");
                Some(("Catalog & security reloaded.", true))
            }
            Err(e) => return Html(pages_admin::page_status(&st.svc, &st.gwc, &a, Some((&e.to_string(), false)))),
        }
    } else { None };
    Html(pages_admin::page_status(&st.svc, &st.gwc, &a, flash))
}
async fn system_status(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_system_status(&st.svc, &auth(&st, &h)))
}
async fn logs(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_logs(&st.svc, &auth(&st, &h)))
}
async fn contact(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_contact(&st.svc, &auth(&st, &h)))
}
async fn preview(State(st): State<Arc<WebState>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Html<String> {
    let lq = pages_data::ListQuery::from_params(&p);
    Html(pages_data::page_preview(&st.svc, &auth(&st, &h), p.get("layer").map(|s| s.as_str()), &lq))
}
async fn workspaces(State(st): State<Arc<WebState>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Html<String> {
    Html(pages_data::page_workspaces(&st.svc, &auth(&st, &h), &pages_data::ListQuery::from_params(&p), None))
}
async fn workspaces_create(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let lq = pages_data::ListQuery::default();
    if !a.is_admin() { return Html(pages_data::page_workspaces(&st.svc, &a, &lq, Some(("Admin required", false)))); }
    let name = f.get("name").cloned().unwrap_or_default().trim().to_string();
    let uri = f.get("uri").cloned().filter(|s| !s.is_empty());
    let ws = WorkspaceInfo { id: new_id("WorkspaceInfoImpl"), name: name.clone(), isolated: false, is_default: f.contains_key("is_default"), date_created: None, date_modified: None };
    let msg = match st.svc.catalog.upsert_workspace(ws, uri) {
        Ok(_) => {
            st.svc.audit.record(&a.username, "Workspace", "Created", &name, "Added via Web UI");
            (format!("Created workspace '{name}'"), true)
        }
        Err(e) => (e.to_string(), false),
    };
    Html(pages_data::page_workspaces(&st.svc, &a, &lq, Some((&msg.0, msg.1))))
}
async fn workspaces_delete(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let lq = pages_data::ListQuery::default();
    if !a.is_admin() { return Html(pages_data::page_workspaces(&st.svc, &a, &lq, Some(("Admin required", false)))); }
    let name = f.get("name").cloned().unwrap_or_default();
    let msg = match st.svc.catalog.delete_workspace(&name, true) {
        Ok(_) => {
            st.svc.audit.record(&a.username, "Workspace", "Deleted", &name, "Removed via Web UI");
            (format!("Deleted '{name}'"), true)
        }
        Err(e) => (e.to_string(), false),
    };
    Html(pages_data::page_workspaces(&st.svc, &a, &lq, Some((&msg.0, msg.1))))
}

async fn stores(State(st): State<Arc<WebState>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Html<String> {
    Html(pages_data::page_stores(&st.svc, &auth(&st, &h), &pages_data::ListQuery::from_params(&p), None))
}
async fn stores_create(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let lq = pages_data::ListQuery::default();
    if !a.is_admin() { return Html(pages_data::page_stores(&st.svc, &a, &lq, Some(("Admin required", false)))); }
    let ws = f.get("workspace").cloned().unwrap_or_default();
    let name = f.get("name").cloned().unwrap_or_default().trim().to_string();
    let stype = f.get("store_type").cloned().unwrap_or_else(|| "PostGIS".into());
    if stype == "GeoTIFF" {
        let cs = rgs_core::CoverageStoreInfo { id: new_id("CoverageStoreInfoImpl"), name: name.clone(), workspace: ws.clone(), description: String::new(), store_type: stype.clone(), enabled: true, url: f.get("url").cloned().unwrap_or_default(), metadata: BTreeMap::new() };
        let res = st.svc.catalog.upsert_coveragestore(cs);
        let msg = match res {
            Ok(_) => {
                st.svc.audit.record(&a.username, "Store", "Created", format!("{ws}:{name}"), format!("Saved {stype} coverage store"));
                (format!("Saved coverage store '{name}'"), true)
            }
            Err(e) => (e.to_string(), false),
        };
        return Html(pages_data::page_stores(&st.svc, &a, &lq, Some((&msg.0, msg.1))));
    }
    let mut params = BTreeMap::new();
    for k in ["url", "host", "port", "database", "schema", "user", "passwd"] {
        if let Some(v) = f.get(k) {
            if !v.is_empty() { params.insert(k.to_string(), v.clone()); }
        }
    }
    let ds = DataStoreInfo { id: new_id("DataStoreInfoImpl"), name: name.clone(), workspace: ws.clone(), description: String::new(), store_type: stype.clone(), enabled: true, connection_parameters: params, metadata: BTreeMap::new() };
    let msg = match st.svc.catalog.upsert_datastore(ds) {
        Ok(_) => {
            st.svc.audit.record(&a.username, "Store", "Created", format!("{ws}:{name}"), format!("Saved {stype} store"));
            (format!("Saved store '{name}'"), true)
        }
        Err(e) => (e.to_string(), false),
    };
    Html(pages_data::page_stores(&st.svc, &a, &lq, Some((&msg.0, msg.1))))
}
async fn stores_test(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let lq = pages_data::ListQuery::default();
    let ws = f.get("ws").cloned().unwrap_or_default();
    let name = f.get("name").cloned().unwrap_or_default();
    let key = format!("{ws}:{name}");
    let Some(ds) = st.svc.catalog.read(|d| d.data_stores.get(&key).cloned()) else {
        return Html(pages_data::page_stores(&st.svc, &a, &lq, Some(("Store not found", false))));
    };
    let msg = match st.svc.stores.test_datastore(&ds).await {
        Ok(list) => (format!("Connected! Discovered {} layer(s): {}", list.len(), list.join(", ")), true),
        Err(e) => (format!("Connection failed: {e}"), false),
    };
    Html(pages_data::page_stores(&st.svc, &a, &lq, Some((&msg.0, msg.1))))
}
async fn stores_delete(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let lq = pages_data::ListQuery::default();
    let ws = f.get("ws").cloned().unwrap_or_default();
    let name = f.get("name").cloned().unwrap_or_default();
    st.svc.stores.invalidate(&format!("{ws}:{name}"));
    let msg = match st.svc.catalog.delete_datastore(&ws, &name, true) {
        Ok(_) => {
            st.svc.audit.record(&a.username, "Store", "Deleted", format!("{ws}:{name}"), "Removed via Web UI");
            (format!("Deleted '{name}'"), true)
        }
        Err(e) => (e.to_string(), false),
    };
    Html(pages_data::page_stores(&st.svc, &a, &lq, Some((&msg.0, msg.1))))
}

async fn layers(State(st): State<Arc<WebState>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Html<String> {
    Html(pages_data::page_layers(&st.svc, &auth(&st, &h), &pages_data::ListQuery::from_params(&p), None))
}
async fn layers_set_style(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let lq = pages_data::ListQuery::default();
    if !a.is_admin() { return Html(pages_data::page_layers(&st.svc, &a, &lq, Some(("Admin required", false)))); }
    let lname = f.get("layer").cloned().unwrap_or_default();
    let sname = f.get("style").cloned().unwrap_or_default();
    let msg = if let Some(mut l) = st.svc.catalog.find_layer(&lname) {
        l.default_style = sname.clone();
        match st.svc.catalog.save_layer(l) {
            Ok(_) => {
                st.svc.audit.record(&a.username, "Layer", "Updated", &lname, format!("Default style set to '{sname}'"));
                (format!("Updated style of '{lname}' to '{sname}'"), true)
            }
            Err(e) => (e.to_string(), false),
        }
    } else { ("Layer not found".into(), false) };
    Html(pages_data::page_layers(&st.svc, &a, &lq, Some((&msg.0, msg.1))))
}
async fn layers_delete(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let lq = pages_data::ListQuery::default();
    if !a.is_admin() { return Html(pages_data::page_layers(&st.svc, &a, &lq, Some(("Admin required", false)))); }
    let lname = f.get("layer").cloned().unwrap_or_default();
    let msg = match st.svc.catalog.delete_layer(&lname) {
        Ok(_) => {
            st.svc.audit.record(&a.username, "Layer", "Deleted", &lname, "Removed via Web UI");
            (format!("Deleted layer '{lname}'"), true)
        }
        Err(e) => (e.to_string(), false),
    };
    Html(pages_data::page_layers(&st.svc, &a, &lq, Some((&msg.0, msg.1))))
}

async fn layergroups(State(st): State<Arc<WebState>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Html<String> {
    Html(pages_data::page_layergroups(&st.svc, &auth(&st, &h), &pages_data::ListQuery::from_params(&p), None))
}
async fn layergroups_create(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let lq = pages_data::ListQuery::default();
    if !a.is_admin() { return Html(pages_data::page_layergroups(&st.svc, &a, &lq, Some(("Admin required", false)))); }
    let name = f.get("name").cloned().unwrap_or_default().trim().to_string();
    let pubs: Vec<LayerGroupEntry> = f.get("layers").unwrap_or(&String::new()).split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).map(|s| LayerGroupEntry { layer_name: s.to_string(), style_name: None, is_group: false }).collect();
    let lg = LayerGroupInfo { id: new_id("LayerGroupInfoImpl"), name: name.clone(), workspace: None, title: name.clone(), abstract_text: String::new(), mode: LayerGroupMode::Single, query_disabled: false, publishables: pubs, bounds: BoundingBox::default(), enabled: true, advertised: true };
    let msg = match st.svc.catalog.upsert_layer_group(lg) { Ok(_) => (format!("Created Layer Group '{name}'"), true), Err(e) => (e.to_string(), false) };
    Html(pages_data::page_layergroups(&st.svc, &a, &lq, Some((&msg.0, msg.1))))
}
async fn layergroups_delete(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let lq = pages_data::ListQuery::default();
    let name = f.get("name").cloned().unwrap_or_default();
    let msg = match st.svc.catalog.delete_layer_group(&name) { Ok(_) => (format!("Deleted '{name}'"), true), Err(e) => (e.to_string(), false) };
    Html(pages_data::page_layergroups(&st.svc, &a, &lq, Some((&msg.0, msg.1))))
}

async fn styles(State(st): State<Arc<WebState>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Html<String> {
    Html(pages_data::page_styles(&st.svc, &auth(&st, &h), p.get("edit").map(|s| s.as_str()), &pages_data::ListQuery::from_params(&p), None))
}
async fn styles_save(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let lq = pages_data::ListQuery::default();
    if !a.is_admin() { return Html(pages_data::page_styles(&st.svc, &a, None, &lq, Some(("Admin required", false)))); }
    let raw_name = f.get("name").cloned().unwrap_or_default().trim().to_string();
    let fmt = StyleFormat::from_str_lossy(f.get("format").map(|s| s.as_str()).unwrap_or("sld"));
    let body = f.get("content").cloned().unwrap_or_default();
    if let Err(e) = rgs_style::validate_style(&body, fmt) {
        return Html(pages_data::page_styles(&st.svc, &a, Some(&raw_name), &lq, Some((&format!("Validation error: {e}"), false))));
    }
    let (workspace, short_name) = if let Some(existing) = st.svc.catalog.find_style(&raw_name) {
        (existing.workspace, existing.name)
    } else if let Some((ws, sn)) = raw_name.split_once(':') {
        (Some(ws.to_string()), sn.to_string())
    } else {
        (None, raw_name.clone())
    };
    let info = StyleInfo { id: new_id("StyleInfoImpl"), name: short_name.clone(), workspace, filename: format!("{short_name}.{}", fmt.extension()), format: fmt, language_version: "1.0.0".into(), legend_url: None };
    let msg = match st.svc.catalog.upsert_style(info, &body) {
        Ok(_) => {
            st.svc.audit.record(&a.username, "Style", "Updated", &raw_name, format!("Saved {} style", fmt.as_str()));
            (format!("Validated & saved style '{raw_name}'"), true)
        }
        Err(e) => (e.to_string(), false),
    };
    Html(pages_data::page_styles(&st.svc, &a, None, &lq, Some((&msg.0, msg.1))))
}
async fn styles_delete(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let lq = pages_data::ListQuery::default();
    let name = f.get("name").cloned().unwrap_or_default();
    let msg = match st.svc.catalog.delete_style(&name) { Ok(_) => (format!("Deleted '{name}'"), true), Err(e) => (e.to_string(), false) };
    Html(pages_data::page_styles(&st.svc, &a, None, &lq, Some((&msg.0, msg.1))))
}

async fn upload_page(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(publish::page_quick_publish(&st.svc, &auth(&st, &h), None, None))
}
async fn upload_submit(State(st): State<Arc<WebState>>, h: HeaderMap, mp: Multipart) -> Response {
    let a = auth(&st, &h);
    publish::web_publish_submit(&st.svc, &st.gwc, &a, &h, mp).await
}

async fn service_page(State(st): State<Arc<WebState>>, axum::extract::Path(svc_name): axum::extract::Path<String>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_service(&st.svc, &auth(&st, &h), &svc_name, None))
}
async fn service_save(State(st): State<Arc<WebState>>, axum::extract::Path(svc_name): axum::extract::Path<String>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    if !a.is_admin() { return Html(pages_admin::page_service(&st.svc, &a, &svc_name, Some(("Admin required", false)))); }
    let mut info = st.svc.catalog.read(|d| match svc_name.as_str() {
        "wms" => d.services.wms.clone(), "wfs" => d.services.wfs.clone(), "wcs" => d.services.wcs.clone(),
        "wmts" => d.services.wmts.clone(), "csw" => d.services.csw.clone(), "wps" => d.services.wps.clone(), _ => d.services.ogcapi.clone(),
    });
    info.enabled = f.contains_key("enabled");
    info.title = f.get("title").cloned().unwrap_or(info.title);
    info.maintainer = f.get("maintainer").cloned().unwrap_or(info.maintainer);
    info.abstract_text = f.get("abstract_text").cloned().unwrap_or(info.abstract_text);
    info.fees = f.get("fees").cloned().unwrap_or(info.fees);
    info.access_constraints = f.get("access_constraints").cloned().unwrap_or(info.access_constraints);
    let _ = st.svc.catalog.save_service(&info);
    st.svc.audit.record(&a.username, "Service", "Updated", &svc_name.to_uppercase(), format!("enabled={}", info.enabled));
    Html(pages_admin::page_service(&st.svc, &a, &svc_name, Some(("Saved service configuration.", true))))
}

async fn global_page(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_global_settings(&st.svc, &auth(&st, &h), &h, None))
}
async fn global_save(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    if !a.is_admin() { return Html(pages_admin::page_global_settings(&st.svc, &a, &h, Some(("Admin required", false)))); }
    let mut g = st.svc.catalog.read(|d| d.global.clone());
    g.proxy_base_url = f.get("proxy_base_url").cloned().map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty());
    g.num_decimals = f.get("num_decimals").and_then(|s| s.parse().ok()).unwrap_or(8);
    g.charset = f.get("charset").cloned().unwrap_or_else(|| "UTF-8".into());
    g.logging_profile = f.get("logging_profile").cloned().unwrap_or_else(|| "DEFAULT_LOGGING".into());
    g.verbose = f.contains_key("verbose");
    let _ = st.svc.catalog.save_global(&g);
    st.svc.audit.record(&a.username, "System", "Updated", "Global Settings", format!("proxy_base_url={}", g.proxy_base_url.as_deref().unwrap_or("(auto)")));
    Html(pages_admin::page_global_settings(&st.svc, &a, &h, Some(("Saved global settings.", true))))
}

async fn gwc_layers(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_gwc_layers(&st.svc, &st.gwc, &auth(&st, &h), None))
}
async fn gwc_seed(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    if !a.is_admin() { return Html(pages_admin::page_gwc_layers(&st.svc, &st.gwc, &a, Some(("Admin required", false)))); }
    let layer = f.get("layer").cloned().unwrap_or_default();
    let op = f.get("operation").cloned().unwrap_or_else(|| "seed".into());
    let gs = f.get("gridset").cloned().unwrap_or_else(|| "EPSG:900913".into());
    let fmt = f.get("format").cloned().unwrap_or_else(|| "image/png".into());
    let zstop: u8 = f.get("zoom_stop").and_then(|s| s.parse().ok()).unwrap_or(2);
    let task = st.gwc.start_seed_task(layer.clone(), gs.clone(), fmt, 0, zstop, op.clone());
    st.svc.audit.record(&a.username, "TileCache", "Seeded", &layer, format!("{op} on {gs} (z0..z{zstop})"));
    Html(pages_admin::page_gwc_layers(&st.svc, &st.gwc, &a, Some((&format!("Started task {} ({})", task.id, task.operation), true))))
}
async fn gwc_gridsets(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_gwc_gridsets(&st.gwc, &auth(&st, &h)))
}

async fn sec_settings(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_security_settings(&st.svc, &auth(&st, &h)))
}
async fn sec_users(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_security_users(&st.svc, &auth(&st, &h), None))
}
async fn sec_users_create(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    if !a.is_admin() { return Html(pages_admin::page_security_users(&st.svc, &a, Some(("Admin required", false)))); }
    let u = f.get("username").cloned().unwrap_or_default();
    let p = f.get("password").cloned().unwrap_or_default();
    let r = f.get("role").cloned().unwrap_or_default();
    let msg = match st.svc.security.create_user(&u, &p, true) {
        Ok(_) => {
            if !r.is_empty() { let _ = st.svc.security.assign_role_to_user(&u, &r); }
            st.svc.audit.record(&a.username, "Security", "Created", &u, format!("Created user with role '{r}'"));
            (format!("Created user '{u}'"), true)
        }
        Err(e) => (e.to_string(), false),
    };
    Html(pages_admin::page_security_users(&st.svc, &a, Some((&msg.0, msg.1))))
}
async fn sec_users_delete(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let u = f.get("username").cloned().unwrap_or_default();
    let msg = match st.svc.security.delete_user(&u) { Ok(_) => (format!("Deleted '{u}'"), true), Err(e) => (e.to_string(), false) };
    Html(pages_admin::page_security_users(&st.svc, &a, Some((&msg.0, msg.1))))
}
async fn sec_roles(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_security_roles(&st.svc, &auth(&st, &h), None))
}
async fn sec_roles_create(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let id = f.get("id").cloned().unwrap_or_default();
    let pid = f.get("parent_id").cloned().filter(|s| !s.is_empty());
    let _ = st.svc.security.ensure_role(&id, pid);
    Html(pages_admin::page_security_roles(&st.svc, &a, Some((&format!("Saved role '{id}'"), true))))
}
async fn sec_roles_delete(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let id = f.get("id").cloned().unwrap_or_default();
    let _ = st.svc.security.delete_role(&id);
    Html(pages_admin::page_security_roles(&st.svc, &a, Some((&format!("Deleted role '{id}'"), true))))
}
async fn sec_data(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_security_rules(&st.svc, &auth(&st, &h), "data", None))
}
async fn sec_data_save(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let rule = LayerRule {
        workspace: f.get("workspace").cloned().unwrap_or_else(|| "*".into()),
        layer: f.get("layer").cloned().unwrap_or_else(|| "*".into()),
        operation: f.get("op").cloned().unwrap_or_else(|| "r".into()),
        roles: f.get("roles").unwrap_or(&String::new()).split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
    };
    let _ = st.svc.security.upsert_layer_rule(rule);
    Html(pages_admin::page_security_rules(&st.svc, &a, "data", Some(("Saved layer rule.", true))))
}
async fn sec_services(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_security_rules(&st.svc, &auth(&st, &h), "services", None))
}
async fn sec_services_save(State(st): State<Arc<WebState>>, h: HeaderMap, Form(f): Form<BTreeMap<String, String>>) -> Html<String> {
    let a = auth(&st, &h);
    let rule = ServiceRule {
        service: f.get("service").cloned().unwrap_or_else(|| "wfs".into()),
        method: f.get("method").cloned().filter(|s| !s.is_empty()),
        roles: f.get("roles").unwrap_or(&String::new()).split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
    };
    let _ = st.svc.security.upsert_service_rule(rule);
    Html(pages_admin::page_security_rules(&st.svc, &a, "services", Some(("Saved service rule.", true))))
}
async fn sec_rest(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_security_rules(&st.svc, &auth(&st, &h), "rest", None))
}

async fn demo_requests(State(st): State<Arc<WebState>>, h: HeaderMap) -> Html<String> {
    Html(pages_admin::page_demo_requests(&auth(&st, &h)))
}
async fn demo_srs(State(st): State<Arc<WebState>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Html<String> {
    Html(pages_admin::page_demo_srs(&st.svc, &auth(&st, &h), p.get("q").map(|s| s.as_str()).unwrap_or("")))
}
async fn demo_reproject(State(st): State<Arc<WebState>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Html<String> {
    Html(pages_admin::page_demo_reproject(
        &st.svc, &auth(&st, &h),
        p.get("src").map(|s| s.as_str()).unwrap_or("EPSG:4326"),
        p.get("dst").map(|s| s.as_str()).unwrap_or("EPSG:3857"),
        p.get("x").map(|s| s.as_str()).unwrap_or("100.5018"),
        p.get("y").map(|s| s.as_str()).unwrap_or("13.7563"),
    ))
}

#[allow(dead_code)]
fn _keep_status() { let _ = StatusCode::OK; }
