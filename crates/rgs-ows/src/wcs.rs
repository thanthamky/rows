use crate::context::{query_param, xml_error, AppServices};
use axum::{
    body::Bytes,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use rgs_core::xml_util::xml_escape;
use rgs_core::{LayerInfo, LayerType, ResampleMethod};
use rgs_style::{MapCanvas, OutputImageFormat, Rgba, StyleDef};
use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::Arc;
use std::time::Instant;
use tiff::encoder::colortype::{Gray32Float, RGB8};
use tiff::encoder::TiffEncoder;

pub async fn handle_wcs(
    svc: Arc<AppServices>,
    ws: Option<String>,
    headers: HeaderMap,
    params: BTreeMap<String, String>,
    _body: Option<Bytes>,
) -> Response {
    let t0 = Instant::now();
    let req = query_param(&params, "request").unwrap_or("GetCapabilities").to_uppercase();
    let ver = query_param(&params, "version").unwrap_or("2.0.1").to_string();
    let auth = svc.authenticate(&headers, &params);

    if !svc.security.can_access_service(&auth, "wcs", &req) {
        svc.stats.record("WCS", 403, t0.elapsed().as_millis() as u64);
        return xml_error(StatusCode::FORBIDDEN, &ver, "AccessDenied", "service", "WCS operation forbidden");
    }
    if !svc.catalog.read(|d| d.services.wcs.enabled) {
        return xml_error(StatusCode::SERVICE_UNAVAILABLE, &ver, "ServiceDisabled", "WCS", "WCS service is disabled");
    }

    let resp = match req.as_str() {
        "GETCAPABILITIES" => get_capabilities(&svc, ws.as_deref(), &headers, &ver, &auth),
        "DESCRIBECOVERAGE" => describe_coverage(&svc, ws.as_deref(), &params, &ver, &auth).await,
        "GETCOVERAGE" => get_coverage(&svc, ws.as_deref(), &params, &ver, &auth).await,
        _ => xml_error(StatusCode::BAD_REQUEST, &ver, "OperationNotSupported", "request", &format!("Unsupported WCS request: {req}")),
    };
    svc.stats.record("WCS", resp.status().as_u16(), t0.elapsed().as_millis() as u64);
    resp
}

fn get_capabilities(
    svc: &AppServices,
    ws: Option<&str>,
    headers: &HeaderMap,
    ver: &str,
    auth: &rgs_security::AuthContext,
) -> Response {
    let base = svc.base_url(headers);
    let ep = match ws {
        Some(w) => format!("{base}/{w}/wcs"),
        None => format!("{base}/wcs"),
    };
    let wcs_cfg = svc.catalog.read(|d| d.services.wcs.clone());
    let layers: Vec<LayerInfo> = svc.catalog.read(|d| {
        d.layers
            .values()
            .filter(|l| l.enabled && l.advertised && l.layer_type == LayerType::Raster)
            .filter(|l| ws.map(|w| l.workspace == w).unwrap_or(true))
            .filter(|l| svc.security.can_access_layer(auth, &l.workspace, &l.name, "r"))
            .cloned()
            .collect()
    });
    let mut items = String::new();
    for l in &layers {
        items.push_str(&format!(
            "    <wcs:CoverageSummary><wcs:CoverageId>{}</wcs:CoverageId><wcs:CoverageSubtype>RectifiedGridCoverage</wcs:CoverageSubtype></wcs:CoverageSummary>\n",
            xml_escape(&l.prefixed_name().replace(':', "__"))
        ));
    }
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<wcs:Capabilities version="{ver}" xmlns:wcs="http://www.opengis.net/wcs/2.0" xmlns:ows="http://www.opengis.net/ows/2.0" xmlns:xlink="http://www.w3.org/1999/xlink">
  <ows:ServiceIdentification>
    <ows:Title>{}</ows:Title>
    <ows:Abstract>{}</ows:Abstract>
    <ows:ServiceType>WCS</ows:ServiceType>
    <ows:ServiceTypeVersion>2.0.1</ows:ServiceTypeVersion>
    <ows:ServiceTypeVersion>1.1.1</ows:ServiceTypeVersion>
    <ows:ServiceTypeVersion>1.0.0</ows:ServiceTypeVersion>
  </ows:ServiceIdentification>
  <ows:OperationsMetadata>
    <ows:Operation name="GetCapabilities"><ows:DCP><ows:HTTP><ows:Get xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
    <ows:Operation name="DescribeCoverage"><ows:DCP><ows:HTTP><ows:Get xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
    <ows:Operation name="GetCoverage"><ows:DCP><ows:HTTP><ows:Get xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
  </ows:OperationsMetadata>
  <wcs:ServiceMetadata>
    <wcs:formatSupported>image/tiff</wcs:formatSupported>
    <wcs:formatSupported>image/png</wcs:formatSupported>
    <wcs:formatSupported>image/jpeg</wcs:formatSupported>
    <wcs:formatSupported>text/plain</wcs:formatSupported>
  </wcs:ServiceMetadata>
  <wcs:Contents>
{items}  </wcs:Contents>
</wcs:Capabilities>"#,
        xml_escape(&wcs_cfg.title),
        xml_escape(&wcs_cfg.abstract_text),
        ver = xml_escape(ver),
        ep = xml_escape(&ep),
    );
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response()
}

async fn describe_coverage(
    svc: &AppServices,
    ws: Option<&str>,
    params: &BTreeMap<String, String>,
    ver: &str,
    auth: &rgs_security::AuthContext,
) -> Response {
    let cid = query_param(params, "coverageid")
        .or_else(|| query_param(params, "identifiers"))
        .or_else(|| query_param(params, "coverage"))
        .unwrap_or("")
        .replace("__", ":");
    let Some(layer) = svc.resolve_layer(ws, &cid) else {
        return xml_error(StatusCode::NOT_FOUND, ver, "NoSuchCoverage", "coverageId", &format!("Coverage '{cid}' not found"));
    };
    if !svc.security.can_access_layer(auth, &layer.workspace, &layer.name, "r") {
        return xml_error(StatusCode::FORBIDDEN, ver, "AccessDenied", "coverageId", "Forbidden");
    }
    let raster = match svc.read_raster_layer_arc(&layer, None).await {
        Ok(r) => r,
        Err(e) => return xml_error(StatusCode::INTERNAL_SERVER_ERROR, ver, "InternalError", "store", &e.to_string()),
    };
    let bands_xml: String = raster
        .bands
        .iter()
        .map(|b| format!(r#"<swe:field name="{}"><swe:Quantity><swe:constraint><swe:AllowedValues><swe:interval>{} {}</swe:interval></swe:AllowedValues></swe:constraint></swe:Quantity></swe:field>"#, xml_escape(&b.name), b.min, b.max))
        .collect();
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<wcs:CoverageDescriptions xmlns:wcs="http://www.opengis.net/wcs/2.0" xmlns:gml="http://www.opengis.net/gml/3.2" xmlns:swe="http://www.opengis.net/swe/2.0">
  <wcs:CoverageDescription gml:id="{id}">
    <wcs:CoverageId>{id}</wcs:CoverageId>
    <gml:boundedBy>
      <gml:Envelope srsName="{crs}" axisLabels="x y" uomLabels="unit unit" srsDimension="2">
        <gml:lowerCorner>{minx} {miny}</gml:lowerCorner>
        <gml:upperCorner>{maxx} {maxy}</gml:upperCorner>
      </gml:Envelope>
    </gml:boundedBy>
    <gml:domainSet>
      <gml:RectifiedGrid dimension="2" gml:id="grid_{id}">
        <gml:limits><gml:GridEnvelope><gml:low>0 0</gml:low><gml:high>{hi_x} {hi_y}</gml:high></gml:GridEnvelope></gml:limits>
      </gml:RectifiedGrid>
    </gml:domainSet>
    <gmlcov:rangeType xmlns:gmlcov="http://www.opengis.net/gmlcov/1.0"><swe:DataRecord>{bands_xml}</swe:DataRecord></gmlcov:rangeType>
  </wcs:CoverageDescription>
</wcs:CoverageDescriptions>"#,
        id = xml_escape(&layer.prefixed_name().replace(':', "__")),
        crs = xml_escape(&raster.crs),
        minx = raster.bbox.minx,
        miny = raster.bbox.miny,
        maxx = raster.bbox.maxx,
        maxy = raster.bbox.maxy,
        hi_x = raster.width.saturating_sub(1),
        hi_y = raster.height.saturating_sub(1),
    );
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response()
}

async fn get_coverage(
    svc: &AppServices,
    ws: Option<&str>,
    params: &BTreeMap<String, String>,
    ver: &str,
    auth: &rgs_security::AuthContext,
) -> Response {
    let cid = query_param(params, "coverageid")
        .or_else(|| query_param(params, "identifier"))
        .or_else(|| query_param(params, "coverage"))
        .unwrap_or("")
        .replace("__", ":");
    let format = query_param(params, "format").unwrap_or("image/tiff").to_lowercase();
    let Some(layer) = svc.resolve_layer(ws, &cid) else {
        return xml_error(StatusCode::NOT_FOUND, ver, "NoSuchCoverage", "coverageId", &format!("Coverage '{cid}' not found"));
    };
    if !svc.security.can_access_layer(auth, &layer.workspace, &layer.name, "r") {
        return xml_error(StatusCode::FORBIDDEN, ver, "AccessDenied", "coverageId", "Forbidden");
    }
    let raster = match svc.read_raster_layer_arc(&layer, None).await {
        Ok(r) => r,
        Err(e) => return xml_error(StatusCode::INTERNAL_SERVER_ERROR, ver, "InternalError", "store", &e.to_string()),
    };

    if format.contains("png") || format.contains("jpeg") || format.contains("jpg") {
        let w = query_param(params, "width").and_then(|s| s.parse().ok()).unwrap_or(raster.width as u32).clamp(1, 2048);
        let h = query_param(params, "height").and_then(|s| s.parse().ok()).unwrap_or(raster.height as u32).clamp(1, 2048);
        let img_fmt = OutputImageFormat::from_mime(&format).unwrap_or(OutputImageFormat::Png);
        let style = svc.resolve_style_def(&layer.default_style, LayerType::Raster, "Raster");
        let Ok(mut canvas) = MapCanvas::new(w, h, raster.bbox.clone(), Some(Rgba::new(0, 0, 0, 0))) else {
            return xml_error(StatusCode::INTERNAL_SERVER_ERROR, ver, "InternalError", "canvas", "Canvas init failed");
        };
        canvas.render_raster(&raster, &style, None);
        let _ = StyleDef::default_raster();
        return match canvas.encode(img_fmt) {
            Ok(bytes) => (StatusCode::OK, [(header::CONTENT_TYPE, img_fmt.mime())], bytes).into_response(),
            Err(e) => xml_error(StatusCode::INTERNAL_SERVER_ERROR, ver, "InternalError", "encode", &e.to_string()),
        };
    }

    if format.contains("arcgrid") || format.contains("asc") || format.contains("plain") {
        let b = &raster.bands[0];
        let (dx, dy) = raster.pixel_size();
        let mut out = format!(
            "ncols {}\nnrows {}\nxllcorner {}\nyllcorner {}\ncellsize {}\nnodata_value -9999\n",
            raster.width, raster.height, raster.bbox.minx, raster.bbox.miny, (dx + dy) / 2.0
        );
        for row in 0..raster.height {
            for col in 0..raster.width {
                let v = b.data[row * raster.width + col];
                if b.is_nodata(v) {
                    out.push_str("-9999 ");
                } else {
                    out.push_str(&format!("{v:.3} "));
                }
            }
            out.push('\n');
        }
        return (StatusCode::OK, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], out).into_response();
    }

    // Default: real TIFF / GeoTIFF output (offloaded to spawn_blocking)
    let bytes_res = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let mut buf = Cursor::new(Vec::new());
        let mut enc = TiffEncoder::new(&mut buf).map_err(|e| e.to_string())?;
        if raster.bands.len() >= 3 {
            let n = raster.width * raster.height;
            let mut rgb = Vec::with_capacity(n * 3);
            let b0 = &raster.bands[0].data;
            let b1 = &raster.bands[1].data;
            let b2 = &raster.bands[2].data;
            for i in 0..n {
                rgb.push(b0[i].clamp(0.0, 255.0) as u8);
                rgb.push(b1[i].clamp(0.0, 255.0) as u8);
                rgb.push(b2[i].clamp(0.0, 255.0) as u8);
            }
            enc.write_image::<RGB8>(raster.width as u32, raster.height as u32, &rgb)
                .map_err(|e| e.to_string())?;
        } else {
            let _ = ResampleMethod::Nearest;
            let f32s: Vec<f32> = raster.bands[0].data.iter().map(|v| *v as f32).collect();
            enc.write_image::<Gray32Float>(raster.width as u32, raster.height as u32, &f32s)
                .map_err(|e| e.to_string())?;
        }
        Ok(buf.into_inner())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    let buf = match bytes_res {
        Ok(b) => Cursor::new(b),
        Err(e) => return xml_error(StatusCode::INTERNAL_SERVER_ERROR, ver, "InternalError", "tiff", &e),
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/tiff".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{}.tif\"", layer.name)),
        ],
        buf.into_inner(),
    )
        .into_response()
}
