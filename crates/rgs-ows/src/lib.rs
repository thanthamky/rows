pub mod context;
pub mod csw;
pub mod wcs;
pub mod wfs;
pub mod wms;
pub mod wps;

pub use context::{ows_exception_xml, query_param, AppServices, OwsError};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use std::collections::BTreeMap;
use std::sync::Arc;

pub fn ows_router(services: Arc<AppServices>) -> Router {
    Router::new()
        .route("/wms", get(wms_get).post(wms_post))
        .route("/wfs", get(wfs_get).post(wfs_post))
        .route("/wcs", get(wcs_get).post(wcs_post))
        .route("/csw", get(csw_get).post(csw_post))
        .route("/wps", get(wps_get).post(wps_post))
        .route("/ows", get(ows_dispatch_get).post(ows_dispatch_post))
        .route("/{workspace}/wms", get(ws_wms_get).post(ws_wms_post))
        .route("/{workspace}/wfs", get(ws_wfs_get).post(ws_wfs_post))
        .route("/{workspace}/wcs", get(ws_wcs_get).post(ws_wcs_post))
        .route("/{workspace}/csw", get(ws_csw_get).post(ws_csw_post))
        .route("/{workspace}/wps", get(ws_wps_get).post(ws_wps_post))
        .route("/{workspace}/ows", get(ws_ows_dispatch_get).post(ws_ows_dispatch_post))
        .route("/wms/reflect", get(wms_get))
        .route("/{workspace}/wms/reflect", get(ws_wms_get))
        .with_state(services)
}

async fn ows_dispatch_get(
    State(svc): State<Arc<AppServices>>,
    headers: HeaderMap,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    dispatch_ows(svc, None, headers, params, None).await
}

async fn ws_ows_dispatch_get(
    State(svc): State<Arc<AppServices>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(params): Query<BTreeMap<String, String>>,
) -> Response {
    dispatch_ows(svc, Some(ws), headers, params, None).await
}

async fn ows_dispatch_post(
    State(svc): State<Arc<AppServices>>,
    headers: HeaderMap,
    Query(params): Query<BTreeMap<String, String>>,
    body: Bytes,
) -> Response {
    dispatch_ows(svc, None, headers, params, Some(body)).await
}

async fn ws_ows_dispatch_post(
    State(svc): State<Arc<AppServices>>,
    Path(ws): Path<String>,
    headers: HeaderMap,
    Query(params): Query<BTreeMap<String, String>>,
    body: Bytes,
) -> Response {
    dispatch_ows(svc, Some(ws), headers, params, Some(body)).await
}

async fn dispatch_ows(
    svc: Arc<AppServices>,
    ws: Option<String>,
    headers: HeaderMap,
    params: BTreeMap<String, String>,
    body: Option<Bytes>,
) -> Response {
    let mut service = query_param(&params, "service").unwrap_or("").to_uppercase();
    if service.is_empty() {
        if let Some(ref b) = body {
            let txt = String::from_utf8_lossy(b);
            if let Some(idx) = txt.find("service=\"") {
                let tail = &txt[idx + 9..];
                if let Some(end) = tail.find('"') {
                    service = tail[..end].to_uppercase();
                }
            } else if txt.contains("Transaction") || txt.contains("GetFeature") || txt.contains("DescribeFeatureType") {
                service = "WFS".into();
            } else if txt.contains("GetCoverage") || txt.contains("DescribeCoverage") {
                service = "WCS".into();
            } else if txt.contains("GetRecords") || txt.contains("GetRecordById") {
                service = "CSW".into();
            } else if txt.contains("Execute") || txt.contains("DescribeProcess") {
                service = "WPS".into();
            } else if txt.contains("GetMap") {
                service = "WMS".into();
            }
        }
    }
    match service.as_str() {
        "WMS" => wms::handle_wms(svc, ws, headers, params, body).await,
        "WFS" => wfs::handle_wfs(svc, ws, headers, params, body).await,
        "WCS" => wcs::handle_wcs(svc, ws, headers, params, body).await,
        "CSW" => csw::handle_csw(svc, ws, headers, params, body).await,
        "WPS" => wps::handle_wps(svc, ws, headers, params, body).await,
        _ => (
            StatusCode::BAD_REQUEST,
            [(axum::http::header::CONTENT_TYPE, "application/xml")],
            ows_exception_xml("1.1.0", "MissingParameterValue", "service", "Missing or unsupported SERVICE parameter"),
        )
            .into_response(),
    }
}

async fn wms_get(State(s): State<Arc<AppServices>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    wms::handle_wms(s, None, h, p, None).await
}
async fn wms_post(State(s): State<Arc<AppServices>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>, b: Bytes) -> Response {
    wms::handle_wms(s, None, h, p, Some(b)).await
}
async fn ws_wms_get(State(s): State<Arc<AppServices>>, Path(ws): Path<String>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    wms::handle_wms(s, Some(ws), h, p, None).await
}
async fn ws_wms_post(State(s): State<Arc<AppServices>>, Path(ws): Path<String>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>, b: Bytes) -> Response {
    wms::handle_wms(s, Some(ws), h, p, Some(b)).await
}

async fn wfs_get(State(s): State<Arc<AppServices>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    wfs::handle_wfs(s, None, h, p, None).await
}
async fn wfs_post(State(s): State<Arc<AppServices>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>, b: Bytes) -> Response {
    wfs::handle_wfs(s, None, h, p, Some(b)).await
}
async fn ws_wfs_get(State(s): State<Arc<AppServices>>, Path(ws): Path<String>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    wfs::handle_wfs(s, Some(ws), h, p, None).await
}
async fn ws_wfs_post(State(s): State<Arc<AppServices>>, Path(ws): Path<String>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>, b: Bytes) -> Response {
    wfs::handle_wfs(s, Some(ws), h, p, Some(b)).await
}

async fn wcs_get(State(s): State<Arc<AppServices>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    wcs::handle_wcs(s, None, h, p, None).await
}
async fn wcs_post(State(s): State<Arc<AppServices>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>, b: Bytes) -> Response {
    wcs::handle_wcs(s, None, h, p, Some(b)).await
}
async fn ws_wcs_get(State(s): State<Arc<AppServices>>, Path(ws): Path<String>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    wcs::handle_wcs(s, Some(ws), h, p, None).await
}
async fn ws_wcs_post(State(s): State<Arc<AppServices>>, Path(ws): Path<String>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>, b: Bytes) -> Response {
    wcs::handle_wcs(s, Some(ws), h, p, Some(b)).await
}

async fn csw_get(State(s): State<Arc<AppServices>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    csw::handle_csw(s, None, h, p, None).await
}
async fn csw_post(State(s): State<Arc<AppServices>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>, b: Bytes) -> Response {
    csw::handle_csw(s, None, h, p, Some(b)).await
}
async fn ws_csw_get(State(s): State<Arc<AppServices>>, Path(ws): Path<String>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    csw::handle_csw(s, Some(ws), h, p, None).await
}
async fn ws_csw_post(State(s): State<Arc<AppServices>>, Path(ws): Path<String>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>, b: Bytes) -> Response {
    csw::handle_csw(s, Some(ws), h, p, Some(b)).await
}

async fn wps_get(State(s): State<Arc<AppServices>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    wps::handle_wps(s, None, h, p, None).await
}
async fn wps_post(State(s): State<Arc<AppServices>>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>, b: Bytes) -> Response {
    wps::handle_wps(s, None, h, p, Some(b)).await
}
async fn ws_wps_get(State(s): State<Arc<AppServices>>, Path(ws): Path<String>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>) -> Response {
    wps::handle_wps(s, Some(ws), h, p, None).await
}
async fn ws_wps_post(State(s): State<Arc<AppServices>>, Path(ws): Path<String>, h: HeaderMap, Query(p): Query<BTreeMap<String, String>>, b: Bytes) -> Response {
    wps::handle_wps(s, Some(ws), h, p, Some(b)).await
}

#[allow(dead_code)]
fn _keep_post() {
    let _ = post(ows_dispatch_post);
}
