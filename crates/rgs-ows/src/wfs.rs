use crate::context::{parse_bbox_kvp, query_param, xml_error, AppServices, StoredQuery};
use axum::{
    body::Bytes,
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use geo_types::Geometry;
use rgs_core::xml_util::{xml_escape, XmlNode};
use rgs_core::{
    geometry_to_wkt, parse_cql, parse_ogc_xml_filter, wkt_to_geometry, AttributeValue, CrsRegistry,
    Feature, FeatureCollection, Filter, LayerInfo, LayerType,
};
use rgs_store::QueryOptions;
use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Arc;
use std::time::Instant;

pub async fn handle_wfs(
    svc: Arc<AppServices>,
    ws: Option<String>,
    headers: HeaderMap,
    params: BTreeMap<String, String>,
    body: Option<Bytes>,
) -> Response {
    let t0 = Instant::now();
    let body_xml = body
        .as_ref()
        .and_then(|b| std::str::from_utf8(b).ok())
        .filter(|s| s.trim_start().starts_with('<'))
        .and_then(|s| XmlNode::parse(s).ok());

    let req = query_param(&params, "request")
        .map(|s| s.to_uppercase())
        .or_else(|| body_xml.as_ref().map(|n| n.local_name().to_uppercase()))
        .unwrap_or_else(|| "GETCAPABILITIES".to_string());
    let ver = query_param(&params, "version")
        .map(|s| s.to_string())
        .or_else(|| body_xml.as_ref().and_then(|n| n.attr("version").map(|s| s.to_string())))
        .unwrap_or_else(|| "2.0.0".to_string());

    let auth = svc.authenticate(&headers, &params);
    if !svc.security.can_access_service(&auth, "wfs", &req) {
        svc.stats.record("WFS", 403, t0.elapsed().as_millis() as u64);
        return xml_error(StatusCode::FORBIDDEN, &ver, "AccessDenied", "service", "WFS operation forbidden");
    }
    if !svc.catalog.read(|d| d.services.wfs.enabled) {
        return xml_error(StatusCode::SERVICE_UNAVAILABLE, &ver, "ServiceDisabled", "WFS", "WFS service is disabled");
    }

    let resp = match req.as_str() {
        "GETCAPABILITIES" => get_capabilities(&svc, ws.as_deref(), &headers, &ver, &auth),
        "DESCRIBEFEATURETYPE" => describe_feature_type(&svc, ws.as_deref(), &params, &ver, &auth).await,
        "GETFEATURE" => get_feature(&svc, ws.as_deref(), &params, body_xml.as_ref(), &ver, &auth).await,
        "TRANSACTION" => transaction(&svc, ws.as_deref(), body_xml.as_ref(), &ver, &auth).await,
        "LISTSTOREDQUERIES" => list_stored_queries(&svc, &ver),
        "DESCRIBESTOREDQUERIES" => describe_stored_queries(&svc, &ver),
        "CREATESTOREDQUERY" => create_stored_query(&svc, body_xml.as_ref(), &ver),
        "DROPSTOREDQUERY" => drop_stored_query(&svc, &params, &ver),
        "LOCKFEATURE" => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/xml")],
            format!(r#"<?xml version="1.0" encoding="UTF-8"?><LockFeatureResponse xmlns="http://www.opengis.net/wfs/2.0" lockId="rgs-lock-{}"/>"#, uuid::Uuid::new_v4().simple()),
        ).into_response(),
        _ => xml_error(StatusCode::BAD_REQUEST, &ver, "OperationNotSupported", "request", &format!("Unsupported WFS request: {req}")),
    };
    svc.stats.record("WFS", resp.status().as_u16(), t0.elapsed().as_millis() as u64);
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
        Some(w) => format!("{base}/{w}/wfs"),
        None => format!("{base}/wfs"),
    };
    let wfs_cfg = svc.catalog.read(|d| d.services.wfs.clone());
    let layers: Vec<LayerInfo> = svc.catalog.read(|d| {
        d.layers
            .values()
            .filter(|l| l.enabled && l.advertised && l.layer_type == LayerType::Vector)
            .filter(|l| ws.map(|w| l.workspace == w).unwrap_or(true))
            .filter(|l| svc.security.can_access_layer(auth, &l.workspace, &l.name, "r"))
            .cloned()
            .collect()
    });

    let mut fts_xml = String::new();
    for l in &layers {
        let ll = svc.layer_bbox_in_crs(l, "EPSG:4326");
        let (title, srs) = svc
            .resolve_feature_type(l)
            .map(|f| (f.title, f.srs))
            .unwrap_or_else(|| (l.name.clone(), "EPSG:4326".into()));
        fts_xml.push_str(&format!(
            r#"    <FeatureType>
      <Name>{}</Name>
      <Title>{}</Title>
      <DefaultCRS>urn:ogc:def:crs:{}</DefaultCRS>
      <OtherCRS>urn:ogc:def:crs:EPSG::3857</OtherCRS>
      <OutputFormats>
        <Format>application/json</Format>
        <Format>application/gml+xml; version=3.2</Format>
        <Format>text/xml; subtype=gml/3.1.1</Format>
        <Format>GML2</Format>
        <Format>csv</Format>
        <Format>SHAPE-ZIP</Format>
        <Format>application/geopackage+sqlite3</Format>
        <Format>application/vnd.google-earth.kml+xml</Format>
      </OutputFormats>
      <ows:WGS84BoundingBox>
        <ows:LowerCorner>{} {}</ows:LowerCorner>
        <ows:UpperCorner>{} {}</ows:UpperCorner>
      </ows:WGS84BoundingBox>
    </FeatureType>
"#,
            xml_escape(&l.prefixed_name()),
            xml_escape(&title),
            xml_escape(&srs.replace(':', "::")),
            ll.minx, ll.miny, ll.maxx, ll.maxy
        ));
    }

    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<wfs:WFS_Capabilities version="{ver}" xmlns:wfs="http://www.opengis.net/wfs/2.0" xmlns:ows="http://www.opengis.net/ows/1.1" xmlns:xlink="http://www.w3.org/1999/xlink">
  <ows:ServiceIdentification>
    <ows:Title>{}</ows:Title>
    <ows:Abstract>{}</ows:Abstract>
    <ows:ServiceType>WFS</ows:ServiceType>
    <ows:ServiceTypeVersion>2.0.0</ows:ServiceTypeVersion>
    <ows:ServiceTypeVersion>1.1.0</ows:ServiceTypeVersion>
    <ows:ServiceTypeVersion>1.0.0</ows:ServiceTypeVersion>
    <ows:Fees>{}</ows:Fees>
    <ows:AccessConstraints>{}</ows:AccessConstraints>
  </ows:ServiceIdentification>
  <ows:OperationsMetadata>
    <ows:Operation name="GetCapabilities"><ows:DCP><ows:HTTP><ows:Get xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
    <ows:Operation name="DescribeFeatureType"><ows:DCP><ows:HTTP><ows:Get xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
    <ows:Operation name="GetFeature"><ows:DCP><ows:HTTP><ows:Get xlink:href="{ep}"/><ows:Post xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
    <ows:Operation name="Transaction"><ows:DCP><ows:HTTP><ows:Post xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
    <ows:Operation name="ListStoredQueries"><ows:DCP><ows:HTTP><ows:Get xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
    <ows:Operation name="DescribeStoredQueries"><ows:DCP><ows:HTTP><ows:Get xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
    <ows:Operation name="CreateStoredQuery"><ows:DCP><ows:HTTP><ows:Post xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
    <ows:Operation name="DropStoredQuery"><ows:DCP><ows:HTTP><ows:Get xlink:href="{ep}"/></ows:HTTP></ows:DCP></ows:Operation>
  </ows:OperationsMetadata>
  <FeatureTypeList>
{fts_xml}  </FeatureTypeList>
</wfs:WFS_Capabilities>"#,
        xml_escape(&wfs_cfg.title),
        xml_escape(&wfs_cfg.abstract_text),
        xml_escape(&wfs_cfg.fees),
        xml_escape(&wfs_cfg.access_constraints),
        ver = xml_escape(ver),
        ep = xml_escape(&ep),
    );
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response()
}

async fn describe_feature_type(
    svc: &AppServices,
    ws: Option<&str>,
    params: &BTreeMap<String, String>,
    ver: &str,
    auth: &rgs_security::AuthContext,
) -> Response {
    let tname = query_param(params, "typenames")
        .or_else(|| query_param(params, "typename"))
        .unwrap_or("");
    let fmt = query_param(params, "outputformat").unwrap_or("xml").to_lowercase();
    let Some(layer) = svc.resolve_layer(ws, tname) else {
        return xml_error(StatusCode::NOT_FOUND, ver, "InvalidParameterValue", "typeName", &format!("FeatureType '{tname}' not found"));
    };
    if !svc.security.can_access_layer(auth, &layer.workspace, &layer.name, "r") {
        return xml_error(StatusCode::FORBIDDEN, ver, "AccessDenied", "typeName", "Forbidden");
    }
    let fc = match svc.query_vector_layer(&layer, &QueryOptions { max_features: Some(0), ..Default::default() }).await {
        Ok(c) => c,
        Err(e) => return xml_error(StatusCode::INTERNAL_SERVER_ERROR, ver, "InternalError", "store", &e.to_string()),
    };

    if fmt.contains("json") {
        let mut props: Vec<serde_json::Value> = vec![serde_json::json!({
            "name": fc.schema.geometry_column,
            "minOccurs": 0,
            "maxOccurs": 1,
            "nillable": true,
            "type": format!("gml:{}", fc.schema.geometry_type),
            "localType": fc.schema.geometry_type,
        })];
        for a in &fc.schema.attributes {
            props.push(serde_json::json!({
                "name": a.name,
                "minOccurs": 0,
                "maxOccurs": 1,
                "nillable": a.nullable,
                "type": a.kind.xsd_type(),
                "localType": a.kind.json_schema_type(),
            }));
        }
        let body = serde_json::json!({
            "elementFormDefault": "qualified",
            "targetNamespace": format!("http://rustgeoserver.local/{}", layer.workspace),
            "targetPrefix": layer.workspace,
            "featureTypes": [{ "typeName": layer.name, "properties": props }],
        });
        return (StatusCode::OK, [(header::CONTENT_TYPE, "application/json; charset=utf-8")], body.to_string()).into_response();
    }

    let mut elements = format!(
        r#"<xsd:element maxOccurs="1" minOccurs="0" name="{}" nillable="true" type="gml:GeometryPropertyType"/>"#,
        xml_escape(&fc.schema.geometry_column)
    );
    for a in &fc.schema.attributes {
        elements.push_str(&format!(
            r#"<xsd:element maxOccurs="1" minOccurs="0" name="{}" nillable="{}" type="{}"/>"#,
            xml_escape(&a.name),
            a.nullable,
            a.kind.xsd_type()
        ));
    }
    let xsd = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns:gml="http://www.opengis.net/gml/3.2" elementFormDefault="qualified" targetNamespace="http://rustgeoserver.local/{ws}">
  <xsd:complexType name="{n}Type">
    <xsd:complexContent>
      <xsd:extension base="gml:AbstractFeatureType">
        <xsd:sequence>{elements}</xsd:sequence>
      </xsd:extension>
    </xsd:complexContent>
  </xsd:complexType>
  <xsd:element name="{n}" substitutionGroup="gml:AbstractFeature" type="{ws}:{n}Type"/>
</xsd:schema>"#,
        ws = xml_escape(&layer.workspace),
        n = xml_escape(&layer.name),
    );
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xsd).into_response()
}

async fn get_feature(
    svc: &AppServices,
    ws: Option<&str>,
    params: &BTreeMap<String, String>,
    body_xml: Option<&XmlNode>,
    ver: &str,
    auth: &rgs_security::AuthContext,
) -> Response {
    let mut tname = query_param(params, "typenames")
        .or_else(|| query_param(params, "typename"))
        .map(|s| s.to_string())
        .unwrap_or_default();
    let mut max_features = query_param(params, "count")
        .or_else(|| query_param(params, "maxfeatures"))
        .and_then(|s| s.parse::<usize>().ok());
    let start_index = query_param(params, "startindex")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let output_fmt = query_param(params, "outputformat")
        .map(|s| s.to_string())
        .or_else(|| body_xml.and_then(|n| n.attr("outputFormat").map(|s| s.to_string())))
        .unwrap_or_else(|| "application/gml+xml; version=3.2".to_string());
    let result_type = query_param(params, "resulttype").unwrap_or("results").to_lowercase();
    let srs_name = query_param(params, "srsname").map(CrsRegistry::normalize_code);

    let mut filter: Option<Filter> = None;
    if let Some(qnode) = body_xml.and_then(|n| n.child("Query")) {
        if tname.is_empty() {
            tname = qnode.attr("typeNames").or_else(|| qnode.attr("typeName")).unwrap_or("").to_string();
        }
        if let Some(fnod) = qnode.child("Filter") {
            filter = Some(parse_ogc_xml_filter(fnod));
        }
    }
    if let Some(cql) = query_param(params, "cql_filter") {
        if let Ok(f) = parse_cql(cql) {
            filter = Some(f);
        } else {
            return xml_error(StatusCode::BAD_REQUEST, ver, "InvalidParameterValue", "cql_filter", "Invalid CQL_FILTER syntax");
        }
    } else if let Some(fx) = query_param(params, "filter") {
        if let Ok(n) = XmlNode::parse(fx) {
            filter = Some(parse_ogc_xml_filter(&n));
        }
    }
    if let Some(fids) = query_param(params, "featureid").or_else(|| query_param(params, "resourceid")) {
        let ids: Vec<String> = fids.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        if !ids.is_empty() {
            filter = Some(Filter::FeatureIds(ids));
        }
    }

    let Some(layer) = svc.resolve_layer(ws, tname.split(',').next().unwrap_or("").trim()) else {
        return xml_error(StatusCode::NOT_FOUND, ver, "InvalidParameterValue", "typeNames", &format!("FeatureType '{tname}' not found"));
    };
    if !svc.security.can_access_layer(auth, &layer.workspace, &layer.name, "r") {
        return xml_error(StatusCode::FORBIDDEN, ver, "AccessDenied", "typeNames", "Forbidden");
    }

    let bbox = query_param(params, "bbox").and_then(|s| parse_bbox_kvp(s, "EPSG:4326", false));
    let prop_names = query_param(params, "propertyname")
        .map(|s| s.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect());
    let sort_by = query_param(params, "sortby").map(|s| {
        let mut sp = s.split_whitespace();
        let col = sp.next().unwrap_or("").to_string();
        let asc = sp.next().map(|d| !d.eq_ignore_ascii_case("D")).unwrap_or(true);
        (col, asc)
    });

    if result_type == "hits" {
        max_features = None;
    }

    let opts = QueryOptions {
        bbox,
        filter,
        max_features,
        start_index,
        property_names: prop_names,
        sort_by,
        target_crs: srs_name,
    };

    let fc = match svc.query_vector_layer(&layer, &opts).await {
        Ok(c) => c,
        Err(e) => return xml_error(StatusCode::INTERNAL_SERVER_ERROR, ver, "InternalError", "store", &e.to_string()),
    };

    if result_type == "hits" {
        let total = fc.total_matched.unwrap_or(fc.features.len());
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<wfs:FeatureCollection xmlns:wfs="http://www.opengis.net/wfs/2.0" numberMatched="{total}" numberOfFeatures="{total}" numberReturned="0"/>"#
        );
        return (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response();
    }

    encode_feature_collection(&fc, &layer, &output_fmt)
}

pub fn encode_feature_collection(fc: &FeatureCollection, layer: &LayerInfo, output_fmt: &str) -> Response {
    let fl = output_fmt.to_lowercase();
    if fl.contains("json") || fl.contains("geojson") {
        let mut json = fc.to_geojson();
        json["crs"] = serde_json::json!({ "type": "name", "properties": { "name": fc.schema.crs } });
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            json.to_string(),
        )
            .into_response();
    }
    if fl.contains("csv") {
        let mut wtr = csv::Writer::from_writer(Vec::new());
        let mut headers = vec!["FID".to_string(), "the_geom".to_string()];
        for a in &fc.schema.attributes {
            headers.push(a.name.clone());
        }
        let _ = wtr.write_record(&headers);
        for f in &fc.features {
            let mut row = vec![
                f.id.clone(),
                f.geometry.as_ref().map(geometry_to_wkt).unwrap_or_default(),
            ];
            for a in &fc.schema.attributes {
                row.push(f.get_property(&a.name).map(|v| v.as_string_lossy()).unwrap_or_default());
            }
            let _ = wtr.write_record(&row);
        }
        let bytes = wtr.into_inner().unwrap_or_default();
        return (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
                (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{}.csv\"", layer.name)),
            ],
            bytes,
        )
            .into_response();
    }
    if fl.contains("kml") {
        let mut xml = String::from(r#"<?xml version="1.0" encoding="UTF-8"?><kml xmlns="http://www.opengis.net/kml/2.2"><Document>"#);
        xml.push_str(&format!("<name>{}</name>", xml_escape(&layer.name)));
        for f in &fc.features {
            xml.push_str(&format!("<Placemark><name>{}</name><description>", xml_escape(&f.id)));
            for (k, v) in &f.properties {
                xml.push_str(&format!("{}={}; ", xml_escape(k), xml_escape(&v.as_string_lossy())));
            }
            xml.push_str("</description>");
            if let Some(g) = &f.geometry {
                xml.push_str(&geom_to_kml(g));
            }
            xml.push_str("</Placemark>");
        }
        xml.push_str("</Document></kml>");
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/vnd.google-earth.kml+xml; charset=utf-8")],
            xml,
        )
            .into_response();
    }
    if fl.contains("shape-zip") || fl.contains("shapefile") {
        return encode_shape_zip(fc, &layer.name);
    }
    if fl.contains("geopackage") || fl.contains("gpkg") {
        return encode_gpkg_export(fc, &layer.name);
    }

    // Default: GML 3.2 / 3.1.1 / 2
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<wfs:FeatureCollection xmlns:wfs="http://www.opengis.net/wfs/2.0" xmlns:gml="http://www.opengis.net/gml/3.2" xmlns:{ws}="http://rustgeoserver.local/{ws}" numberMatched="{m}" numberReturned="{r}">"#,
        ws = xml_escape(&layer.workspace),
        m = fc.total_matched.unwrap_or(fc.features.len()),
        r = fc.features.len(),
    );
    for f in &fc.features {
        xml.push_str(&format!(
            r#"<wfs:member><{ws}:{n} gml:id="{fid}">"#,
            ws = xml_escape(&layer.workspace),
            n = xml_escape(&layer.name),
            fid = xml_escape(&f.id),
        ));
        if let Some(g) = &f.geometry {
            xml.push_str(&format!(
                r#"<{ws}:{gc}>{}</{ws}:{gc}>"#,
                geom_to_gml3(g, &fc.schema.crs),
                ws = xml_escape(&layer.workspace),
                gc = xml_escape(&fc.schema.geometry_column)
            ));
        }
        for (k, v) in &f.properties {
            if !v.is_null() {
                xml.push_str(&format!(
                    "<{ws}:{k}>{}</{ws}:{k}>",
                    xml_escape(&v.as_string_lossy()),
                    ws = xml_escape(&layer.workspace),
                    k = xml_escape(k)
                ));
            }
        }
        xml.push_str(&format!("</{}:{n}></wfs:member>", xml_escape(&layer.workspace), n = xml_escape(&layer.name)));
    }
    xml.push_str("</wfs:FeatureCollection>");
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/gml+xml; version=3.2; charset=utf-8")], xml).into_response()
}

fn encode_shape_zip(fc: &FeatureCollection, layer_name: &str) -> Response {
    let Ok(tmp) = tempfile::tempdir() else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Failed to allocate temp dir").into_response();
    };
    let shp_path = tmp.path().join(format!("{layer_name}.shp"));
    let mut table_builder = shapefile::dbase::TableWriterBuilder::new();
    for a in &fc.schema.attributes {
        let short_name: String = a.name.chars().take(10).collect();
        let Ok(fname) = shapefile::dbase::FieldName::try_from(short_name.as_str()) else { continue };
        table_builder = table_builder.add_character_field(fname, 80);
    }
    let write_res = shapefile::Writer::from_path(&shp_path, table_builder).and_then(|mut writer| {
        for f in &fc.features {
            let mut rec = shapefile::dbase::Record::default();
            for a in &fc.schema.attributes {
                let short_name: String = a.name.chars().take(10).collect();
                let val: String = f
                    .get_property(&a.name)
                    .map(|v| v.as_string_lossy())
                    .unwrap_or_default()
                    .chars()
                    .take(80)
                    .collect();
                rec.insert(short_name, shapefile::dbase::FieldValue::Character(Some(val)));
            }
            if let Some(Geometry::Point(p)) = &f.geometry {
                writer.write_shape_and_record(&shapefile::Point::new(p.x(), p.y()), &rec)?;
            } else if let Some(Geometry::Polygon(p)) = &f.geometry {
                let ring: Vec<shapefile::Point> = p.exterior().0.iter().map(|c| shapefile::Point::new(c.x, c.y)).collect();
                writer.write_shape_and_record(&shapefile::Polygon::new(shapefile::PolygonRing::Outer(ring)), &rec)?;
            } else if let Some(Geometry::MultiPolygon(mp)) = &f.geometry {
                let rings: Vec<shapefile::PolygonRing<shapefile::Point>> = mp.0.iter().map(|p| {
                    shapefile::PolygonRing::Outer(p.exterior().0.iter().map(|c| shapefile::Point::new(c.x, c.y)).collect())
                }).collect();
                writer.write_shape_and_record(&shapefile::Polygon::with_rings(rings), &rec)?;
            } else if let Some(Geometry::LineString(ls)) = &f.geometry {
                let pts: Vec<shapefile::Point> = ls.0.iter().map(|c| shapefile::Point::new(c.x, c.y)).collect();
                writer.write_shape_and_record(&shapefile::Polyline::new(pts), &rec)?;
            } else if let Some(Geometry::MultiLineString(ml)) = &f.geometry {
                let parts: Vec<Vec<shapefile::Point>> = ml.0.iter().map(|l| l.0.iter().map(|c| shapefile::Point::new(c.x, c.y)).collect()).collect();
                writer.write_shape_and_record(&shapefile::Polyline::with_parts(parts), &rec)?;
            }
        }
        Ok(())
    });

    if let Err(e) = write_res {
        return (StatusCode::INTERNAL_SERVER_ERROR, format!("SHAPE-ZIP error: {e}")).into_response();
    }

    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default();
        for ext in ["shp", "shx", "dbf"] {
            let p = tmp.path().join(format!("{layer_name}.{ext}"));
            if let Ok(bytes) = std::fs::read(&p) {
                let _ = zip.start_file(format!("{layer_name}.{ext}"), opts);
                let _ = zip.write_all(&bytes);
            }
        }
        let _ = zip.start_file(format!("{layer_name}.prj"), opts);
        let _ = zip.write_all(r#"GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]]"#.as_bytes());
        let _ = zip.finish();
    }
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/zip".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{layer_name}.zip\"")),
        ],
        cursor.into_inner(),
    )
        .into_response()
}

fn encode_gpkg_export(fc: &FeatureCollection, layer_name: &str) -> Response {
    let Ok(tmp) = tempfile::tempdir() else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "tempdir failed").into_response();
    };
    let path = tmp.path().join(format!("{layer_name}.gpkg"));
    let Ok(conn) = rusqlite::Connection::open(&path) else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "sqlite open failed").into_response();
    };
    let _ = conn.execute_batch(
        "CREATE TABLE gpkg_spatial_ref_sys (srs_name TEXT NOT NULL, srs_id INTEGER PRIMARY KEY, organization TEXT NOT NULL, organization_coordsys_id INTEGER NOT NULL, definition TEXT NOT NULL, description TEXT);
         INSERT INTO gpkg_spatial_ref_sys VALUES ('WGS 84 geodetic', 4326, 'EPSG', 4326, 'GEOGCS[\"WGS 84\"]', '');
         CREATE TABLE gpkg_contents (table_name TEXT PRIMARY KEY, data_type TEXT NOT NULL, identifier TEXT, description TEXT DEFAULT '', last_change DATETIME, min_x DOUBLE, min_y DOUBLE, max_x DOUBLE, max_y DOUBLE, srs_id INTEGER);
         CREATE TABLE gpkg_geometry_columns (table_name TEXT, column_name TEXT, geometry_type_name TEXT, srs_id INTEGER, z TINYINT, m TINYINT);"
    );
    let safe = layer_name.replace('"', "");
    let col_defs: String = fc
        .schema
        .attributes
        .iter()
        .map(|a| format!(", \"{}\" TEXT", a.name.replace('"', "")))
        .collect();
    let _ = conn.execute(&format!("CREATE TABLE \"{safe}\" (fid INTEGER PRIMARY KEY AUTOINCREMENT, geom BLOB{col_defs})"), []);
    let _ = conn.execute(
        "INSERT INTO gpkg_contents (table_name, data_type, identifier, srs_id) VALUES (?1, 'features', ?1, 4326)",
        [&safe],
    );
    let _ = conn.execute(
        "INSERT INTO gpkg_geometry_columns VALUES (?1, 'geom', 'GEOMETRY', 4326, 0, 0)",
        [&safe],
    );
    for f in &fc.features {
        let mut gpb = Vec::new();
        if let Some(g) = &f.geometry {
            gpb.extend_from_slice(b"GP\x00\x01");
            gpb.extend_from_slice(&4326i32.to_le_bytes());
            gpb.extend_from_slice(&rgs_store::wkb::encode_wkb(g));
        }
        let cols: String = fc.schema.attributes.iter().map(|a| format!(", \"{}\"", a.name.replace('"', ""))).collect();
        let placeholders: String = (0..fc.schema.attributes.len()).map(|i| format!(", ?{}", i + 2)).collect();
        let sql = format!("INSERT INTO \"{safe}\" (geom{cols}) VALUES (?1{placeholders})");
        let mut params: Vec<rusqlite::types::Value> = vec![rusqlite::types::Value::Blob(gpb)];
        for a in &fc.schema.attributes {
            params.push(rusqlite::types::Value::Text(f.get_property(&a.name).map(|v| v.as_string_lossy()).unwrap_or_default()));
        }
        let _ = conn.execute(&sql, rusqlite::params_from_iter(params));
    }
    drop(conn);
    let bytes = std::fs::read(&path).unwrap_or_default();
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/geopackage+sqlite3".to_string()),
            (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{layer_name}.gpkg\"")),
        ],
        bytes,
    )
        .into_response()
}

fn geom_to_gml3(geom: &Geometry<f64>, srs: &str) -> String {
    let srs_esc = xml_escape(srs);
    match geom {
        Geometry::Point(p) => format!(r#"<gml:Point srsName="{srs_esc}"><gml:pos>{} {}</gml:pos></gml:Point>"#, p.x(), p.y()),
        Geometry::LineString(ls) => {
            let coords: String = ls.0.iter().map(|c| format!("{} {}", c.x, c.y)).collect::<Vec<_>>().join(" ");
            format!(r#"<gml:LineString srsName="{srs_esc}"><gml:posList>{coords}</gml:posList></gml:LineString>"#)
        }
        Geometry::Polygon(p) => {
            let coords: String = p.exterior().0.iter().map(|c| format!("{} {}", c.x, c.y)).collect::<Vec<_>>().join(" ");
            format!(r#"<gml:Polygon srsName="{srs_esc}"><gml:exterior><gml:LinearRing><gml:posList>{coords}</gml:posList></gml:LinearRing></gml:exterior></gml:Polygon>"#)
        }
        other => format!(r#"<gml:Geometry wkt="{}"/>"#, xml_escape(&geometry_to_wkt(other))),
    }
}

fn geom_to_kml(geom: &Geometry<f64>) -> String {
    match geom {
        Geometry::Point(p) => format!("<Point><coordinates>{},{},0</coordinates></Point>", p.x(), p.y()),
        Geometry::LineString(ls) => {
            let c: String = ls.0.iter().map(|c| format!("{},{},0", c.x, c.y)).collect::<Vec<_>>().join(" ");
            format!("<LineString><coordinates>{c}</coordinates></LineString>")
        }
        Geometry::Polygon(p) => {
            let c: String = p.exterior().0.iter().map(|c| format!("{},{},0", c.x, c.y)).collect::<Vec<_>>().join(" ");
            format!("<Polygon><outerBoundaryIs><LinearRing><coordinates>{c}</coordinates></LinearRing></outerBoundaryIs></Polygon>")
        }
        _ => String::new(),
    }
}

async fn transaction(
    svc: &AppServices,
    ws: Option<&str>,
    body_xml: Option<&XmlNode>,
    ver: &str,
    auth: &rgs_security::AuthContext,
) -> Response {
    let Some(root) = body_xml else {
        return xml_error(StatusCode::BAD_REQUEST, ver, "MissingParameterValue", "body", "WFS-T requires an XML Transaction body");
    };
    let mut inserted_ids = Vec::new();
    let mut total_inserted = 0usize;
    let mut total_updated = 0usize;
    let mut total_deleted = 0usize;

    for op in &root.children {
        match op.local_name() {
            "Insert" => {
                for fnode in &op.children {
                    let lname = fnode.name.clone();
                    let Some(layer) = svc.resolve_layer(ws, &lname) else {
                        return xml_error(StatusCode::NOT_FOUND, ver, "InvalidValue", "Insert", &format!("Layer '{lname}' not found"));
                    };
                    if !svc.security.can_access_layer(auth, &layer.workspace, &layer.name, "w") {
                        return xml_error(StatusCode::FORBIDDEN, ver, "AccessDenied", "Insert", "Write access denied");
                    }
                    let Some(ft) = svc.resolve_feature_type(&layer) else { continue };
                    let Some(ds) = svc.catalog.read(|d| d.data_stores.get(&format!("{}:{}", ft.workspace, ft.store)).cloned()) else { continue };
                    let Ok(store) = svc.stores.get_vector_store(&ds).await else { continue };

                    let mut props = BTreeMap::new();
                    let mut geom = None;
                    for child in &fnode.children {
                        if let Some(g) = parse_gml_geometry_child(child) {
                            geom = Some(g);
                        } else {
                            props.insert(child.local_name().to_string(), AttributeValue::String(child.text.clone()));
                        }
                    }
                    match store.insert(&ft.native_name, vec![Feature::new("", geom, props)]).await {
                        Ok(ids) => {
                            total_inserted += ids.len();
                            inserted_ids.extend(ids);
                        }
                        Err(e) => return xml_error(StatusCode::INTERNAL_SERVER_ERROR, ver, "TransactionFailed", "Insert", &e.to_string()),
                    }
                }
            }
            "Update" => {
                let tname = op.attr("typeName").unwrap_or("");
                let Some(layer) = svc.resolve_layer(ws, tname) else {
                    return xml_error(StatusCode::NOT_FOUND, ver, "InvalidValue", "Update", &format!("Layer '{tname}' not found"));
                };
                if !svc.security.can_access_layer(auth, &layer.workspace, &layer.name, "w") {
                    return xml_error(StatusCode::FORBIDDEN, ver, "AccessDenied", "Update", "Write access denied");
                }
                let Some(ft) = svc.resolve_feature_type(&layer) else { continue };
                let Some(ds) = svc.catalog.read(|d| d.data_stores.get(&format!("{}:{}", ft.workspace, ft.store)).cloned()) else { continue };
                let Ok(store) = svc.stores.get_vector_store(&ds).await else { continue };
                let filter = op.child("Filter").map(parse_ogc_xml_filter).unwrap_or(Filter::False);
                let mut props = BTreeMap::new();
                let mut geom = None;
                for p in op.children_named("Property") {
                    let pname = p.child_text_or("Name", "").or_else(|| p.child_text_or("ValueReference", ""));
                    let val_node = p.child("Value");
                    if let Some(vn) = val_node {
                        if let Some(g) = parse_gml_geometry_child(vn) {
                            geom = Some(g);
                        } else {
                            props.insert(pname, AttributeValue::String(vn.text.clone()));
                        }
                    }
                }
                match store.update(&ft.native_name, &filter, &props, geom).await {
                    Ok(n) => total_updated += n,
                    Err(e) => return xml_error(StatusCode::INTERNAL_SERVER_ERROR, ver, "TransactionFailed", "Update", &e.to_string()),
                }
            }
            "Delete" => {
                let tname = op.attr("typeName").unwrap_or("");
                let Some(layer) = svc.resolve_layer(ws, tname) else {
                    return xml_error(StatusCode::NOT_FOUND, ver, "InvalidValue", "Delete", &format!("Layer '{tname}' not found"));
                };
                if !svc.security.can_access_layer(auth, &layer.workspace, &layer.name, "w") {
                    return xml_error(StatusCode::FORBIDDEN, ver, "AccessDenied", "Delete", "Write access denied");
                }
                let Some(ft) = svc.resolve_feature_type(&layer) else { continue };
                let Some(ds) = svc.catalog.read(|d| d.data_stores.get(&format!("{}:{}", ft.workspace, ft.store)).cloned()) else { continue };
                let Ok(store) = svc.stores.get_vector_store(&ds).await else { continue };
                let filter = op.child("Filter").map(parse_ogc_xml_filter).unwrap_or(Filter::False);
                match store.delete(&ft.native_name, &filter).await {
                    Ok(n) => total_deleted += n,
                    Err(e) => return xml_error(StatusCode::INTERNAL_SERVER_ERROR, ver, "TransactionFailed", "Delete", &e.to_string()),
                }
            }
            _ => {}
        }
    }

    let ids_xml: String = inserted_ids
        .iter()
        .map(|id| format!(r#"<wfs:Feature><ogc:ResourceId rid="{}"/></wfs:Feature>"#, xml_escape(id)))
        .collect();
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<wfs:TransactionResponse version="2.0.0" xmlns:wfs="http://www.opengis.net/wfs/2.0" xmlns:ogc="http://www.opengis.net/fes/2.0">
  <wfs:TransactionSummary>
    <wfs:totalInserted>{total_inserted}</wfs:totalInserted>
    <wfs:totalUpdated>{total_updated}</wfs:totalUpdated>
    <wfs:totalDeleted>{total_deleted}</wfs:totalDeleted>
  </wfs:TransactionSummary>
  <wfs:InsertResults>{ids_xml}</wfs:InsertResults>
</wfs:TransactionResponse>"#
    );
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response()
}

fn parse_gml_geometry_child(node: &XmlNode) -> Option<Geometry<f64>> {
    let gnode = match node.local_name() {
        "Point" | "LineString" | "Polygon" => node,
        _ => node.children.first()?,
    };
    match gnode.local_name() {
        "Point" => {
            let txt = gnode.child_text("pos").or_else(|| gnode.child_text("coordinates"))?;
            let nums: Vec<f64> = txt.split(|c: char| c.is_whitespace() || c == ',').filter_map(|s| s.parse().ok()).collect();
            if nums.len() >= 2 {
                Some(Geometry::Point(geo_types::Point::new(nums[0], nums[1])))
            } else {
                None
            }
        }
        "LineString" => {
            let txt = gnode.child_text("posList").or_else(|| gnode.child_text("coordinates"))?;
            let nums: Vec<f64> = txt.split(|c: char| c.is_whitespace() || c == ',').filter_map(|s| s.parse().ok()).collect();
            let coords: Vec<geo_types::Coord<f64>> = nums.chunks_exact(2).map(|c| geo_types::Coord { x: c[0], y: c[1] }).collect();
            if coords.len() >= 2 {
                Some(Geometry::LineString(geo_types::LineString(coords)))
            } else {
                None
            }
        }
        "Polygon" => {
            let pl = gnode.child("exterior").and_then(|e| e.child("LinearRing")).and_then(|r| r.child_text("posList"))?;
            let nums: Vec<f64> = pl.split_whitespace().filter_map(|s| s.parse().ok()).collect();
            let coords: Vec<geo_types::Coord<f64>> = nums.chunks_exact(2).map(|c| geo_types::Coord { x: c[0], y: c[1] }).collect();
            if coords.len() >= 4 {
                Some(Geometry::Polygon(geo_types::Polygon::new(geo_types::LineString(coords), vec![])))
            } else {
                None
            }
        }
        _ => {
            if gnode.text.contains('(') {
                wkt_to_geometry(&gnode.text).ok()
            } else {
                None
            }
        }
    }
}

trait StrOrElse {
    fn or_else<F: FnOnce() -> String>(self, f: F) -> String;
}
impl StrOrElse for String {
    fn or_else<F: FnOnce() -> String>(self, f: F) -> String {
        if self.is_empty() { f() } else { self }
    }
}

fn list_stored_queries(svc: &AppServices, ver: &str) -> Response {
    let mut items = String::new();
    for e in svc.stored_queries.iter() {
        items.push_str(&format!(
            r#"<StoredQuery id="{}"><Title>{}</Title></StoredQuery>"#,
            xml_escape(&e.id),
            xml_escape(&e.description)
        ));
    }
    let xml = format!(r#"<?xml version="1.0" encoding="UTF-8"?><ListStoredQueriesResponse xmlns="http://www.opengis.net/wfs/2.0" version="{ver}">{items}</ListStoredQueriesResponse>"#);
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml")], xml).into_response()
}

fn describe_stored_queries(svc: &AppServices, ver: &str) -> Response {
    let mut items = String::new();
    for e in svc.stored_queries.iter() {
        items.push_str(&format!(
            r#"<StoredQueryDescription id="{}"><Title>{}</Title></StoredQueryDescription>"#,
            xml_escape(&e.id),
            xml_escape(&e.description)
        ));
    }
    let xml = format!(r#"<?xml version="1.0" encoding="UTF-8"?><DescribeStoredQueriesResponse xmlns="http://www.opengis.net/wfs/2.0" version="{ver}">{items}</DescribeStoredQueriesResponse>"#);
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml")], xml).into_response()
}

fn create_stored_query(svc: &AppServices, body_xml: Option<&XmlNode>, _ver: &str) -> Response {
    let id = body_xml
        .and_then(|n| n.child("StoredQueryDefinition"))
        .and_then(|d| d.attr("id"))
        .unwrap_or("urn:rgs:custom")
        .to_string();
    svc.stored_queries.insert(id.clone(), StoredQuery { id: id.clone(), description: "Custom stored query".into(), query_xml: String::new() });
    let xml = format!(r#"<?xml version="1.0" encoding="UTF-8"?><CreateStoredQueryResponse xmlns="http://www.opengis.net/wfs/2.0" status="OK"><id>{}</id></CreateStoredQueryResponse>"#, xml_escape(&id));
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml")], xml).into_response()
}

fn drop_stored_query(svc: &AppServices, params: &BTreeMap<String, String>, _ver: &str) -> Response {
    if let Some(id) = query_param(params, "id") {
        svc.stored_queries.remove(id);
    }
    (StatusCode::OK, [(header::CONTENT_TYPE, "application/xml")], r#"<?xml version="1.0" encoding="UTF-8"?><DropStoredQueryResponse xmlns="http://www.opengis.net/wfs/2.0" status="OK"/>"#).into_response()
}
