use crate::context::{parse_bbox_kvp, query_param, xml_error, AppServices};
use axum::{
    body::Bytes,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use rgs_core::xml_util::xml_escape;
use rgs_core::{
    parse_cql, parse_ogc_xml_filter, xml_util::XmlNode, BoundingBox, CrsRegistry, LayerInfo,
    LayerType,
};
use rgs_store::QueryOptions;
use rgs_style::{
    parse_sld, render_features_svg, render_legend_graphic, MapCanvas, OutputImageFormat, Rgba,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

pub async fn handle_wms(
    svc: Arc<AppServices>,
    ws: Option<String>,
    headers: HeaderMap,
    params: BTreeMap<String, String>,
    _body: Option<Bytes>,
) -> Response {
    let t0 = Instant::now();
    let req = query_param(&params, "request").unwrap_or("GetCapabilities").to_uppercase();
    let ver = query_param(&params, "version").unwrap_or("1.3.0").to_string();
    let auth = svc.authenticate(&headers, &params);

    if !svc.security.can_access_service(&auth, "wms", &req) {
        svc.stats.record("WMS", 403, t0.elapsed().as_millis() as u64);
        return xml_error(StatusCode::FORBIDDEN, &ver, "AccessDenied", "service", "WMS operation forbidden");
    }

    if !svc.catalog.read(|d| d.services.wms.enabled) {
        return xml_error(StatusCode::SERVICE_UNAVAILABLE, &ver, "ServiceDisabled", "WMS", "WMS service is disabled");
    }

    let resp = match req.as_str() {
        "GETCAPABILITIES" | "CAPABILITIES" => get_capabilities(&svc, ws.as_deref(), &headers, &ver, &auth),
        "GETMAP" | "MAP" => get_map(&svc, ws.as_deref(), &headers, &params, &ver, &auth).await,
        "GETFEATUREINFO" => get_feature_info(&svc, ws.as_deref(), &params, &ver, &auth).await,
        "GETLEGENDGRAPHIC" => get_legend_graphic(&svc, ws.as_deref(), &params, &auth),
        "DESCRIBELAYER" => describe_layer(&svc, ws.as_deref(), &params, &auth),
        "GETSTYLES" => get_styles(&svc, ws.as_deref(), &params, &auth),
        _ => xml_error(StatusCode::BAD_REQUEST, &ver, "OperationNotSupported", "request", &format!("Unsupported WMS request: {req}")),
    };
    svc.stats.record("WMS", resp.status().as_u16(), t0.elapsed().as_millis() as u64);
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
    let rev = svc.catalog.revision();
    let mut role_vec: Vec<&str> = auth.roles.iter().map(|s| s.as_str()).collect();
    role_vec.sort_unstable();
    let cache_key = format!("{}|{ver}|{base}|{}|{}", ws.unwrap_or("*"), auth.authenticated, role_vec.join(","));
    if let Some(hit) = svc.wms_caps_cache.get(&cache_key) {
        if hit.0 == rev {
            return (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/xml; charset=utf-8")],
                hit.1.clone(),
            )
                .into_response();
        }
    }
    let endpoint = match ws {
        Some(w) => format!("{base}/{w}/wms"),
        None => format!("{base}/wms"),
    };
    let wms_cfg = svc.catalog.read(|d| d.services.wms.clone());
    let layers: Vec<LayerInfo> = svc.catalog.read(|d| {
        d.layers
            .values()
            .filter(|l| l.enabled && l.advertised)
            .filter(|l| ws.map(|w| l.workspace == w).unwrap_or(true))
            .filter(|l| svc.security.can_access_layer(auth, &l.workspace, &l.name, "r"))
            .cloned()
            .collect()
    });
    let groups = svc.catalog.read(|d| {
        d.layer_groups
            .values()
            .filter(|g| g.enabled && g.advertised)
            .filter(|g| ws.map(|w| g.workspace.as_deref() == Some(w)).unwrap_or(true))
            .cloned()
            .collect::<Vec<_>>()
    });

    let is_130 = ver != "1.1.1";
    let root_tag = if is_130 { "WMS_Capabilities" } else { "WMT_MS_Capabilities" };
    let crs_tag = if is_130 { "CRS" } else { "SRS" };
    let xmlns = if is_130 {
        r#"xmlns="http://www.opengis.net/wms" xmlns:xlink="http://www.w3.org/1999/xlink" version="1.3.0""#
    } else {
        r#"version="1.1.1""#
    };

    let mut layer_xml = String::new();
    for l in &layers {
        let ll = svc.layer_bbox_in_crs(l, "EPSG:4326");
        let title = svc.catalog.read(|d| {
            d.feature_types
                .get(&l.prefixed_name())
                .map(|f| f.title.clone())
                .or_else(|| d.coverages.get(&l.prefixed_name()).map(|c| c.title.clone()))
                .unwrap_or_else(|| l.name.clone())
        });
        let bbox_el = if is_130 {
            format!(
                r#"<EX_GeographicBoundingBox><westBoundLongitude>{}</westBoundLongitude><eastBoundLongitude>{}</eastBoundLongitude><southBoundLatitude>{}</southBoundLatitude><northBoundLatitude>{}</northBoundLatitude></EX_GeographicBoundingBox>
        <BoundingBox CRS="CRS:84" minx="{}" miny="{}" maxx="{}" maxy="{}"/>
        <BoundingBox CRS="EPSG:4326" minx="{}" miny="{}" maxx="{}" maxy="{}"/>"#,
                ll.minx, ll.maxx, ll.miny, ll.maxy,
                ll.minx, ll.miny, ll.maxx, ll.maxy,
                ll.miny, ll.minx, ll.maxy, ll.maxx
            )
        } else {
            format!(
                r#"<LatLonBoundingBox minx="{}" miny="{}" maxx="{}" maxy="{}"/>
        <BoundingBox SRS="EPSG:4326" minx="{}" miny="{}" maxx="{}" maxy="{}"/>"#,
                ll.minx, ll.miny, ll.maxx, ll.maxy,
                ll.minx, ll.miny, ll.maxx, ll.maxy
            )
        };
        let mut styles_xml = format!(
            r#"<Style><Name>{s}</Name><Title>{s}</Title><LegendURL width="20" height="20"><Format>image/png</Format><OnlineResource xmlns:xlink="http://www.w3.org/1999/xlink" xlink:type="simple" xlink:href="{ep}?SERVICE=WMS&amp;REQUEST=GetLegendGraphic&amp;FORMAT=image/png&amp;LAYER={ln}&amp;STYLE={s}"/></LegendURL></Style>"#,
            s = xml_escape(&l.default_style),
            ep = xml_escape(&endpoint),
            ln = xml_escape(&l.prefixed_name())
        );
        for st in &l.styles {
            styles_xml.push_str(&format!(
                r#"<Style><Name>{s}</Name><Title>{s}</Title></Style>"#,
                s = xml_escape(st)
            ));
        }
        layer_xml.push_str(&format!(
            r#"      <Layer queryable="{}" opaque="0">
        <Name>{}</Name>
        <Title>{}</Title>
        <{crs_tag}>EPSG:4326</{crs_tag}>
        <{crs_tag}>EPSG:3857</{crs_tag}>
        <{crs_tag}>CRS:84</{crs_tag}>
        {bbox_el}
        {styles_xml}
      </Layer>
"#,
            if l.queryable { 1 } else { 0 },
            xml_escape(&l.prefixed_name()),
            xml_escape(&title),
        ));
    }

    for g in &groups {
        let bb = &g.bounds;
        let bbox_el = if is_130 {
            format!(
                r#"<EX_GeographicBoundingBox><westBoundLongitude>{}</westBoundLongitude><eastBoundLongitude>{}</eastBoundLongitude><southBoundLatitude>{}</southBoundLatitude><northBoundLatitude>{}</northBoundLatitude></EX_GeographicBoundingBox>"#,
                bb.minx, bb.maxx, bb.miny, bb.maxy
            )
        } else {
            format!(r#"<LatLonBoundingBox minx="{}" miny="{}" maxx="{}" maxy="{}"/>"#, bb.minx, bb.miny, bb.maxx, bb.maxy)
        };
        layer_xml.push_str(&format!(
            r#"      <Layer queryable="1" opaque="0">
        <Name>{}</Name>
        <Title>{}</Title>
        <Abstract>{}</Abstract>
        <{crs_tag}>EPSG:4326</{crs_tag}>
        <{crs_tag}>EPSG:3857</{crs_tag}>
        {bbox_el}
      </Layer>
"#,
            xml_escape(&g.prefixed_name()),
            xml_escape(if g.title.is_empty() { &g.name } else { &g.title }),
            xml_escape(&g.abstract_text),
        ));
    }

    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<{root_tag} {xmlns}>
  <Service>
    <Name>WMS</Name>
    <Title>{}</Title>
    <Abstract>{}</Abstract>
    <OnlineResource xmlns:xlink="http://www.w3.org/1999/xlink" xlink:type="simple" xlink:href="{}"/>
    <Fees>{}</Fees>
    <AccessConstraints>{}</AccessConstraints>
  </Service>
  <Capability>
    <Request>
      <GetCapabilities>
        <Format>text/xml</Format>
        <DCPType><HTTP><Get><OnlineResource xmlns:xlink="http://www.w3.org/1999/xlink" xlink:type="simple" xlink:href="{ep}?"/></Get></HTTP></DCPType>
      </GetCapabilities>
      <GetMap>
        <Format>image/png</Format>
        <Format>image/jpeg</Format>
        <Format>image/gif</Format>
        <Format>image/svg+xml</Format>
        <Format>application/json</Format>
        <Format>application/openlayers</Format>
        <DCPType><HTTP><Get><OnlineResource xmlns:xlink="http://www.w3.org/1999/xlink" xlink:type="simple" xlink:href="{ep}?"/></Get></HTTP></DCPType>
      </GetMap>
      <GetFeatureInfo>
        <Format>application/json</Format>
        <Format>text/plain</Format>
        <Format>text/html</Format>
        <Format>application/vnd.ogc.gml</Format>
        <DCPType><HTTP><Get><OnlineResource xmlns:xlink="http://www.w3.org/1999/xlink" xlink:type="simple" xlink:href="{ep}?"/></Get></HTTP></DCPType>
      </GetFeatureInfo>
      <GetLegendGraphic>
        <Format>image/png</Format>
        <DCPType><HTTP><Get><OnlineResource xmlns:xlink="http://www.w3.org/1999/xlink" xlink:type="simple" xlink:href="{ep}?"/></Get></HTTP></DCPType>
      </GetLegendGraphic>
    </Request>
    <Exception><Format>XML</Format></Exception>
    <Layer>
      <Title>{}</Title>
      <{crs_tag}>EPSG:4326</{crs_tag}>
      <{crs_tag}>EPSG:3857</{crs_tag}>
      <{crs_tag}>EPSG:900913</{crs_tag}>
      <{crs_tag}>CRS:84</{crs_tag}>
      <{crs_tag}>EPSG:4269</{crs_tag}>
      <{crs_tag}>EPSG:26713</{crs_tag}>
{layer_xml}    </Layer>
  </Capability>
</{root_tag}>"#,
        xml_escape(&wms_cfg.title),
        xml_escape(&wms_cfg.abstract_text),
        xml_escape(&endpoint),
        xml_escape(&wms_cfg.fees),
        xml_escape(&wms_cfg.access_constraints),
        xml_escape(&wms_cfg.title),
        ep = xml_escape(&endpoint),
    );
    svc.wms_caps_cache.insert(cache_key, (rev, xml.clone()));
    (StatusCode::OK, [(header::CONTENT_TYPE, "text/xml; charset=utf-8")], xml).into_response()
}

pub async fn render_map_bytes(
    svc: &AppServices,
    ws: Option<&str>,
    layer_names: &[String],
    style_names: &[String],
    bbox: &BoundingBox,
    width: u32,
    height: u32,
    format: &str,
    transparent: bool,
    bgcolor: Option<Rgba>,
    cql_filter: Option<&str>,
    sld_body: Option<&str>,
    auth: &rgs_security::AuthContext,
) -> Result<(Vec<u8>, &'static str), (StatusCode, String)> {
    let norm_crs = CrsRegistry::normalize_code(&bbox.crs);
    let bg = if transparent {
        None
    } else {
        Some(bgcolor.unwrap_or(Rgba::new(255, 255, 255, 255)))
    };

    // Resolve LayerGroups recursively into concrete (LayerInfo, style_override)
    let mut resolved: Vec<(LayerInfo, String)> = Vec::new();
    for (idx, lname) in layer_names.iter().enumerate() {
        let req_style = style_names.get(idx).cloned().unwrap_or_default();
        if let Some(lg) = svc.catalog.find_layer_group(lname) {
            for entry in &lg.publishables {
                if let Some(l) = svc.resolve_layer(ws, &entry.layer_name) {
                    if svc.security.can_access_layer(auth, &l.workspace, &l.name, "r") {
                        let st = if !req_style.is_empty() {
                            req_style.clone()
                        } else {
                            entry.style_name.clone().unwrap_or_else(|| l.default_style.clone())
                        };
                        resolved.push((l, st));
                    }
                }
            }
        } else if let Some(l) = svc.resolve_layer(ws, lname) {
            if !svc.security.can_access_layer(auth, &l.workspace, &l.name, "r") {
                return Err((StatusCode::FORBIDDEN, format!("Access denied to layer '{lname}'")));
            }
            let st = if req_style.is_empty() { l.default_style.clone() } else { req_style };
            resolved.push((l, st));
        } else {
            return Err((StatusCode::NOT_FOUND, format!("Layer '{lname}' not found")));
        }
    }

    let cql_parsed = cql_filter
        .and_then(|s| if s.trim().is_empty() { None } else { parse_cql(s).ok() });
    let override_style = sld_body.and_then(|xml| parse_sld(xml).ok());

    let fmt_l = format.to_lowercase();
    let styles_dir = svc.catalog.data_dir.join("styles");

    // Special SVG / GeoJSON output formats
    if fmt_l.contains("svg") {
        let mut all_feats = Vec::new();
        let mut last_style = rgs_style::StyleDef::default_polygon();
        for (l, st) in &resolved {
            if l.layer_type == LayerType::Vector {
                let opts = QueryOptions {
                    bbox: Some(bbox.clone()),
                    filter: cql_parsed.clone(),
                    target_crs: Some(norm_crs.clone()),
                    ..Default::default()
                };
                if let Ok(fc) = svc.query_vector_layer(l, &opts).await {
                    last_style = override_style
                        .clone()
                        .unwrap_or_else(|| svc.resolve_style_def(st, l.layer_type, &fc.schema.geometry_type));
                    all_feats.extend(fc.features);
                }
            }
        }
        let svg = render_features_svg(&all_feats, &last_style, bbox, width, height);
        return Ok((svg.into_bytes(), "image/svg+xml; charset=utf-8"));
    }

    if fmt_l.contains("json") || fmt_l.contains("geojson") {
        let mut feats = Vec::new();
        for (l, _) in &resolved {
            if l.layer_type == LayerType::Vector {
                let opts = QueryOptions {
                    bbox: Some(bbox.clone()),
                    filter: cql_parsed.clone(),
                    target_crs: Some(norm_crs.clone()),
                    ..Default::default()
                };
                if let Ok(fc) = svc.query_vector_layer(l, &opts).await {
                    for f in &fc.features {
                        feats.push(rgs_core::feature_to_geojson(f));
                    }
                }
            }
        }
        let body = serde_json::to_vec(&serde_json::json!({
            "type": "FeatureCollection",
            "features": feats,
        }))
        .unwrap_or_default();
        return Ok((body, "application/json; charset=utf-8"));
    }

    let img_fmt = OutputImageFormat::from_mime(format).unwrap_or(OutputImageFormat::Png);
    let override_arc = override_style.map(Arc::new);

    // Fetch all vector/raster data asynchronously first, then run CPU-heavy render + PNG encode
    // inside a bounded `spawn_blocking` pool (sized to CPU cores) to cap peak Pixmap RAM and
    // avoid L3 cache thrashing under heavy bursts.
    static RENDER_SEM: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
    let render_sem = RENDER_SEM.get_or_init(|| {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).max(2);
        Arc::new(tokio::sync::Semaphore::new(cores))
    });

    enum LayerPayload {
        Vector(Vec<Arc<rgs_core::Feature>>, Arc<rgs_style::StyleDef>),
        Raster(Arc<rgs_core::RasterData>, Arc<rgs_style::StyleDef>),
    }
    let mut payloads: Vec<LayerPayload> = Vec::with_capacity(resolved.len());
    for (l, st) in &resolved {
        match l.layer_type {
            LayerType::Vector => {
                let opts = QueryOptions {
                    bbox: Some(bbox.clone()),
                    filter: cql_parsed.clone(),
                    target_crs: Some(norm_crs.clone()),
                    ..Default::default()
                };
                let (schema, features) = svc
                    .query_vector_layer_arc(l, &opts)
                    .await
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
                let style = override_arc
                    .clone()
                    .unwrap_or_else(|| svc.resolve_style_def_arc(st, l.layer_type, &schema.geometry_type));
                payloads.push(LayerPayload::Vector(features, style));
            }
            LayerType::Raster => {
                let raster = svc
                    .read_raster_layer_arc(l, Some(bbox))
                    .await
                    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
                let style = override_arc
                    .clone()
                    .unwrap_or_else(|| svc.resolve_style_def_arc(st, LayerType::Raster, "Raster"));
                payloads.push(LayerPayload::Raster(raster, style));
            }
            LayerType::Wms | LayerType::Wmts => {}
        }
    }

    let _permit = render_sem
        .acquire()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let bbox_c = bbox.clone();
    let norm_crs_c = norm_crs.clone();
    let crs_reg = svc.crs.clone();
    let bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let mut canvas = MapCanvas::new(width, height, bbox_c, bg).map_err(|e| e.to_string())?;
        for item in payloads {
            match item {
                LayerPayload::Vector(features, style) => {
                    canvas.render_features_arc(&features, &style, Some(&styles_dir));
                }
                LayerPayload::Raster(raster, style) => {
                    let r_crs = CrsRegistry::normalize_code(&raster.crs);
                    if r_crs != norm_crs_c {
                        let tf = crs_reg.make_transform(&norm_crs_c, &r_crs);
                        canvas.render_raster_reprojected(&raster, &style, Some(&styles_dir), tf.as_ref());
                    } else {
                        canvas.render_raster(&raster, &style, Some(&styles_dir));
                    }
                }
            }
        }
        canvas.encode(img_fmt).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("Render task failed: {e}")))?
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok((bytes, img_fmt.mime()))
}

async fn get_map(
    svc: &AppServices,
    ws: Option<&str>,
    _headers: &HeaderMap,
    params: &BTreeMap<String, String>,
    ver: &str,
    auth: &rgs_security::AuthContext,
) -> Response {
    let layers_raw = query_param(params, "layers").unwrap_or("");
    if layers_raw.is_empty() {
        return xml_error(StatusCode::BAD_REQUEST, ver, "MissingParameterValue", "layers", "LAYERS is required");
    }
    let layer_names: Vec<String> = layers_raw
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let style_names: Vec<String> = query_param(params, "styles")
        .unwrap_or("")
        .split(',')
        .map(|s| s.trim().to_string())
        .collect();

    let raw_crs = query_param(params, "crs")
        .or_else(|| query_param(params, "srs"))
        .unwrap_or("EPSG:4326");
    let norm_crs = CrsRegistry::normalize_code(raw_crs);
    let swap_axes = ver == "1.3.0" && svc.crs.is_lat_lon_axis_order(raw_crs) && !raw_crs.eq_ignore_ascii_case("CRS:84");

    let bbox = query_param(params, "bbox")
        .and_then(|s| parse_bbox_kvp(s, &norm_crs, swap_axes))
        .unwrap_or_else(|| {
            if let Some(l) = svc.resolve_layer(ws, &layer_names[0]) {
                svc.layer_bbox_in_crs(&l, &norm_crs)
            } else {
                BoundingBox::default()
            }
        });
    let width: u32 = query_param(params, "width").and_then(|s| s.parse().ok()).unwrap_or(512).clamp(1, 4096);
    let height: u32 = query_param(params, "height").and_then(|s| s.parse().ok()).unwrap_or(512).clamp(1, 4096);
    let format = query_param(params, "format").unwrap_or("image/png");
    let transparent = query_param(params, "transparent")
        .map(|s| s.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let bgcolor = query_param(params, "bgcolor").map(|s| {
        let hex = s.trim_start_matches("0x").trim_start_matches("0X");
        Rgba::from_hex(hex)
    });
    let cql = query_param(params, "cql_filter");
    let sld_body = query_param(params, "sld_body");

    if format.to_lowercase().contains("openlayers") {
        let l = layer_names.join(",");
        let pfx = svc.effective_prefix(_headers);
        let html = format!(
            r#"<!DOCTYPE html><html><head><meta charset="utf-8"><title>OpenLayers Preview: {0}</title>
<link rel="icon" type="image/svg+xml" href="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'%3E%3Crect width='32' height='32' rx='8' fill='%230284c7'/%3E%3Ccircle cx='16' cy='16' r='9' fill='none' stroke='%23fff' stroke-width='2'/%3E%3Cpath d='M7 16h18M16 7c3 3 4 6 4 9s-1 6-4 9M16 7c-3 3-4 6-4 9s1 6 4 9' fill='none' stroke='%23fff' stroke-width='1.5'/%3E%3C/svg%3E"/>
<link rel="stylesheet" href="{pfx}/web/static/ol.css"/>
<style>
  html,body{{margin:0;height:100%;font-family:system-ui,sans-serif;background:#fff;display:flex;flex-direction:column}}
  .bar{{padding:10px 16px;background:#fff;border-bottom:1px solid #e2e8f0;color:#0f172a;font-size:13px;display:flex;justify-content:space-between;align-items:center;box-shadow:0 1px 4px rgba(15,23,42,0.05)}}
  .bar a{{color:#0284c7;font-weight:600;text-decoration:none}}
  #map{{flex:1;background:#ffffff}}
  .ol-viewport{{background:#ffffff!important}}
  .ol-control button{{background-color:rgba(2,132,199,0.94)!important;color:#fff!important;border-radius:8px!important;font-weight:700!important;cursor:pointer}}
  .ol-control button:hover,.ol-control button:focus{{background-color:#0369a1!important}}
  .ol-mouse-position{{top:10px;right:48px;background:rgba(255,255,255,0.94);border:1px solid #e2e8f0;border-radius:999px;padding:4px 10px;font-family:monospace;font-size:11px;color:#0f172a;box-shadow:0 2px 8px rgba(15,23,42,0.08)}}
  .ol-popup{{position:relative;margin-bottom:0;background:#fff;border:1px solid #cbd5e1;border-radius:14px;box-shadow:0 14px 32px rgba(15,23,42,0.18);min-width:260px;max-width:360px;overflow:visible;font-size:12px;color:#1e293b}}
  .ol-popup::before,.ol-popup::after{{content:"";position:absolute;left:50%;width:0;height:0;pointer-events:none}}
  .ol-popup::before{{bottom:-11px;margin-left:-11px;border-left:11px solid transparent;border-right:11px solid transparent;border-top:11px solid #cbd5e1}}
  .ol-popup::after{{bottom:-9.5px;margin-left:-10px;border-left:10px solid transparent;border-right:10px solid transparent;border-top:10px solid #fff}}
  .ol-click-pin{{width:12px;height:12px;border-radius:50%;background:#0284c7;border:2.5px solid #fff;box-shadow:0 0 0 2px rgba(2,132,199,0.45),0 2px 6px rgba(15,23,42,0.35);pointer-events:none}}
  .ol-popup-header{{display:flex;align-items:center;justify-content:space-between;gap:12px;padding:12px 14px 10px 16px;background:#f8fafc;border-bottom:1px solid #e2e8f0;border-radius:13px 13px 0 0}}
  .ol-popup-title{{font-size:12.5px;font-weight:700;color:#182230}}
  .ol-popup-close{{display:inline-flex;align-items:center;justify-content:center;width:28px;height:28px;padding:0;border-radius:8px;border:1px solid #cbd5e1;background:#fff;color:#475569;font-size:18px;font-weight:600;line-height:1;cursor:pointer}}
  .ol-popup-close:hover{{background:#ffe4e6;border-color:#e11d48;color:#9f1239}}
  .ol-popup-body{{padding:12px 16px 14px;max-height:230px;overflow:auto;border-radius:0 0 13px 13px}}
  .ol-popup table{{border-collapse:collapse;width:100%;font-size:11px}}
  .ol-popup th,.ol-popup td{{border-bottom:1px solid #e2e8f0;text-align:left;padding:3px 6px}}
</style></head>
<body>
<div class="bar"><span>OpenLayers 10 Preview: <strong>{0}</strong> ({1})</span><a href="{pfx}/web/preview?layer={0}">Open Full Layer Preview →</a></div>
<div id="map"></div>
<div id="click-pin" class="ol-click-pin" style="display:none"></div>
<div id="popup" class="ol-popup" style="display:none"><div class="ol-popup-header"><span class="ol-popup-title">Feature Info</span><button type="button" class="ol-popup-close" id="popup-close" title="Close" aria-label="Close popup">×</button></div><div id="popup-content" class="ol-popup-body"></div></div>
<script src="{pfx}/web/static/ol.js"></script>
<script>
const extent = [{2},{3},{4},{5}];
const projCode = {crs_json};
let projection = ol.proj.get(projCode);
if (!projection) {{
  projection = new ol.proj.Projection({{ code: projCode, units: 'm', extent }});
  ol.proj.addProjection(projection);
}}
const source = new ol.source.ImageWMS({{
  url: '{pfx}/wms',
  params: {{ LAYERS: {layer_json}, VERSION: '1.1.1', FORMAT: 'image/png', TRANSPARENT: true, BGCOLOR: '0xFFFFFF' }},
  ratio: 1,
  serverType: 'geoserver'
}});
const layer = new ol.layer.Image({{ source }});
const popupEl = document.getElementById('popup');
const popupBody = document.getElementById('popup-content');
const popupClose = document.getElementById('popup-close');
const pinEl = document.getElementById('click-pin');
const pinOverlay = new ol.Overlay({{ element: pinEl, positioning: 'center-center', stopEvent: false }});
const overlay = new ol.Overlay({{ element: popupEl, positioning: 'bottom-center', offset: [0, -14], stopEvent: true, autoPan: {{ margin: 48, animation: {{ duration: 150 }} }} }});
function hidePop() {{ popupEl.style.display = 'none'; pinEl.style.display = 'none'; overlay.setPosition(undefined); pinOverlay.setPosition(undefined); }}
popupClose.onclick = hidePop;
const map = new ol.Map({{
  target: 'map',
  layers: [layer],
  overlays: [pinOverlay, overlay],
  controls: ol.control.defaults.defaults({{ attribution: false }}).extend([new ol.control.ScaleLine(), new ol.control.FullScreen(), new ol.control.MousePosition({{ coordinateFormat: ol.coordinate.createStringXY(4), projection: projection, placeholder: 'Hover map' }})]),
  view: new ol.View({{ projection: projection, center: [(extent[0]+extent[2])/2, (extent[1]+extent[3])/2], smoothResolutionConstraint: true, constrainResolution: false }})
}});
map.getView().fit(extent, {{ padding: [20,20,20,20], duration: 0 }});
function escHtml(s) {{ return String(s).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;'); }}
map.on('singleclick', evt => {{
  const res = map.getView().getResolution();
  const url = source.getFeatureInfoUrl(evt.coordinate, res, projection, {{ INFO_FORMAT: 'application/json', FEATURE_COUNT: 5 }});
  if (!url) return;
  fetch(url).then(r => r.json()).then(d => {{
    if (!d.features || !d.features.length) {{ hidePop(); return; }}
    popupBody.innerHTML = d.features.map(f => `<strong>${{escHtml(f.id)}}</strong><table>${{Object.entries(f.properties||{{}}).map(([k,v])=>`<tr><th>${{escHtml(k)}}</th><td>${{escHtml(v)}}</td></tr>`).join('')}}</table>`).join('');
    pinEl.style.display = 'block';
    pinOverlay.setPosition(evt.coordinate);
    popupEl.style.display='block';
    overlay.setPosition(evt.coordinate);
  }}).catch(hidePop);
}});
</script></body></html>"#,
            xml_escape(&l),
            xml_escape(&norm_crs),
            bbox.minx, bbox.miny, bbox.maxx, bbox.maxy,
            layer_json = serde_json::to_string(&l).unwrap_or_default(),
            crs_json = serde_json::to_string(&norm_crs).unwrap_or_default(),
        );
        return (StatusCode::OK, [(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response();
    }

    // Handle XML Filter query parameter fallback
    let effective_cql = cql.map(|s| s.to_string()).or_else(|| {
        query_param(params, "filter").and_then(|fx| {
            let _ = XmlNode::parse(fx).map(|n| parse_ogc_xml_filter(&n));
            None
        })
    });

    match render_map_bytes(
        svc,
        ws,
        &layer_names,
        &style_names,
        &bbox,
        width,
        height,
        format,
        transparent,
        bgcolor,
        effective_cql.as_deref(),
        sld_body,
        auth,
    )
    .await
    {
        Ok((bytes, ct)) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, ct.to_string()),
                (header::CACHE_CONTROL, if sld_body.is_some() { "no-store" } else { "public, max-age=120" }.to_string()),
            ],
            bytes,
        ).into_response(),
        Err((status, msg)) => xml_error(status, ver, "LayerNotDefined", "layers", &msg),
    }
}

async fn get_feature_info(
    svc: &AppServices,
    ws: Option<&str>,
    params: &BTreeMap<String, String>,
    ver: &str,
    auth: &rgs_security::AuthContext,
) -> Response {
    let qlayers = query_param(params, "query_layers")
        .or_else(|| query_param(params, "layers"))
        .unwrap_or("");
    let raw_crs = query_param(params, "crs")
        .or_else(|| query_param(params, "srs"))
        .unwrap_or("EPSG:4326");
    let norm_crs = CrsRegistry::normalize_code(raw_crs);
    let swap_axes = ver == "1.3.0" && svc.crs.is_lat_lon_axis_order(raw_crs) && !raw_crs.eq_ignore_ascii_case("CRS:84");
    let Some(bbox) = query_param(params, "bbox").and_then(|s| parse_bbox_kvp(s, &norm_crs, swap_axes)) else {
        return xml_error(StatusCode::BAD_REQUEST, ver, "MissingParameterValue", "bbox", "BBOX is required");
    };
    let width: f64 = query_param(params, "width").and_then(|s| s.parse::<f64>().ok()).unwrap_or(256.0).max(1.0);
    let height: f64 = query_param(params, "height").and_then(|s| s.parse::<f64>().ok()).unwrap_or(256.0).max(1.0);
    let px: f64 = query_param(params, "i").or_else(|| query_param(params, "x")).and_then(|s| s.parse().ok()).unwrap_or(width / 2.0);
    let py: f64 = query_param(params, "j").or_else(|| query_param(params, "y")).and_then(|s| s.parse().ok()).unwrap_or(height / 2.0);
    let limit: usize = query_param(params, "feature_count").and_then(|s| s.parse().ok()).unwrap_or(5);
    let info_fmt = query_param(params, "info_format").unwrap_or("application/json").to_lowercase();

    let wx = bbox.minx + (px / width) * bbox.width();
    let wy = bbox.maxy - (py / height) * bbox.height();
    let tol_x = (bbox.width() / width) * 6.0;
    let tol_y = (bbox.height() / height) * 6.0;
    let probe_bb = BoundingBox::new(wx - tol_x, wy - tol_y, wx + tol_x, wy + tol_y, &norm_crs);

    let mut found: Vec<serde_json::Value> = Vec::new();
    for lname in qlayers.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        let Some(layer) = svc.resolve_layer(ws, lname) else { continue };
        if !svc.security.can_access_layer(auth, &layer.workspace, &layer.name, "r") {
            continue;
        }
        match layer.layer_type {
            LayerType::Vector => {
                let opts = QueryOptions {
                    bbox: Some(probe_bb.clone()),
                    max_features: Some(limit),
                    target_crs: Some(norm_crs.clone()),
                    ..Default::default()
                };
                if let Ok(fc) = svc.query_vector_layer(&layer, &opts).await {
                    for f in &fc.features {
                        let mut j = rgs_core::feature_to_geojson(f);
                        j["layer"] = serde_json::json!(layer.prefixed_name());
                        found.push(j);
                    }
                }
            }
            LayerType::Raster => {
                if let Ok(r) = svc.read_raster_layer_arc(&layer, Some(&probe_bb)).await {
                    let (rx, ry) = svc.crs.transform_point(&norm_crs, &r.crs, wx, wy).unwrap_or((wx, wy));
                    if let Some(vals) = r.sample(rx, ry, rgs_core::ResampleMethod::Nearest) {
                        let mut props = serde_json::Map::new();
                        for (bi, v) in vals.into_iter().enumerate() {
                            let bname = r.bands.get(bi).map(|b| b.name.clone()).unwrap_or_else(|| format!("BAND_{bi}"));
                            props.insert(bname, v.map(|n| serde_json::json!(n)).unwrap_or(serde_json::Value::Null));
                        }
                        found.push(serde_json::json!({
                            "type": "Feature",
                            "id": format!("{}.pixel", layer.prefixed_name()),
                            "layer": layer.prefixed_name(),
                            "geometry": { "type": "Point", "coordinates": [wx, wy] },
                            "properties": props,
                        }));
                    }
                }
            }
            _ => {}
        }
    }

    if info_fmt.contains("html") {
        let mut html = String::from("<html><body style='font-family:sans-serif;font-size:12px'>");
        if found.is_empty() {
            html.push_str("<p>No features found at this location.</p>");
        } else {
            for f in &found {
                html.push_str(&format!("<h4>{}</h4><table border='1' cellpadding='4' style='border-collapse:collapse'>", f["id"].as_str().unwrap_or("")));
                if let Some(obj) = f["properties"].as_object() {
                    for (k, v) in obj {
                        html.push_str(&format!("<tr><th>{}</th><td>{}</td></tr>", xml_escape(k), xml_escape(&v.to_string())));
                    }
                }
                html.push_str("</table>");
            }
        }
        html.push_str("</body></html>");
        (StatusCode::OK, [(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response()
    } else if info_fmt.contains("plain") {
        let mut txt = String::new();
        for f in &found {
            txt.push_str(&format!("Feature {}:\n", f["id"].as_str().unwrap_or("")));
            if let Some(obj) = f["properties"].as_object() {
                for (k, v) in obj {
                    txt.push_str(&format!("  {k} = {v}\n"));
                }
            }
        }
        if txt.is_empty() {
            txt = "no features were found\n".to_string();
        }
        (StatusCode::OK, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], txt).into_response()
    } else if info_fmt.contains("gml") || info_fmt.contains("xml") {
        let mut xml = String::from(r#"<?xml version="1.0" encoding="UTF-8"?><wfs:FeatureCollection xmlns:wfs="http://www.opengis.net/wfs" xmlns:gml="http://www.opengis.net/gml">"#);
        for f in &found {
            xml.push_str(&format!(r#"<gml:featureMember><feature fid="{}">"#, xml_escape(f["id"].as_str().unwrap_or(""))));
            if let Some(obj) = f["properties"].as_object() {
                for (k, v) in obj {
                    xml.push_str(&format!("<{k}>{}</{k}>", xml_escape(&v.to_string().trim_matches('"'))));
                }
            }
            xml.push_str("</feature></gml:featureMember>");
        }
        xml.push_str("</wfs:FeatureCollection>");
        (StatusCode::OK, [(header::CONTENT_TYPE, "application/vnd.ogc.gml; charset=utf-8")], xml).into_response()
    } else {
        let body = serde_json::json!({
            "type": "FeatureCollection",
            "features": found,
            "totalFeatures": found.len(),
            "numberReturned": found.len(),
            "crs": { "type": "name", "properties": { "name": norm_crs } },
        });
        (StatusCode::OK, [(header::CONTENT_TYPE, "application/json; charset=utf-8")], body.to_string()).into_response()
    }
}

fn get_legend_graphic(
    svc: &AppServices,
    ws: Option<&str>,
    params: &BTreeMap<String, String>,
    _auth: &rgs_security::AuthContext,
) -> Response {
    let layer_name = query_param(params, "layer").unwrap_or("");
    let style_name = query_param(params, "style").unwrap_or("");
    let w: u32 = query_param(params, "width").and_then(|s| s.parse().ok()).unwrap_or(24);
    let h: u32 = query_param(params, "height").and_then(|s| s.parse().ok()).unwrap_or(20);
    let format = query_param(params, "format").unwrap_or("image/png").to_lowercase();

    let (ltype, sname) = if let Some(l) = svc.resolve_layer(ws, layer_name) {
        (l.layer_type, if style_name.is_empty() { l.default_style } else { style_name.to_string() })
    } else {
        (LayerType::Vector, style_name.to_string())
    };
    let def = svc.resolve_style_def(&sname, ltype, "Polygon");
    if format.contains("json") {
        let json = rgs_style::style_def_to_summary_json(&def);
        return (StatusCode::OK, [(header::CONTENT_TYPE, "application/json")], json.to_string()).into_response();
    }
    match render_legend_graphic(&def, w, h) {
        Ok(png) => (StatusCode::OK, [(header::CONTENT_TYPE, "image/png")], png).into_response(),
        Err(e) => xml_error(StatusCode::INTERNAL_SERVER_ERROR, "1.3.0", "InternalError", "legend", &e.to_string()),
    }
}

fn describe_layer(
    svc: &AppServices,
    ws: Option<&str>,
    params: &BTreeMap<String, String>,
    _auth: &rgs_security::AuthContext,
) -> Response {
    let layers = query_param(params, "layers").unwrap_or("");
    let mut items = String::new();
    for lname in layers.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if let Some(l) = svc.resolve_layer(ws, lname) {
            let ows_type = if l.layer_type == LayerType::Raster { "WCS" } else { "WFS" };
            items.push_str(&format!(
                r#"<LayerDescription name="{0}" owsType="{ows_type}"><Query typeName="{0}"/></LayerDescription>"#,
                xml_escape(&l.prefixed_name())
            ));
        }
    }
    let xml = format!(r#"<?xml version="1.0" encoding="UTF-8"?><WMS_DescribeLayerResponse version="1.1.1">{items}</WMS_DescribeLayerResponse>"#);
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml")], xml).into_response()
}

fn get_styles(
    svc: &AppServices,
    ws: Option<&str>,
    params: &BTreeMap<String, String>,
    _auth: &rgs_security::AuthContext,
) -> Response {
    let layers = query_param(params, "layers").unwrap_or("");
    let first = layers.split(',').next().unwrap_or("").trim();
    if let Some(l) = svc.resolve_layer(ws, first) {
        if let Ok((_, content)) = svc.catalog.read_style_content(&l.default_style) {
            return (StatusCode::OK, [(header::CONTENT_TYPE, "application/vnd.ogc.sld+xml")], content).into_response();
        }
    }
    xml_error(StatusCode::NOT_FOUND, "1.1.1", "LayerNotDefined", "layers", "Style not found")
}
