use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use http_body_util::BodyExt;
use rgs_core::{Catalog, CrsRegistry, LogBuffer, RequestStats};
use rgs_gwc::GwcManager;
use rgs_ows::AppServices;
use rgs_security::SecurityManager;
use rgs_server::build_app;
use rgs_store::StoreManager;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use tower::ServiceExt;

fn setup_app() -> (axum::Router, tempfile::TempDir, tempfile::TempDir) {
    let data_tmp = tempfile::tempdir().unwrap();
    let cache_tmp = tempfile::tempdir().unwrap();
    let sample = Path::new("/home/geo/rustgeoserver/sample_data");
    let status = Command::new("cp")
        .args(["-r", &format!("{}/.", sample.display()), &format!("{}", data_tmp.path().display())])
        .status()
        .expect("cp sample_data");
    assert!(status.success());

    let crs = Arc::new(CrsRegistry::new());
    let catalog = Arc::new(Catalog::load_or_init(data_tmp.path()).unwrap());
    let security = Arc::new(SecurityManager::load_or_init(data_tmp.path(), "admin", "geoserver").unwrap());
    let stores = Arc::new(StoreManager::new(catalog.clone(), crs.clone()));
    let logs = Arc::new(LogBuffer::new(200));
    let stats = Arc::new(RequestStats::new());
    let svc = Arc::new(AppServices::new(
        catalog,
        security,
        stores,
        crs,
        logs,
        stats,
        cache_tmp.path().to_path_buf(),
        "".into(),
    ));
    let gwc = Arc::new(GwcManager::new(svc.clone()));
    let app = build_app(svc, gwc, "");
    (app, data_tmp, cache_tmp)
}

fn basic_auth(user: &str, pass: &str) -> String {
    format!("Basic {}", B64.encode(format!("{user}:{pass}")))
}

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, headers, bytes)
}

async fn get(app: &axum::Router, uri: &str) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    send(app, Request::builder().uri(uri).body(Body::empty()).unwrap()).await
}

async fn get_auth(app: &axum::Router, uri: &str, auth: &str) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    send(
        app,
        Request::builder()
            .uri(uri)
            .header(header::AUTHORIZATION, auth)
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

#[tokio::test]
async fn test_health_metrics_and_root_redirect() {
    let (app, _d, _c) = setup_app();
    let (st, _, body) = get(&app, "/healthz").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("\"ok\""));

    let (st, hdr, _) = get(&app, "/").await;
    assert!(st.is_redirection());
    assert_eq!(hdr.get(header::LOCATION).unwrap(), "/web/");

    let (st, _, body) = get(&app, "/metrics").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("rustgeoserver_layers_count"));

    for icon_path in [
        "/favicon.ico",
        "/web/static/icon.png",
        "/web/static/favicon.png",
        "/web/static/apple-touch-icon.png",
    ] {
        let (st, hdr, body) = get(&app, icon_path).await;
        assert_eq!(st, StatusCode::OK, "icon failed: {icon_path}");
        assert_eq!(hdr.get(header::CONTENT_TYPE).unwrap(), "image/png");
        assert!(body.starts_with(b"\x89PNG"), "not PNG: {icon_path}");
    }
}

#[tokio::test]
async fn test_wms_full_pipeline() {
    let (app, _d, _c) = setup_app();
    // Capabilities 1.3.0 & 1.1.1 & workspace virtual endpoint
    let (st, _, body) = get(&app, "/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities").await;
    assert_eq!(st, StatusCode::OK);
    let txt = String::from_utf8_lossy(&body);
    assert!(txt.contains("WMS_Capabilities") && txt.contains("topp:states"));

    let (st, _, body) = get(&app, "/topp/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetCapabilities").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("WMT_MS_Capabilities"));

    // GetMap PNG, JPEG, SVG, GeoJSON on real shapefile (topp:states)
    let (st, hdr, body) = get(&app, "/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=topp:states&SRS=EPSG:4326&BBOX=-125,24,-66,50&WIDTH=256&HEIGHT=160&FORMAT=image/png").await;
    assert_eq!(st, StatusCode::OK, "body={}", String::from_utf8_lossy(&body));
    assert!(hdr.get(header::CONTENT_TYPE).unwrap().to_str().unwrap().contains("image/png"));
    assert!(body.starts_with(b"\x89PNG"));

    let (st, _, body) = get(&app, "/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=topp:states&SRS=EPSG:3857&BBOX=-14000000,2800000,-7300000,6400000&WIDTH=256&HEIGHT=160&FORMAT=image/jpeg&CQL_FILTER=STATE_NAME='Texas'").await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.starts_with(&[0xFF, 0xD8]));

    let (st, _, body) = get(&app, "/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=topp:states&SRS=EPSG:4326&BBOX=-125,24,-66,50&WIDTH=200&HEIGHT=120&FORMAT=image/svg%2Bxml").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("<svg"));

    // GetMap on real GeoTIFF raster (sf:sfdem in EPSG:26713!) & ImageMosaic (nurc:mosaic in EPSG:3857!)
    let (st, _, body) = get(&app, "/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=sf:sfdem&SRS=EPSG:26713&BBOX=589980,4913700,609000,4928010&WIDTH=200&HEIGHT=150&FORMAT=image/png").await;
    assert_eq!(st, StatusCode::OK, "sfdem failed: {}", String::from_utf8_lossy(&body));
    assert!(body.starts_with(b"\x89PNG"));

    let (st, _, body) = get(&app, "/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=nurc:mosaic&SRS=EPSG:3857&BBOX=706433,4368478,2318785,5875628&WIDTH=256&HEIGHT=192&FORMAT=image/png").await;
    assert_eq!(st, StatusCode::OK, "mosaic 3857 failed: {}", String::from_utf8_lossy(&body));
    assert!(body.starts_with(b"\x89PNG") && body.len() > 20_000, "mosaic 3857 looks blank ({} bytes)", body.len());

    // LayerGroup rendering (tasmania)
    let (st, _, body) = get(&app, "/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=tasmania&SRS=EPSG:4326&BBOX=144,-44,149,-40&WIDTH=200&HEIGHT=200&FORMAT=image/png").await;
    assert_eq!(st, StatusCode::OK, "tasmania failed: {}", String::from_utf8_lossy(&body));
    assert!(body.starts_with(b"\x89PNG"));

    // GetFeatureInfo JSON & HTML & LegendGraphic
    let (st, _, body) = get(&app, "/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetFeatureInfo&LAYERS=topp:states&QUERY_LAYERS=topp:states&SRS=EPSG:4326&BBOX=-105,28,-94,36&WIDTH=200&HEIGHT=200&X=100&Y=100&INFO_FORMAT=application/json").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("Texas"));

    let (st, _, body) = get(&app, "/wms?SERVICE=WMS&REQUEST=GetLegendGraphic&LAYER=topp:states&FORMAT=image/png").await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.starts_with(b"\x89PNG"));

    // OpenLayers 10 offline static bundle + popup preview
    let (st, hdr, body) = get(&app, "/web/static/ol.js").await;
    assert_eq!(st, StatusCode::OK);
    assert!(hdr.get(header::CONTENT_TYPE).unwrap().to_str().unwrap().contains("javascript"));
    assert!(body.len() > 500_000);

    let (st, _, body) = get(&app, "/web/static/ol.css").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains(".ol-viewport"));

    let (st, _, body) = get(&app, "/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=topp:states&SRS=EPSG:4326&BBOX=-125,24,-66,50&WIDTH=640&HEIGHT=400&FORMAT=application/openlayers").await;
    assert_eq!(st, StatusCode::OK);
    let ol_html = String::from_utf8_lossy(&body);
    assert!(ol_html.contains("/web/static/ol.js") && ol_html.contains("#ffffff"));
    // Ensure popup DOM elements are captured before ol.Overlay detaches them.
    let cap_pos = ol_html.find("const popupClose = document.getElementById('popup-close')").expect("capture popup-close");
    let ov_pos = ol_html.find("new ol.Overlay(").expect("ol.Overlay");
    assert!(cap_pos < ov_pos, "popup-close must be captured before new ol.Overlay()");
}

#[tokio::test]
async fn test_wfs_wcs_csw_wps_and_exports() {
    let (app, _d, _c) = setup_app();
    // WFS Capabilities & DescribeFeatureType
    let (st, _, body) = get(&app, "/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetCapabilities").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("topp:states"));

    let (st, _, body) = get(&app, "/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=DescribeFeatureType&typeNames=topp:states&outputFormat=application/json").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("STATE_NAME"));

    // WFS GetFeature: GeoJSON + CQL + hits + CSV + SHAPE-ZIP + GPKG + KML
    let (st, _, body) = get(&app, "/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames=topp:states&outputFormat=application/json&cql_filter=PERSONS%20%3E%2015000000").await;
    assert_eq!(st, StatusCode::OK);
    let gj: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(gj["features"].as_array().unwrap().len() >= 2);

    let (st, _, body) = get(&app, "/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames=topp:states&resultType=hits").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("numberMatched=\"49\""));

    let (st, _, body) = get(&app, "/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames=topp:states&outputFormat=csv&count=3").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("STATE_NAME"));

    let (st, _, body) = get(&app, "/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames=topp:states&outputFormat=SHAPE-ZIP&count=3").await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.starts_with(b"PK"));

    let (st, _, body) = get(&app, "/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames=topp:states&outputFormat=GPKG&count=3").await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.starts_with(b"SQLite format 3"));

    // WCS 2.0.1
    let (st, _, body) = get(&app, "/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCapabilities").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("sf__sfdem"));

    let (st, _, body) = get(&app, "/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCoverage&coverageId=sf__sfdem&format=image/tiff").await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.starts_with(b"II*\x00") || body.starts_with(b"MM\x00*"));

    // CSW & WPS
    let (st, _, body) = get(&app, "/csw?SERVICE=CSW&REQUEST=GetRecords").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("topp:states"));

    let (st, _, body) = get(&app, "/wps?SERVICE=WPS&REQUEST=Execute&identifier=vec:Centroid&datainputs=geom=POLYGON((0%200,10%200,10%2010,0%2010,0%200))").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("POINT (5 5)"));
}

#[tokio::test]
async fn test_gwc_tiles_mvt_and_cache_hit() {
    let (app, _d, _c) = setup_app();
    let (st, _, body) = get(&app, "/gwc/service/wmts?SERVICE=WMTS&REQUEST=GetCapabilities").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("WebMercatorQuad"));

    // First XYZ tile request -> MISS
    let (st, hdr1, body1) = get(&app, "/gwc/service/xyz/topp:states/0/0/0.png").await;
    assert_eq!(st, StatusCode::OK);
    assert!(body1.starts_with(b"\x89PNG"));
    assert_eq!(hdr1.get("geowebcache-cache-result").unwrap(), "MISS");

    // Second XYZ tile request -> HIT!
    let (st, hdr2, body2) = get(&app, "/gwc/service/xyz/topp:states/0/0/0.png").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdr2.get("geowebcache-cache-result").unwrap(), "HIT");
    assert_eq!(body1, body2);

    // Real Mapbox Vector Tile (.pbf)
    let (st, hdr_mvt, body_mvt) = get(&app, "/gwc/service/xyz/topp:states/2/0/1.pbf").await;
    assert_eq!(st, StatusCode::OK);
    assert!(hdr_mvt.get(header::CONTENT_TYPE).unwrap().to_str().unwrap().contains("mapbox-vector-tile"));
    assert!(!body_mvt.is_empty());
}

#[tokio::test]
async fn test_ogc_apis() {
    let (app, _d, _c) = setup_app();
    for path in [
        "/ogc",
        "/ogc/features/v1",
        "/ogc/features/v1/conformance",
        "/ogc/features/v1/api",
        "/ogc/features/v1/collections",
        "/ogc/features/v1/collections/topp:states/queryables",
        "/ogc/features/v1/collections/topp:states/items?limit=5",
        "/ogc/tiles/v1/collections",
        "/ogc/coverages/v1/collections",
        "/ogc/maps/v1/collections",
        "/ogc/styles/v1/styles",
    ] {
        let (st, _, _) = get(&app, path).await;
        assert_eq!(st, StatusCode::OK, "failed GET {path}");
    }
}

#[tokio::test]
async fn test_rest_auth_crud_upload_and_path_traversal() {
    let (app, _d, _c) = setup_app();
    let admin = basic_auth("admin", "geoserver");

    // Anonymous must get 401 on REST
    let (st, _, _) = get(&app, "/rest/workspaces").await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Admin succeeds
    let (st, _, body) = get_auth(&app, "/rest/workspaces", &admin).await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("topp"));

    // Create workspace + upload GeoJSON + query it via WFS + WFS-T Insert + OGC API CRUD!
    let (st, _, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/rest/workspaces")
            .header(header::AUTHORIZATION, &admin)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"workspace":{"name":"testws","uri":"http://test.local/ws"}}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let gj = r#"{"type":"FeatureCollection","features":[{"type":"Feature","id":"poi.1","geometry":{"type":"Point","coordinates":[100.5,13.75]},"properties":{"name":"Bangkok"}}]}"#;
    let (st, _, _) = send(
        &app,
        Request::builder()
            .method("PUT")
            .uri("/rest/workspaces/testws/datastores/mypoi/file.geojson")
            .header(header::AUTHORIZATION, &admin)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(gj))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    // Query uploaded GeoJSON layer via WFS
    let (st, _, body) = get(&app, "/wfs?SERVICE=WFS&REQUEST=GetFeature&typeNames=testws:mypoi&outputFormat=application/json").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("Bangkok"));

    // WFS-T Insert into uploaded writable GeoJSON store
    let wfxt = r#"<wfs:Transaction service="WFS" version="2.0.0" xmlns:wfs="http://www.opengis.net/wfs/2.0" xmlns:gml="http://www.opengis.net/gml/3.2">
      <wfs:Insert>
        <testws:mypoi>
          <name>ChiangMai</name>
          <geometry><gml:Point><gml:pos>98.98 18.78</gml:pos></gml:Point></geometry>
        </testws:mypoi>
      </wfs:Insert>
    </wfs:Transaction>"#;
    let (st, _, body) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/wfs")
            .header(header::AUTHORIZATION, &admin)
            .header(header::CONTENT_TYPE, "application/xml")
            .body(Body::from(wfxt))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    assert!(String::from_utf8_lossy(&body).contains("<wfs:totalInserted>1</wfs:totalInserted>"));

    // Verify inserted feature persists via OGC API Features
    let (st, _, body) = get(&app, "/ogc/features/v1/collections/testws:mypoi/items").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("ChiangMai"));

    // Path traversal blocked!
    let (st, _, _) = get_auth(&app, "/rest/resource/..%2F..%2Fetc%2Fpasswd", &admin).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_web_ui_login_and_all_admin_pages() {
    let (app, _d, _c) = setup_app();
    // Form login
    let (st, hdr, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/j_spring_security_check")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("username=admin&password=geoserver"))
            .unwrap(),
    )
    .await;
    assert!(st.is_redirection());
    let set_cookie = hdr.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    let cookie = set_cookie.split(';').next().unwrap().to_string();

    for path in [
        "/web/",
        "/web/status",
        "/web/system-status",
        "/web/logs",
        "/web/contact",
        "/web/preview",
        "/web/preview?layer=topp:states",
        "/web/workspaces",
        "/web/stores",
        "/web/layers",
        "/web/layergroups",
        "/web/styles",
        "/web/upload",
        "/web/services/wms",
        "/web/services/wfs",
        "/web/services/wcs",
        "/web/services/wmts",
        "/web/services/csw",
        "/web/services/wps",
        "/web/services/ogcapi",
        "/web/gwc/layers",
        "/web/gwc/gridsets",
        "/web/settings/global",
        "/web/security/settings",
        "/web/security/users",
        "/web/security/roles",
        "/web/security/data",
        "/web/security/services",
        "/web/security/rest",
        "/web/demos/requests",
        "/web/demos/srs",
        "/web/demos/reproject",
    ] {
        let (st, _, body) = send(
            &app,
            Request::builder()
                .uri(path)
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "Web UI page failed: {path}");
        let html = String::from_utf8_lossy(&body);
        assert!(html.contains("ROWS"), "Missing layout on {path}");
        assert!(
            html.contains("gs-user-badge") && html.contains("<span>admin</span>"),
            "Lost session on {path}"
        );
        if path == "/web/" {
            assert!(html.contains("Layers &amp; Stores Breakdown"), "Missing Layers & Stores widget");
            assert!(html.contains("API Calling Metrics"), "Missing API metrics widget");
            assert!(html.contains("Recent Changes History"), "Missing Changes history widget");
            assert!(html.contains("System Health &amp; Quick Preview"), "Missing System health widget");
            assert!(html.contains(r#"id="themeToggle""#), "Missing theme toggle button");
            assert!(html.contains("data-theme"), "Missing dark/light theme support");
        }
        if path == "/web/styles" {
            assert!(html.contains("legend-swatch-box"), "Missing Legend column swatch");
            assert!(html.contains("loadStyleFile"), "Missing SLD file upload handler");
            assert!(
                html.contains("/wms?SERVICE=WMS&REQUEST=GetLegendGraphic&FORMAT=image/png&STYLE="),
                "Missing rendered legend graphic img URL"
            );
            assert!(html.contains("pagination-bar"), "Missing pagination on styles page");
        }
        if path == "/web/preview?layer=topp:states" {
            let cap_pos = html.find("const popupClose = document.getElementById('olPopupClose')").expect("capture popupClose");
            let ov_pos = html.find("new ol.Overlay(").expect("ol.Overlay");
            assert!(cap_pos < ov_pos, "popupClose must be captured before new ol.Overlay()");
            assert!(html.contains(r#"id="gsBackBtn""#), "Missing back button on layer preview");
            assert!(html.contains("Back to Layer Preview"), "Missing Back to Layer Preview label");
            assert!(html.contains("gs-breadcrumbs"), "Missing breadcrumb nav");
            assert!(html.contains(r#"<a href="/web/preview">Layer Preview</a>"#), "Missing Layer Preview breadcrumb link");
            assert!(html.contains(r#"id="toggleOverlay""#) && html.contains(r#"id="toggleOsm""#), "Missing overlay/OSM toggle switches");
            assert!(html.contains("ol.source.OSM"), "Missing OSM basemap source");
        }
    }

    // Verify pagination & search/workspace/type filters on spatial data tabs
    let (st, _, body) = send(
        &app,
        Request::builder()
            .uri("/web/layers?page=2&size=10")
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let layers_p2 = String::from_utf8_lossy(&body);
    assert!(layers_p2.contains("Page 2 /"), "Expected page 2 on /web/layers: {layers_p2}");

    let (st, _, body) = send(
        &app,
        Request::builder()
            .uri("/web/layers?ws=topp&type=VECTOR&q=states")
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let layers_flt = String::from_utf8_lossy(&body);
    assert!(layers_flt.contains("topp:states"), "Filter should match topp:states");
    assert!(!layers_flt.contains("sf:sfdem"), "Filter should exclude sf:sfdem");

    let (st, _, body) = send(
        &app,
        Request::builder()
            .uri("/web/preview?ws=sf&type=RASTER&q=sfdem")
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let prev_flt = String::from_utf8_lossy(&body);
    assert!(prev_flt.contains("sf:sfdem"), "Preview filter should match sf:sfdem");
    assert!(!prev_flt.contains("topp:states"), "Preview filter should exclude topp:states");
}

#[tokio::test]
async fn test_reverse_proxy_prefix_headers() {
    let (app, _d, _c) = setup_app();
    // WMS GetCapabilities respects X-Forwarded-Prefix + X-Forwarded-Host + X-Forwarded-Proto
    let (st, _, body) = send(
        &app,
        Request::builder()
            .uri("/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities")
            .header("x-forwarded-proto", "https")
            .header("x-forwarded-host", "maps.example.com")
            .header("x-forwarded-prefix", "/mymapservice")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let xml = String::from_utf8_lossy(&body);
    assert!(xml.contains("https://maps.example.com/mymapservice/wms?"), "missing proxied OnlineResource: {}", &xml[..500.min(xml.len())]);

    // Web UI rewrites internal links, OL assets, and login form action
    let (st, _, body) = send(
        &app,
        Request::builder()
            .uri("/web/preview?layer=topp:states")
            .header("x-forwarded-prefix", "/mymapservice")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains(r#"src="/mymapservice/web/static/ol.js""#), "ol.js not prefixed");
    assert!(html.contains(r#"href="/mymapservice/web/static/ol.css""#), "ol.css not prefixed");
    assert!(html.contains(r#"src="/mymapservice/web/static/icon.png""#), "icon.png not prefixed");
    assert!(html.contains(r#"href="/mymapservice/web/static/favicon.png""#), "favicon.png not prefixed");
    assert!(html.contains(r#"href="/mymapservice/web/preview""#), "back/breadcrumb preview link not prefixed");
    assert!(html.contains("url: '/mymapservice/wms'"), "WMS OL url not prefixed");
    assert!(html.contains(r#"action="/mymapservice/j_spring_security_check""#), "login action not prefixed");

    // Styles page behind proxy rewrites filter form action, legend img URLs, and pagination links
    let (st, _, body) = send(
        &app,
        Request::builder()
            .uri("/web/styles")
            .header("x-forwarded-prefix", "/mymapservice")
            .header(header::AUTHORIZATION, basic_auth("admin", "geoserver"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let st_html = String::from_utf8_lossy(&body);
    assert!(st_html.contains(r#"action="/mymapservice/web/styles""#), "styles filter form action not prefixed");
    assert!(
        st_html.contains(r#"src="/mymapservice/wms?SERVICE=WMS&REQUEST=GetLegendGraphic"#),
        "styles legend img src not prefixed"
    );
    assert!(st_html.contains(r#"href="/mymapservice/web/styles?page=2"#), "styles pagination link not prefixed");

    // Login redirect & session cookie Path respect prefix
    let (st, hdr, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/j_spring_security_check")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header("x-forwarded-prefix", "/mymapservice")
            .body(Body::from("username=admin&password=geoserver"))
            .unwrap(),
    )
    .await;
    assert!(st.is_redirection());
    assert_eq!(hdr.get(header::LOCATION).unwrap(), "/mymapservice/web/");
    assert!(hdr.get(header::SET_COOKIE).unwrap().to_str().unwrap().contains("Path=/mymapservice/"));

    // Quick Publish page behind proxy rewrites form action and OL10 script
    let (st, _, body) = send(
        &app,
        Request::builder()
            .uri("/web/upload")
            .header("x-forwarded-prefix", "/mymapservice")
            .header(header::AUTHORIZATION, basic_auth("admin", "geoserver"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let qp_html = String::from_utf8_lossy(&body);
    assert!(qp_html.contains(r#"action="/mymapservice/web/upload""#), "quick publish form action not prefixed");
    assert!(qp_html.contains(r#"src="/mymapservice/web/static/ol.js""#), "quick publish ol.js not prefixed");
}

fn build_multipart(boundary: &str, fields: &[(&str, &str)], files: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (k, v) in fields {
        out.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
    }
    for (field, filename, bytes) in files {
        out.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n")
                .as_bytes(),
        );
        out.extend_from_slice(bytes);
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    out
}

#[tokio::test]
async fn test_quick_publish_multifile_custom_style_conflicts_and_rest() {
    let (app, _d, _c) = setup_app();
    let admin = basic_auth("admin", "geoserver");
    let b = "RgsTestBoundary98765";

    // 1. Anonymous REST /rest/publish must return 401
    let body_empty = build_multipart(b, &[], &[]);
    let (st, _, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/rest/publish")
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={b}"))
            .body(Body::from(body_empty))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // 2. Incomplete Shapefile (missing .dbf and .shx) must fail 400 and leave no broken entry
    let shp_bytes = std::fs::read("/home/geo/rustgeoserver/sample_data/data/shapefiles/states.shp").unwrap();
    let dbf_bytes = std::fs::read("/home/geo/rustgeoserver/sample_data/data/shapefiles/states.dbf").unwrap();
    let shx_bytes = std::fs::read("/home/geo/rustgeoserver/sample_data/data/shapefiles/states.shx").unwrap();
    let prj_bytes = std::fs::read("/home/geo/rustgeoserver/sample_data/data/shapefiles/states.prj").unwrap();
    let mp_bad = build_multipart(
        b,
        &[("workspace", "topp"), ("name", "bad_shp")],
        &[("files", "states.shp", &shp_bytes)],
    );
    let (st, _, body) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/web/upload")
            .header(header::AUTHORIZATION, &admin)
            .header(header::ACCEPT, "application/json")
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={b}"))
            .body(Body::from(mp_bad))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{}", String::from_utf8_lossy(&body));
    let err_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(err_json["error"].as_str().unwrap().contains(".dbf"), "expected missing .dbf message: {err_json}");

    // 3. Multi-file Shapefile upload with inline new workspace + metadata -> 200 OK & immediately live!
    let mp_shp = build_multipart(
        b,
        &[
            ("new_workspace", "qpws"),
            ("name", "us_states_qp"),
            ("title", "US States Quick"),
            ("abstract_text", "Uploaded as 4 separate shapefile sidecars"),
            ("keywords", "states, shapefile, quick"),
            ("style_mode", "auto"),
        ],
        &[
            ("files", "states.shp", &shp_bytes),
            ("files", "states.dbf", &dbf_bytes),
            ("files", "states.shx", &shx_bytes),
            ("files", "states.prj", &prj_bytes),
        ],
    );
    let (st, _, body) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/web/upload")
            .header(header::AUTHORIZATION, &admin)
            .header(header::ACCEPT, "application/json")
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={b}"))
            .body(Body::from(mp_shp))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let rep: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(rep["ok"], true);
    assert_eq!(rep["created_workspace"], true);
    assert_eq!(rep["store_type"], "Shapefile");
    assert_eq!(rep["layers"][0]["name"], "qpws:us_states_qp");
    assert_eq!(rep["layers"][0]["style"], "polygon");

    // Immediately serve via WMS GetMap, WFS GetFeature, and Web Layer Preview
    let (st, _, png) = get(&app, "/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=qpws:us_states_qp&SRS=EPSG:4326&BBOX=-125,24,-66,50&WIDTH=256&HEIGHT=160&FORMAT=image/png").await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&png));
    assert!(png.starts_with(b"\x89PNG"));

    let (st, _, gj) = get(&app, "/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames=qpws:us_states_qp&outputFormat=application/json&count=3").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&gj).contains("STATE_NAME"));

    let (st, _, prev) = get_auth(&app, "/web/preview?layer=qpws:us_states_qp", &admin).await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&prev).contains("qpws:us_states_qp"));

    // 4. Point GeoJSON upload with Quick Custom Style + conflict policy tests (fail / rename / overwrite)
    let pts = br#"{"type":"FeatureCollection","features":[{"type":"Feature","geometry":{"type":"Point","coordinates":[100.5,13.75]},"properties":{"name":"Bangkok"}},{"type":"Feature","geometry":{"type":"Point","coordinates":[98.98,18.78]},"properties":{"name":"ChiangMai"}}]}"#;
    let mp_pts = build_multipart(
        b,
        &[
            ("workspace", "qpws"),
            ("name", "thai_pts"),
            ("style_mode", "custom"),
            ("custom_fill", "#10b981"),
            ("custom_mark", "circle"),
            ("custom_mark_size", "12"),
            ("custom_label", "name"),
        ],
        &[("files", "thai_pts.geojson", pts)],
    );
    let (st, _, body) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/web/publish")
            .header(header::AUTHORIZATION, &admin)
            .header(header::ACCEPT, "application/json")
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={b}"))
            .body(Body::from(mp_pts))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    let pts_rep: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(pts_rep["created_style"], "qpws:thai_pts_style");
    assert_eq!(pts_rep["layers"][0]["style"], "qpws:thai_pts_style");

    let (st, _, png) = get(&app, "/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=qpws:thai_pts&SRS=EPSG:4326&BBOX=97,12,102,20&WIDTH=200&HEIGHT=200&FORMAT=image/png").await;
    assert_eq!(st, StatusCode::OK);
    assert!(png.starts_with(b"\x89PNG"));

    // Conflict = fail -> 409 Conflict
    let mp_fail = build_multipart(
        b,
        &[("workspace", "qpws"), ("name", "thai_pts"), ("conflict", "fail")],
        &[("files", "thai_pts.geojson", pts)],
    );
    let (st, _, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/rest/publish")
            .header(header::AUTHORIZATION, &admin)
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={b}"))
            .body(Body::from(mp_fail))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // Conflict = rename -> creates thai_pts_2
    let mp_ren = build_multipart(
        b,
        &[("workspace", "qpws"), ("name", "thai_pts"), ("conflict", "rename")],
        &[("files", "thai_pts.geojson", pts)],
    );
    let (st, _, body) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/rest/publish")
            .header(header::AUTHORIZATION, &admin)
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={b}"))
            .body(Body::from(mp_ren))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{}", String::from_utf8_lossy(&body));
    let ren_rep: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(ren_rep["layers"][0]["name"], "qpws:thai_pts_2");

    // 5. GeoTIFF upload via POST /rest/publish -> 201 Created, serves WMS PNG & overwrites cleanly
    let tif_bytes = std::fs::read("/home/geo/rustgeoserver/sample_data/data/sf/sfdem.tif").unwrap();
    let mp_tif = build_multipart(
        b,
        &[("workspace", "qpws"), ("name", "dem_qp"), ("conflict", "overwrite")],
        &[("files", "sfdem.tif", &tif_bytes)],
    );
    let (st, _, body) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/rest/publish")
            .header(header::AUTHORIZATION, &admin)
            .header(header::CONTENT_TYPE, format!("multipart/form-data; boundary={b}"))
            .body(Body::from(mp_tif))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{}", String::from_utf8_lossy(&body));
    let tif_rep: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(tif_rep["store_type"], "GeoTIFF");
    assert_eq!(tif_rep["layers"][0]["style"], "raster");
    let (st, _, png) = get(&app, "/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS=qpws:dem_qp&SRS=EPSG:26713&BBOX=589980,4913700,609000,4928010&WIDTH=200&HEIGHT=150&FORMAT=image/png").await;
    assert_eq!(st, StatusCode::OK, "{}", String::from_utf8_lossy(&png));
    assert!(png.starts_with(b"\x89PNG"));
}

#[tokio::test]
async fn test_i18n_language_switching_and_proxy_cookie() {
    let (app, _d, _c) = setup_app();
    let admin = basic_auth("admin", "geoserver");

    // 1. Default English
    let (st, _, body) = get_auth(&app, "/web/", &admin).await;
    assert_eq!(st, StatusCode::OK);
    let en = String::from_utf8_lossy(&body);
    assert!(en.contains(r#"<html lang="en" dir="ltr">"#));
    assert!(en.contains("Welcome Dashboard"));

    // 2. ?lang=th switches to Thai and sets rgs_lang cookie scoped to proxy prefix
    let (st, hdr, body) = send(
        &app,
        Request::builder()
            .uri("/web/layers?lang=th")
            .header(header::AUTHORIZATION, &admin)
            .header("x-forwarded-prefix", "/mymapservice")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let sc = hdr.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(sc.contains("rgs_lang=th") && sc.contains("Path=/mymapservice/"), "bad lang cookie: {sc}");
    let th = String::from_utf8_lossy(&body);
    assert!(th.contains(r#"<html lang="th" dir="ltr">"#));
    assert!(th.contains("ชั้นข้อมูล"));
    assert!(th.contains("เผยแพร่ด่วน"));

    // 3. Accept-Language: th-TH selects Thai automatically without query param
    let (st, _, body) = send(
        &app,
        Request::builder()
            .uri("/web/")
            .header(header::AUTHORIZATION, &admin)
            .header(header::ACCEPT_LANGUAGE, "th-TH,th;q=0.9,en;q=0.5")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("แดชบอร์ดภาพรวม"));

    // 4. Reload endpoint requires admin
    let (st, _, _) = send(&app, Request::builder().method("POST").uri("/web/i18n/reload").body(Body::empty()).unwrap()).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _, body) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/web/i18n/reload")
            .header(header::AUTHORIZATION, &admin)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let j: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let locales = j["locales"].as_array().unwrap();
    assert!(locales.iter().any(|v| v == "en") && locales.iter().any(|v| v == "th"));
}

#[tokio::test]
async fn test_rbac_sidebar_and_portal_views() {
    let (app, _d, _c) = setup_app();
    let admin = basic_auth("admin", "geoserver");

    // Create a general user (ROLE_USER) and restrict sf:sfdem read to ROLE_ADMIN.
    let (st, _, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/web/security/users/create")
            .header(header::AUTHORIZATION, &admin)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("username=viewer&password=viewerpass&role=ROLE_USER"))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/web/security/data")
            .header(header::AUTHORIZATION, &admin)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("workspace=sf&layer=sfdem&op=r&roles=ROLE_ADMIN"))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 1. Anonymous visitor: version/ownership + public gallery ONLY, minimal sidebar.
    let (st, _, body) = get(&app, "/web/").await;
    assert_eq!(st, StatusCode::OK);
    let anon = String::from_utf8_lossy(&body);
    assert!(anon.contains("Public Geospatial Data Portal"));
    assert!(anon.contains("Server Version &amp; Ownership"));
    assert!(anon.contains("Public Layer Gallery"));
    assert!(anon.contains("gallery-card"));
    assert!(anon.contains(r#"href="/web/preview""#));
    assert!(anon.contains(r#"href="/web/contact""#));
    assert!(!anon.contains("sf:sfdem"), "Restricted layer leaked in anonymous gallery");
    for forbidden in [
        r#"href="/web/status""#,
        r#"href="/web/system-status""#,
        r#"href="/web/logs""#,
        r#"href="/web/workspaces""#,
        r#"href="/web/stores""#,
        r#"href="/web/layers""#,
        r#"href="/web/layergroups""#,
        r#"href="/web/styles""#,
        r#"href="/web/upload""#,
        r#"href="/web/services/wms""#,
        r#"href="/web/gwc/layers""#,
        r#"href="/web/gwc/gridsets""#,
        r#"href="/web/settings/global""#,
        r#"href="/web/security/users""#,
        r#"href="/web/demos/requests""#,
        "API Calling Metrics",
        "Recent Changes History",
        "Layers &amp; Stores Breakdown",
        "System Health &amp; Quick Preview",
    ] {
        assert!(!anon.contains(forbidden), "Anonymous should not see {forbidden}");
    }

    // Anonymous preview list hides Quick Publish, and direct restricted layer URL is blocked.
    let (st, _, body) = get(&app, "/web/preview").await;
    assert_eq!(st, StatusCode::OK);
    assert!(!String::from_utf8_lossy(&body).contains(r#"href="/web/upload""#));

    let (st, _, body) = get(&app, "/web/preview?layer=sf:sfdem").await;
    assert_eq!(st, StatusCode::OK);
    let denied_anon = String::from_utf8_lossy(&body);
    assert!(denied_anon.contains("You do not have permission to view this layer."));
    assert!(!denied_anon.contains(r#"id="olMap""#));

    // 2. General user (viewer): accessible gallery + member tools, NO system config menus.
    let (st, hdr, _) = send(
        &app,
        Request::builder()
            .method("POST")
            .uri("/j_spring_security_check")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("username=viewer&password=viewerpass"))
            .unwrap(),
    )
    .await;
    assert!(st.is_redirection());
    let viewer_cookie = hdr.get(header::SET_COOKIE).unwrap().to_str().unwrap().split(';').next().unwrap().to_string();

    let (st, _, body) = send(
        &app,
        Request::builder().uri("/web/").header(header::COOKIE, &viewer_cookie).body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let member = String::from_utf8_lossy(&body);
    assert!(member.contains("Welcome, viewer"));
    assert!(member.contains("Accessible Layers"));
    assert!(member.contains("Services &amp; Open Standards Hub"));
    assert!(member.contains("Server Version &amp; Ownership"));
    for allowed in [
        r#"href="/web/preview""#,
        r#"href="/web/contact""#,
        r#"href="/web/gwc/gridsets""#,
        r#"href="/web/demos/requests""#,
        r#"href="/web/demos/srs""#,
        r#"href="/web/demos/reproject""#,
    ] {
        assert!(member.contains(allowed), "Member should see {allowed}");
    }
    for forbidden in [
        r#"href="/web/status""#,
        r#"href="/web/system-status""#,
        r#"href="/web/logs""#,
        r#"href="/web/workspaces""#,
        r#"href="/web/stores""#,
        r#"href="/web/layers""#,
        r#"href="/web/layergroups""#,
        r#"href="/web/styles""#,
        r#"href="/web/upload""#,
        r#"href="/web/services/wms""#,
        r#"href="/web/gwc/layers""#,
        r#"href="/web/settings/global""#,
        r#"href="/web/security/users""#,
        "API Calling Metrics",
        "Recent Changes History",
    ] {
        assert!(!member.contains(forbidden), "Member should not see {forbidden}");
    }

    // Member blocked from admin config page and restricted layer preview.
    let (st, _, body) = send(
        &app,
        Request::builder().uri("/web/settings/global").header(header::COOKIE, &viewer_cookie).body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("Administrator Sign-In"));

    let (st, _, body) = send(
        &app,
        Request::builder().uri("/web/preview?layer=sf:sfdem").header(header::COOKIE, &viewer_cookie).body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("You do not have permission to view this layer."));

    let (st, _, body) = send(
        &app,
        Request::builder().uri("/web/gwc/gridsets").header(header::COOKIE, &viewer_cookie).body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let gs_html = String::from_utf8_lossy(&body);
    assert!(!gs_html.contains(r#"href="/web/gwc/layers""#), "Member gridsets breadcrumb must not link to admin gwc/layers");

    let (st, _, body) = send(
        &app,
        Request::builder().uri("/web/preview").header(header::COOKIE, &viewer_cookie).body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!String::from_utf8_lossy(&body).contains(r#"href="/web/upload""#));

    // 3. Admin: full sidebar, featured gallery, executive dashboard, restricted layer accessible.
    let (st, _, body) = get_auth(&app, "/web/", &admin).await;
    assert_eq!(st, StatusCode::OK);
    let adm_html = String::from_utf8_lossy(&body);
    assert!(adm_html.contains("Featured Layer Gallery"));
    assert!(adm_html.contains("gallery-card"));
    assert!(adm_html.contains(r#"href="/web/upload""#));
    assert!(adm_html.contains(r#"href="/web/settings/global""#));
    assert!(adm_html.contains(r#"href="/web/security/users""#));
    assert!(adm_html.contains(r#"href="/web/services/wms""#));

    let (st, _, body) = get_auth(&app, "/web/preview?layer=sf:sfdem", &admin).await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains(r#"id="olMap""#));
}

fn build_node_for_dirs(data_dir: &Path, cache_dir: &Path) -> (axum::Router, Arc<AppServices>, Arc<GwcManager>) {
    let crs = Arc::new(CrsRegistry::new());
    let catalog = Arc::new(Catalog::load_or_init(data_dir).unwrap());
    let security = Arc::new(SecurityManager::load_or_init(data_dir, "admin", "geoserver").unwrap());
    let stores = Arc::new(StoreManager::new(catalog.clone(), crs.clone()));
    let logs = Arc::new(LogBuffer::new(200));
    let stats = Arc::new(RequestStats::new());
    let svc = Arc::new(AppServices::new(
        catalog,
        security,
        stores,
        crs,
        logs,
        stats,
        cache_dir.to_path_buf(),
        "".into(),
    ));
    let gwc = Arc::new(GwcManager::new(svc.clone()));
    let app = build_app(svc.clone(), gwc.clone(), "");
    (app, svc, gwc)
}

#[tokio::test]
async fn test_swarm_shared_data_dir_sync_and_sessions() {
    let data_tmp = tempfile::tempdir().unwrap();
    let cache_tmp = tempfile::tempdir().unwrap();
    let sample = Path::new("/home/geo/rustgeoserver/sample_data");
    let status = Command::new("cp")
        .args(["-r", &format!("{}/.", sample.display()), &format!("{}", data_tmp.path().display())])
        .status()
        .expect("cp sample_data");
    assert!(status.success());

    // Two independent replicas sharing the exact same data_dir & cache_dir.
    let (app1, svc1, gwc1) = build_node_for_dirs(data_tmp.path(), cache_tmp.path());
    let (app2, svc2, gwc2) = build_node_for_dirs(data_tmp.path(), cache_tmp.path());
    let admin = basic_auth("admin", "geoserver");

    // 1. Instance header & /healthz metadata
    let (st, hdr, body) = get(&app1, "/healthz").await;
    assert_eq!(st, StatusCode::OK);
    assert!(hdr.get("x-rgs-instance").is_some());
    let hj: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(hj["instance"].is_string() && hj["catalog_rev"].as_u64().unwrap() >= 1);

    // 2. Shared session & remember-me across replicas (no sticky cookies!)
    let (st, hdr, _) = send(
        &app1,
        Request::builder()
            .method("POST")
            .uri("/j_spring_security_check")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from("username=admin&password=geoserver&remember=1"))
            .unwrap(),
    )
    .await;
    assert!(st.is_redirection());
    let mut sess_cookie = String::new();
    let mut rem_cookie = String::new();
    for v in hdr.get_all(header::SET_COOKIE) {
        let s = v.to_str().unwrap();
        let kv = s.split(';').next().unwrap();
        if kv.starts_with("RGS_SESSION=") { sess_cookie = kv.to_string(); }
        if kv.starts_with("RGS_REMEMBER_ME=") { rem_cookie = kv.to_string(); }
    }
    assert!(!sess_cookie.is_empty() && !rem_cookie.is_empty());

    let (st, _, body) = send(
        &app2,
        Request::builder().uri("/web/").header(header::COOKIE, &sess_cookie).body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("<span>admin</span>"), "Session did not propagate to node2");

    let (st, _, body) = send(
        &app2,
        Request::builder().uri("/web/").header(header::COOKIE, &rem_cookie).body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("<span>admin</span>"), "Remember-me did not propagate to node2");

    // Logout on node2 invalidates session on node1 immediately.
    let (st, _, _) = send(
        &app2,
        Request::builder()
            .method("POST")
            .uri("/j_spring_security_logout")
            .header(header::COOKIE, &sess_cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(st.is_redirection());
    let (st, _, body) = send(
        &app1,
        Request::builder().uri("/web/").header(header::COOKIE, &sess_cookie).body(Body::empty()).unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!String::from_utf8_lossy(&body).contains("<span>admin</span>"), "Logout on node2 did not revoke session on node1");

    // 3. Cross-replica catalog publish sync
    let (st, _, _) = send(
        &app1,
        Request::builder()
            .method("POST")
            .uri("/rest/workspaces")
            .header(header::AUTHORIZATION, &admin)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"workspace":{"name":"swarmws","uri":"http://swarm.local/ws"}}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let gj = r#"{"type":"FeatureCollection","features":[{"type":"Feature","id":"p.1","geometry":{"type":"Point","coordinates":[100.5,13.75]},"properties":{"city":"Bangkok"}}]}"#;
    let (st, _, _) = send(
        &app1,
        Request::builder()
            .method("PUT")
            .uri("/rest/workspaces/swarmws/datastores/cities/file.geojson")
            .header(header::AUTHORIZATION, &admin)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(gj))
            .unwrap(),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    assert!(svc2.catalog.sync_if_changed().unwrap(), "node2 should detect catalog update");
    svc2.stores.clear_cache();
    svc2.style_cache.clear();
    svc2.wms_caps_cache.clear();
    let (st, _, body) = get(&app2, "/wfs?SERVICE=WFS&REQUEST=GetFeature&typeNames=swarmws:cities&outputFormat=application/json").await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&body).contains("Bangkok"));

    // 4. Cross-replica security sync
    svc1.security.create_user("swarm_user", "pw1234", true).unwrap();
    assert!(svc2.security.sync_if_changed().unwrap(), "node2 should detect security update");
    assert!(svc2.security.authenticate_credentials("swarm_user", "pw1234").is_some());

    // 5. Cross-replica GWC hot-tile truncation sync
    let (st, hdr1, _) = get(&app2, "/gwc/service/xyz/topp:states/0/0/0.png").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdr1.get("geowebcache-cache-result").unwrap(), "MISS");
    let (st, hdr2, _) = get(&app2, "/gwc/service/xyz/topp:states/0/0/0.png").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdr2.get("geowebcache-cache-result").unwrap(), "HIT");

    gwc1.truncate_layer("topp:states");
    assert_eq!(gwc2.sync_cluster_epochs(), 1, "node2 should observe truncated layer epoch");
    let (st, hdr3, _) = get(&app2, "/gwc/service/xyz/topp:states/0/0/0.png").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(hdr3.get("geowebcache-cache-result").unwrap(), "MISS");
}
