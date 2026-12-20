use axum::{
    extract::DefaultBodyLimit,
    http::{header, StatusCode},
    response::{IntoResponse, Redirect, Response},
    routing::get,
    Json, Router,
};
use rgs_gwc::{gwc_router, GwcManager};
use rgs_ogcapi::ogcapi_router;
use rgs_ows::{ows_router, AppServices};
use rgs_rest::rest_router;
use rgs_web::web_router;
use std::sync::Arc;
use std::time::Duration;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{Any, CorsLayer};
use tower_http::timeout::TimeoutLayer;

pub fn resolve_instance_id() -> String {
    std::env::var("RGS_INSTANCE_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| "local".to_string())
}

pub fn build_app(svc: Arc<AppServices>, gwc: Arc<GwcManager>, context_path: &str) -> Router {
    let instance_id = Arc::new(resolve_instance_id());
    let instance_header = axum::http::HeaderValue::from_str(&instance_id)
        .unwrap_or_else(|_| axum::http::HeaderValue::from_static("local"));
    let metrics_svc_inner = svc.clone();
    let metrics_gwc_inner = gwc.clone();
    let metrics_inner = move || {
        let s = metrics_svc_inner.clone();
        let g = metrics_gwc_inner.clone();
        async move { prometheus_metrics(&s, &g) }
    };
    let h_svc_inner = svc.clone();
    let h_inst_inner = instance_id.clone();
    let health_inner = move || {
        let s = h_svc_inner.clone();
        let id = h_inst_inner.clone();
        async move { healthz_with(&s, &id) }
    };
    let r_svc_inner = svc.clone();
    let r_inst_inner = instance_id.clone();
    let ready_inner = move || {
        let s = r_svc_inner.clone();
        let id = r_inst_inner.clone();
        async move { healthz_with(&s, &id) }
    };

    let rest_publish = Router::new()
        .route("/rest/publish", axum::routing::post(rgs_web::publish::rest_publish_handler))
        .with_state((svc.clone(), gwc.clone()));

    let app_inner = Router::new()
        .merge(ows_router(svc.clone()))
        .merge(gwc_router(gwc.clone()))
        .merge(ogcapi_router(svc.clone(), gwc.clone()))
        .merge(rest_router(svc.clone(), gwc.clone()))
        .merge(rest_publish)
        .merge(web_router(svc.clone(), gwc.clone()))
        .route("/healthz", get(health_inner))
        .route("/readyz", get(ready_inner))
        .route("/favicon.ico", get(favicon))
        .route("/metrics", get(metrics_inner));

    let root_svc = svc.clone();
    let root_redirect = move |headers: axum::http::HeaderMap| {
        let s = root_svc.clone();
        async move {
            let pfx = s.effective_prefix(&headers);
            Redirect::temporary(&format!("{pfx}/web/"))
        }
    };

    let mut root = Router::new().route("/", get(root_redirect));

    if context_path.is_empty() || context_path == "/" {
        root = root.merge(app_inner);
    } else {
        let metrics_svc = svc.clone();
        let metrics_gwc = gwc.clone();
        let metrics_handler = move || {
            let s = metrics_svc.clone();
            let g = metrics_gwc.clone();
            async move { prometheus_metrics(&s, &g) }
        };
        let h_svc = svc.clone();
        let h_inst = instance_id.clone();
        let health_handler = move || {
            let s = h_svc.clone();
            let id = h_inst.clone();
            async move { healthz_with(&s, &id) }
        };
        let r_svc = svc.clone();
        let r_inst = instance_id.clone();
        let ready_handler = move || {
            let s = r_svc.clone();
            let id = r_inst.clone();
            async move { healthz_with(&s, &id) }
        };
        let norm = format!("/{}", context_path.trim_matches('/'));
        root = root
            .route("/healthz", get(health_handler))
            .route("/readyz", get(ready_handler))
            .route("/favicon.ico", get(favicon))
            .route("/metrics", get(metrics_handler))
            .nest(&norm, app_inner);
    }

    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    let metrics_svc_mw = svc.clone();
    let max_upload_mb: usize = std::env::var("RGS_MAX_UPLOAD_MB")
        .ok()
        .or_else(|| std::env::var("GEOSERVER_MAX_UPLOAD_MB").ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(500);
    let max_upload_bytes = max_upload_mb.max(1) * 1024 * 1024;
    let app = root
        .layer(axum::middleware::from_fn(move |req: axum::extract::Request, next: axum::middleware::Next| {
            let s = metrics_svc_mw.clone();
            let inst_hdr = instance_header.clone();
            async move {
                let path = req.uri().path().to_string();
                let t0 = std::time::Instant::now();
                let mut resp = next.run(req).await;
                let ms = t0.elapsed().as_millis() as u64;
                let code = resp.status().as_u16();
                if path.contains("/rest/") || path.ends_with("/rest") {
                    s.stats.record("REST", code, ms);
                } else if path.contains("/gwc/") {
                    s.stats.record("WMTS/GWC", code, ms);
                } else if path.contains("/ogc/") || path.ends_with("/ogc") {
                    s.stats.record("OGCAPI", code, ms);
                }
                resp.headers_mut().insert(
                    axum::http::header::HeaderName::from_static("x-rgs-instance"),
                    inst_hdr,
                );
                resp
            }
        }))
        .layer(DefaultBodyLimit::max(max_upload_bytes))
        .layer(TimeoutLayer::with_status_code(StatusCode::REQUEST_TIMEOUT, Duration::from_secs(120)))
        .layer(CompressionLayer::new())
        .layer(cors);
    app
}

fn healthz_with(svc: &AppServices, instance_id: &str) -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "status": "ok",
            "service": "rustgeoserver",
            "instance": instance_id,
            "catalog_rev": svc.catalog.revision()
        })),
    )
}

async fn favicon() -> impl IntoResponse {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=604800, immutable"),
        ],
        rgs_web::FAVICON_32_PNG,
    )
}

fn prometheus_metrics(svc: &AppServices, gwc: &GwcManager) -> Response {
    let total = svc.stats.total_requests.load(std::sync::atomic::Ordering::Relaxed);
    let errors = svc.stats.total_errors.load(std::sync::atomic::Ordering::Relaxed);
    let (hits, misses, files, bytes) = gwc.cache_stats();
    let layers = svc.catalog.read(|d| d.layers.len());
    let cat_rev = svc.catalog.revision();
    let text = format!(
        "# HELP rustgeoserver_requests_total Total OGC/API requests handled\n\
         # TYPE rustgeoserver_requests_total counter\n\
         rustgeoserver_requests_total {total}\n\
         # HELP rustgeoserver_errors_total Total error responses\n\
         # TYPE rustgeoserver_errors_total counter\n\
         rustgeoserver_errors_total {errors}\n\
         # HELP rustgeoserver_layers_count Published catalog layers\n\
         # TYPE rustgeoserver_layers_count gauge\n\
         rustgeoserver_layers_count {layers}\n\
         # HELP rustgeoserver_cluster_catalog_rev Local catalog revision counter\n\
         # TYPE rustgeoserver_cluster_catalog_rev counter\n\
         rustgeoserver_cluster_catalog_rev {cat_rev}\n\
         # HELP rustgeoserver_gwc_hits_total Tile cache hits\n\
         # TYPE rustgeoserver_gwc_hits_total counter\n\
         rustgeoserver_gwc_hits_total {hits}\n\
         # HELP rustgeoserver_gwc_misses_total Tile cache misses\n\
         # TYPE rustgeoserver_gwc_misses_total counter\n\
         rustgeoserver_gwc_misses_total {misses}\n\
         # HELP rustgeoserver_gwc_cached_tiles Cached tile files on disk\n\
         # TYPE rustgeoserver_gwc_cached_tiles gauge\n\
         rustgeoserver_gwc_cached_tiles {files}\n\
         # HELP rustgeoserver_gwc_cached_bytes Cached tile bytes on disk\n\
         # TYPE rustgeoserver_gwc_cached_bytes gauge\n\
         rustgeoserver_gwc_cached_bytes {bytes}\n"
    );
    (StatusCode::OK, [(header::CONTENT_TYPE, "text/plain; version=0.0.4")], text).into_response()
}
