use crate::context::{query_param, xml_error, AppServices};
use axum::{
    body::Bytes,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use geo::{Area, BoundingRect, Centroid, Simplify};
use rgs_core::xml_util::xml_escape;
use rgs_core::{geometry_to_wkt, wkt_to_geometry};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

const PROCESSES: &[(&str, &str)] = &[
    ("vec:Centroid", "Computes the geometric centroid of a WKT geometry"),
    ("vec:Bounds", "Computes the bounding box envelope of a WKT geometry"),
    ("vec:Simplify", "Simplifies a geometry using Douglas-Peucker tolerance"),
    ("geo:Area", "Computes planar area of a geometry"),
    ("vec:Count", "Counts total features in a published vector layer"),
];

pub async fn handle_wps(
    svc: Arc<AppServices>,
    ws: Option<String>,
    headers: HeaderMap,
    params: BTreeMap<String, String>,
    _body: Option<Bytes>,
) -> Response {
    let t0 = Instant::now();
    let req = query_param(&params, "request").unwrap_or("GetCapabilities").to_uppercase();
    let auth = svc.authenticate(&headers, &params);
    if !svc.security.can_access_service(&auth, "wps", &req) {
        return xml_error(StatusCode::FORBIDDEN, "1.0.0", "AccessDenied", "service", "Forbidden");
    }

    let resp = match req.as_str() {
        "GETCAPABILITIES" => {
            let mut list = String::new();
            for (id, desc) in PROCESSES {
                list.push_str(&format!(
                    r#"<wps:Process wps:processVersion="1.0.0"><ows:Identifier>{id}</ows:Identifier><ows:Title>{desc}</ows:Title></wps:Process>"#
                ));
            }
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<wps:Capabilities service="WPS" version="1.0.0" xmlns:wps="http://www.opengis.net/wps/1.0.0" xmlns:ows="http://www.opengis.net/ows/1.1">
  <ows:ServiceIdentification><ows:Title>ROWS WPS (GeoRust)</ows:Title><ows:ServiceType>WPS</ows:ServiceType><ows:ServiceTypeVersion>1.0.0</ows:ServiceTypeVersion></ows:ServiceIdentification>
  <wps:ProcessOfferings>{list}</wps:ProcessOfferings>
</wps:Capabilities>"#
            );
            (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml")], xml).into_response()
        }
        "DESCRIBEPROCESS" => {
            let id = query_param(&params, "identifier").unwrap_or("vec:Centroid");
            let desc = PROCESSES.iter().find(|(p, _)| p.eq_ignore_ascii_case(id)).map(|(_, d)| *d).unwrap_or("Unknown process");
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<wps:ProcessDescriptions xmlns:wps="http://www.opengis.net/wps/1.0.0" xmlns:ows="http://www.opengis.net/ows/1.1" version="1.0.0">
  <ProcessDescription wps:processVersion="1.0.0"><ows:Identifier>{}</ows:Identifier><ows:Title>{}</ows:Title></ProcessDescription>
</wps:ProcessDescriptions>"#,
                xml_escape(id),
                xml_escape(desc)
            );
            (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml")], xml).into_response()
        }
        "EXECUTE" => {
            let id = query_param(&params, "identifier").unwrap_or("");
            let data_inputs = query_param(&params, "datainputs").unwrap_or("");
            let mut input_map = BTreeMap::new();
            for pair in data_inputs.split(';') {
                if let Some((k, v)) = pair.split_once('=') {
                    input_map.insert(k.trim().to_lowercase(), v.trim().to_string());
                }
            }
            let result_text = match id {
                "vec:Centroid" => {
                    let wkt = input_map.get("geom").map(|s| s.as_str()).unwrap_or("");
                    match wkt_to_geometry(wkt).ok().and_then(|g| g.centroid()) {
                        Some(p) => format!("POINT ({} {})", p.x(), p.y()),
                        None => return xml_error(StatusCode::BAD_REQUEST, "1.0.0", "InvalidParameterValue", "geom", "Valid WKT geometry required"),
                    }
                }
                "vec:Bounds" => {
                    let wkt = input_map.get("geom").map(|s| s.as_str()).unwrap_or("");
                    match wkt_to_geometry(wkt).ok().and_then(|g| g.bounding_rect()) {
                        Some(r) => format!("POLYGON (({0} {1}, {2} {1}, {2} {3}, {0} {3}, {0} {1}))", r.min().x, r.min().y, r.max().x, r.max().y),
                        None => return xml_error(StatusCode::BAD_REQUEST, "1.0.0", "InvalidParameterValue", "geom", "Valid WKT geometry required"),
                    }
                }
                "vec:Simplify" => {
                    let wkt = input_map.get("geom").map(|s| s.as_str()).unwrap_or("");
                    let tol: f64 = input_map.get("distance").and_then(|s| s.parse().ok()).unwrap_or(0.1);
                    match wkt_to_geometry(wkt) {
                        Ok(geo_types::Geometry::LineString(ls)) => geometry_to_wkt(&geo_types::Geometry::LineString(ls.simplify(&tol))),
                        Ok(geo_types::Geometry::Polygon(p)) => geometry_to_wkt(&geo_types::Geometry::Polygon(p.simplify(&tol))),
                        Ok(geo_types::Geometry::MultiLineString(ml)) => geometry_to_wkt(&geo_types::Geometry::MultiLineString(ml.simplify(&tol))),
                        Ok(geo_types::Geometry::MultiPolygon(mp)) => geometry_to_wkt(&geo_types::Geometry::MultiPolygon(mp.simplify(&tol))),
                        Ok(g) => geometry_to_wkt(&g),
                        Err(_) => return xml_error(StatusCode::BAD_REQUEST, "1.0.0", "InvalidParameterValue", "geom", "Valid WKT geometry required"),
                    }
                }
                "geo:Area" => {
                    let wkt = input_map.get("geom").map(|s| s.as_str()).unwrap_or("");
                    match wkt_to_geometry(wkt) {
                        Ok(g) => format!("{:.6}", g.unsigned_area()),
                        Err(_) => return xml_error(StatusCode::BAD_REQUEST, "1.0.0", "InvalidParameterValue", "geom", "Valid WKT geometry required"),
                    }
                }
                "vec:Count" => {
                    let lname = input_map.get("features").or_else(|| input_map.get("layer")).map(|s| s.as_str()).unwrap_or("");
                    let Some(layer) = svc.resolve_layer(ws.as_deref(), lname) else {
                        return xml_error(StatusCode::NOT_FOUND, "1.0.0", "InvalidParameterValue", "features", "Layer not found");
                    };
                    match svc.query_vector_layer(&layer, &Default::default()).await {
                        Ok(fc) => fc.features.len().to_string(),
                        Err(e) => return xml_error(StatusCode::INTERNAL_SERVER_ERROR, "1.0.0", "ExecutionFailed", "features", &e.to_string()),
                    }
                }
                _ => return xml_error(StatusCode::NOT_FOUND, "1.0.0", "InvalidParameterValue", "identifier", &format!("Unknown process: {id}")),
            };
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<wps:ExecuteResponse xmlns:wps="http://www.opengis.net/wps/1.0.0" xmlns:ows="http://www.opengis.net/ows/1.1" version="1.0.0">
  <wps:Process><ows:Identifier>{}</ows:Identifier></wps:Process>
  <wps:Status><wps:ProcessSucceeded>Process succeeded.</wps:ProcessSucceeded></wps:Status>
  <wps:ProcessOutputs>
    <wps:Output><ows:Identifier>result</ows:Identifier><wps:Data><wps:LiteralData>{}</wps:LiteralData></wps:Data></wps:Output>
  </wps:ProcessOutputs>
</wps:ExecuteResponse>"#,
                xml_escape(id),
                xml_escape(&result_text)
            );
            (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml")], xml).into_response()
        }
        _ => xml_error(StatusCode::BAD_REQUEST, "1.0.0", "OperationNotSupported", "request", &format!("Unsupported WPS request: {req}")),
    };
    svc.stats.record("WPS", resp.status().as_u16(), t0.elapsed().as_millis() as u64);
    resp
}
