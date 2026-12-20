use crate::context::{query_param, xml_error, AppServices};
use axum::{
    body::Bytes,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use rgs_core::xml_util::xml_escape;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

pub async fn handle_csw(
    svc: Arc<AppServices>,
    ws: Option<String>,
    headers: HeaderMap,
    params: BTreeMap<String, String>,
    _body: Option<Bytes>,
) -> Response {
    let t0 = Instant::now();
    let req = query_param(&params, "request").unwrap_or("GetCapabilities").to_uppercase();
    let auth = svc.authenticate(&headers, &params);
    if !svc.security.can_access_service(&auth, "csw", &req) {
        return xml_error(StatusCode::FORBIDDEN, "2.0.2", "AccessDenied", "service", "Forbidden");
    }

    let resp = match req.as_str() {
        "GETCAPABILITIES" => {
            let base = svc.base_url(&headers);
            let ep = format!("{base}/csw");
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<csw:Capabilities version="2.0.2" xmlns:csw="http://www.opengis.net/cat/csw/2.0.2" xmlns:ows="http://www.opengis.net/ows" xmlns:xlink="http://www.w3.org/1999/xlink">
  <ows:ServiceIdentification>
    <ows:Title>ROWS CSW</ows:Title>
    <ows:ServiceType>CSW</ows:ServiceType>
    <ows:ServiceTypeVersion>2.0.2</ows:ServiceTypeVersion>
  </ows:ServiceIdentification>
  <ows:OperationsMetadata>
    <ows:Operation name="GetCapabilities"><ows:DCP><ows:HTTP><ows:Get xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
    <ows:Operation name="GetRecords"><ows:DCP><ows:HTTP><ows:Get xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
    <ows:Operation name="GetRecordById"><ows:DCP><ows:HTTP><ows:Get xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
  </ows:OperationsMetadata>
</csw:Capabilities>"#,
                ep = xml_escape(&ep)
            );
            (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml")], xml).into_response()
        }
        "GETRECORDS" | "GETRECORDBYID" => {
            let id_filter = query_param(&params, "id");
            let constraint = query_param(&params, "constraint").map(|s| s.to_lowercase());
            let layers = svc.catalog.read(|d| {
                d.layers
                    .values()
                    .filter(|l| l.enabled && l.advertised)
                    .filter(|l| ws.as_deref().map(|w| l.workspace == w).unwrap_or(true))
                    .filter(|l| svc.security.can_access_layer(&auth, &l.workspace, &l.name, "r"))
                    .filter(|l| id_filter.map(|id| l.id == id || l.prefixed_name() == id).unwrap_or(true))
                    .filter(|l| constraint.as_deref().map(|c| l.prefixed_name().to_lowercase().contains(c)).unwrap_or(true))
                    .cloned()
                    .collect::<Vec<_>>()
            });
            let mut recs = String::new();
            for l in &layers {
                let bb = svc.layer_bbox_in_crs(l, "EPSG:4326");
                recs.push_str(&format!(
                    r#"    <csw:Record xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dct="http://purl.org/dc/terms/" xmlns:ows="http://www.opengis.net/ows">
      <dc:identifier>{}</dc:identifier>
      <dc:title>{}</dc:title>
      <dc:type>dataset</dc:type>
      <ows:WGS84BoundingBox><ows:LowerCorner>{} {}</ows:LowerCorner><ows:UpperCorner>{} {}</ows:UpperCorner></ows:WGS84BoundingBox>
    </csw:Record>
"#,
                    xml_escape(&l.prefixed_name()),
                    xml_escape(&l.name),
                    bb.minx, bb.miny, bb.maxx, bb.maxy
                ));
            }
            let n = layers.len();
            let xml = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<csw:GetRecordsResponse xmlns:csw="http://www.opengis.net/cat/csw/2.0.2" version="2.0.2">
  <csw:SearchResults numberOfRecordsMatched="{n}" numberOfRecordsReturned="{n}" elementSet="full">
{recs}  </csw:SearchResults>
</csw:GetRecordsResponse>"#
            );
            (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml")], xml).into_response()
        }
        "DESCRIBERECORD" => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/xml")],
            r#"<?xml version="1.0" encoding="UTF-8"?><csw:DescribeRecordResponse xmlns:csw="http://www.opengis.net/cat/csw/2.0.2"/>"#,
        ).into_response(),
        _ => xml_error(StatusCode::BAD_REQUEST, "2.0.2", "OperationNotSupported", "request", &format!("Unsupported CSW request: {req}")),
    };
    svc.stats.record("CSW", resp.status().as_u16(), t0.elapsed().as_millis() as u64);
    resp
}
