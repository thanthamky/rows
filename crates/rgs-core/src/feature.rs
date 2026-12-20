use crate::model::BoundingBox;
use crate::{CoreError, CoreResult};
use geo::BoundingRect;
use geo_types::Geometry;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use wkt::{ToWkt, TryFromWkt};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AttributeValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Json(serde_json::Value),
}

impl AttributeValue {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            AttributeValue::Int(i) => Some(*i as f64),
            AttributeValue::Float(f) => Some(*f),
            AttributeValue::String(s) => s.trim().parse::<f64>().ok(),
            AttributeValue::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            AttributeValue::Int(i) => Some(*i),
            AttributeValue::Float(f) => Some(*f as i64),
            AttributeValue::String(s) => s.trim().parse::<i64>().ok(),
            AttributeValue::Bool(b) => Some(if *b { 1 } else { 0 }),
            _ => None,
        }
    }

    pub fn as_string_lossy(&self) -> String {
        match self {
            AttributeValue::Null => String::new(),
            AttributeValue::Bool(b) => b.to_string(),
            AttributeValue::Int(i) => i.to_string(),
            AttributeValue::Float(f) => {
                if f.fract() == 0.0 && f.abs() < 1e15 {
                    format!("{:.1}", f)
                } else {
                    f.to_string()
                }
            }
            AttributeValue::String(s) => s.clone(),
            AttributeValue::Json(v) => v.to_string(),
        }
    }

    pub fn as_json(&self) -> serde_json::Value {
        match self {
            AttributeValue::Null => serde_json::Value::Null,
            AttributeValue::Bool(b) => serde_json::Value::Bool(*b),
            AttributeValue::Int(i) => serde_json::json!(i),
            AttributeValue::Float(f) => {
                if f.is_finite() {
                    serde_json::json!(f)
                } else {
                    serde_json::Value::Null
                }
            }
            AttributeValue::String(s) => serde_json::Value::String(s.clone()),
            AttributeValue::Json(v) => v.clone(),
        }
    }

    pub fn from_json(v: &serde_json::Value) -> Self {
        match v {
            serde_json::Value::Null => AttributeValue::Null,
            serde_json::Value::Bool(b) => AttributeValue::Bool(*b),
            serde_json::Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    AttributeValue::Int(i)
                } else if let Some(f) = n.as_f64() {
                    AttributeValue::Float(f)
                } else {
                    AttributeValue::String(n.to_string())
                }
            }
            serde_json::Value::String(s) => AttributeValue::String(s.clone()),
            other => AttributeValue::Json(other.clone()),
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, AttributeValue::Null)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttributeKind {
    String,
    Integer,
    Long,
    Double,
    Boolean,
    Date,
    DateTime,
    Geometry,
    Json,
}

impl AttributeKind {
    pub fn xsd_type(&self) -> &'static str {
        match self {
            AttributeKind::String => "xsd:string",
            AttributeKind::Integer => "xsd:int",
            AttributeKind::Long => "xsd:long",
            AttributeKind::Double => "xsd:double",
            AttributeKind::Boolean => "xsd:boolean",
            AttributeKind::Date => "xsd:date",
            AttributeKind::DateTime => "xsd:dateTime",
            AttributeKind::Geometry => "gml:GeometryPropertyType",
            AttributeKind::Json => "xsd:string",
        }
    }

    pub fn java_binding(&self) -> &'static str {
        match self {
            AttributeKind::String => "java.lang.String",
            AttributeKind::Integer => "java.lang.Integer",
            AttributeKind::Long => "java.lang.Long",
            AttributeKind::Double => "java.lang.Double",
            AttributeKind::Boolean => "java.lang.Boolean",
            AttributeKind::Date => "java.sql.Date",
            AttributeKind::DateTime => "java.sql.Timestamp",
            AttributeKind::Geometry => "org.locationtech.jts.geom.Geometry",
            AttributeKind::Json => "java.lang.String",
        }
    }

    pub fn json_schema_type(&self) -> &'static str {
        match self {
            AttributeKind::Integer | AttributeKind::Long => "integer",
            AttributeKind::Double => "number",
            AttributeKind::Boolean => "boolean",
            AttributeKind::Geometry | AttributeKind::Json => "object",
            _ => "string",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttributeDef {
    pub name: String,
    pub kind: AttributeKind,
    pub nullable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureSchema {
    pub name: String,
    pub geometry_column: String,
    pub geometry_type: String,
    pub crs: String,
    pub attributes: Vec<AttributeDef>,
    pub primary_key: Option<String>,
}

impl FeatureSchema {
    pub fn empty(name: impl Into<String>, crs: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            geometry_column: "the_geom".to_string(),
            geometry_type: "Geometry".to_string(),
            crs: crs.into(),
            attributes: Vec::new(),
            primary_key: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Feature {
    pub id: String,
    pub geometry: Option<Geometry<f64>>,
    pub properties: BTreeMap<String, AttributeValue>,
}

impl Feature {
    pub fn new(
        id: impl Into<String>,
        geometry: Option<Geometry<f64>>,
        properties: BTreeMap<String, AttributeValue>,
    ) -> Self {
        Self {
            id: id.into(),
            geometry,
            properties,
        }
    }

    pub fn bbox(&self, crs: &str) -> Option<BoundingBox> {
        self.geometry.as_ref().and_then(|g| geometry_bbox(g, crs))
    }

    pub fn get_property(&self, name: &str) -> Option<&AttributeValue> {
        if let Some(v) = self.properties.get(name) {
            return Some(v);
        }
        // Case-insensitive fallback matching GeoServer shapefile/PostGIS leniency
        let lower = name.to_lowercase();
        self.properties
            .iter()
            .find(|(k, _)| k.to_lowercase() == lower)
            .map(|(_, v)| v)
    }
}

#[derive(Debug, Clone)]
pub struct FeatureCollection {
    pub schema: FeatureSchema,
    pub features: Vec<Feature>,
    pub total_matched: Option<usize>,
    pub bbox: Option<BoundingBox>,
}

impl FeatureCollection {
    pub fn to_geojson(&self) -> serde_json::Value {
        let feats: Vec<serde_json::Value> = self.features.iter().map(feature_to_geojson).collect();
        let mut root = serde_json::json!({
            "type": "FeatureCollection",
            "features": feats,
        });
        if let Some(total) = self.total_matched {
            root["totalFeatures"] = serde_json::json!(total);
            root["numberMatched"] = serde_json::json!(total);
        }
        root["numberReturned"] = serde_json::json!(self.features.len());
        if let Some(bb) = &self.bbox {
            root["bbox"] = serde_json::json!([bb.minx, bb.miny, bb.maxx, bb.maxy]);
        }
        root
    }
}

pub fn geometry_bbox(geom: &Geometry<f64>, crs: &str) -> Option<BoundingBox> {
    geom.bounding_rect()
        .map(|r| BoundingBox::new(r.min().x, r.min().y, r.max().x, r.max().y, crs))
}

pub fn feature_to_geojson(f: &Feature) -> serde_json::Value {
    let geom_json = f
        .geometry
        .as_ref()
        .map(|g| serde_json::to_value(geojson::Geometry::from(g)).unwrap_or(serde_json::Value::Null))
        .unwrap_or(serde_json::Value::Null);
    let mut props = serde_json::Map::new();
    for (k, v) in &f.properties {
        props.insert(k.clone(), v.as_json());
    }
    serde_json::json!({
        "type": "Feature",
        "id": f.id,
        "geometry": geom_json,
        "properties": props,
    })
}

pub fn geometry_to_wkt(geom: &Geometry<f64>) -> String {
    geom.to_wkt().to_string()
}

pub fn wkt_to_geometry(input: &str) -> CoreResult<Geometry<f64>> {
    // Strip optional SRID=xxxx; prefix (EWKT)
    let trimmed = input.trim();
    let wkt_str = if let Some(idx) = trimmed.find(';') {
        if trimmed[..idx].to_uppercase().starts_with("SRID=") {
            trimmed[idx + 1..].trim()
        } else {
            trimmed
        }
    } else {
        trimmed
    };
    Geometry::<f64>::try_from_wkt_str(wkt_str)
        .map_err(|e| CoreError::InvalidInput(format!("Invalid WKT geometry: {e}")))
}

pub fn geometry_type_name(geom: &Geometry<f64>) -> &'static str {
    match geom {
        Geometry::Point(_) => "Point",
        Geometry::Line(_) | Geometry::LineString(_) => "LineString",
        Geometry::Polygon(_) => "Polygon",
        Geometry::MultiPoint(_) => "MultiPoint",
        Geometry::MultiLineString(_) => "MultiLineString",
        Geometry::MultiPolygon(_) => "MultiPolygon",
        Geometry::GeometryCollection(_) => "GeometryCollection",
        Geometry::Rect(_) => "Polygon",
        Geometry::Triangle(_) => "Polygon",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SampleType {
    U8,
    U16,
    I16,
    I32,
    F32,
    F64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ResampleMethod {
    #[default]
    Nearest,
    Bilinear,
}

#[derive(Debug, Clone)]
pub struct RasterBand {
    pub name: String,
    pub sample_type: SampleType,
    pub data: Vec<f64>,
    pub nodata: Option<f64>,
    pub min: f64,
    pub max: f64,
}

impl RasterBand {
    pub fn new(name: impl Into<String>, sample_type: SampleType, data: Vec<f64>, nodata: Option<f64>) -> Self {
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        for &v in &data {
            if !v.is_finite() {
                continue;
            }
            if let Some(nd) = nodata {
                if (v - nd).abs() <= 1e-6 * (1.0 + nd.abs()) || (nd.is_nan() && v.is_nan()) {
                    continue;
                }
            }
            if v < min {
                min = v;
            }
            if v > max {
                max = v;
            }
        }
        if !min.is_finite() {
            min = 0.0;
            max = 0.0;
        }
        Self {
            name: name.into(),
            sample_type,
            data,
            nodata,
            min,
            max,
        }
    }

    pub fn is_nodata(&self, v: f64) -> bool {
        if !v.is_finite() {
            return true;
        }
        match self.nodata {
            Some(nd) if nd.is_nan() => v.is_nan(),
            Some(nd) => (v - nd).abs() <= 1e-6 * (1.0 + nd.abs()),
            None => false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RasterData {
    pub width: usize,
    pub height: usize,
    pub bbox: BoundingBox,
    pub crs: String,
    pub bands: Vec<RasterBand>,
}

impl RasterData {
    pub fn pixel_size(&self) -> (f64, f64) {
        (
            self.bbox.width() / self.width.max(1) as f64,
            self.bbox.height() / self.height.max(1) as f64,
        )
    }

    /// Sample all bands at world coordinate `(x, y)` (top-down row ordering).
    pub fn sample(&self, x: f64, y: f64, method: ResampleMethod) -> Option<Vec<Option<f64>>> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        if x < self.bbox.minx || x > self.bbox.maxx || y < self.bbox.miny || y > self.bbox.maxy {
            return None;
        }
        let u = ((x - self.bbox.minx) / self.bbox.width().max(1e-15)) * (self.width as f64);
        let v = ((self.bbox.maxy - y) / self.bbox.height().max(1e-15)) * (self.height as f64);

        match method {
            ResampleMethod::Nearest => {
                let col = (u.floor() as isize).clamp(0, self.width as isize - 1) as usize;
                let row = (v.floor() as isize).clamp(0, self.height as isize - 1) as usize;
                let idx = row * self.width + col;
                Some(
                    self.bands
                        .iter()
                        .map(|b| {
                            let val = *b.data.get(idx)?;
                            if b.is_nodata(val) {
                                None
                            } else {
                                Some(val)
                            }
                        })
                        .collect(),
                )
            }
            ResampleMethod::Bilinear => {
                let fx = (u - 0.5).clamp(0.0, (self.width - 1) as f64);
                let fy = (v - 0.5).clamp(0.0, (self.height - 1) as f64);
                let x0 = fx.floor() as usize;
                let y0 = fy.floor() as usize;
                let x1 = (x0 + 1).min(self.width - 1);
                let y1 = (y0 + 1).min(self.height - 1);
                let dx = fx - x0 as f64;
                let dy = fy - y0 as f64;
                Some(
                    self.bands
                        .iter()
                        .map(|b| {
                            let p00 = b.data[y0 * self.width + x0];
                            let p10 = b.data[y0 * self.width + x1];
                            let p01 = b.data[y1 * self.width + x0];
                            let p11 = b.data[y1 * self.width + x1];
                            if b.is_nodata(p00)
                                || b.is_nodata(p10)
                                || b.is_nodata(p01)
                                || b.is_nodata(p11)
                            {
                                let nearest = if dx < 0.5 {
                                    if dy < 0.5 { p00 } else { p01 }
                                } else if dy < 0.5 {
                                    p10
                                } else {
                                    p11
                                };
                                return if b.is_nodata(nearest) {
                                    None
                                } else {
                                    Some(nearest)
                                };
                            }
                            let top = p00 * (1.0 - dx) + p10 * dx;
                            let bot = p01 * (1.0 - dx) + p11 * dx;
                            Some(top * (1.0 - dy) + bot * dy)
                        })
                        .collect(),
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_wkt_roundtrip_and_bbox() {
        let g = wkt_to_geometry("POLYGON((0 0, 10 0, 10 5, 0 5, 0 0))").unwrap();
        let bb = geometry_bbox(&g, "EPSG:4326").unwrap();
        assert_eq!(bb.minx, 0.0);
        assert_eq!(bb.maxx, 10.0);
        assert_eq!(bb.maxy, 5.0);
        assert!(geometry_to_wkt(&g).starts_with("POLYGON"));
    }

    #[test]
    fn test_raster_sampling() {
        let band = RasterBand::new("elev", SampleType::F32, vec![10.0, 20.0, 30.0, 40.0], Some(-9999.0));
        let r = RasterData {
            width: 2,
            height: 2,
            bbox: BoundingBox::new(0.0, 0.0, 2.0, 2.0, "EPSG:4326"),
            crs: "EPSG:4326".to_string(),
            bands: vec![band],
        };
        assert_eq!(r.sample(0.5, 1.5, ResampleMethod::Nearest), Some(vec![Some(10.0)]));
        assert_eq!(r.sample(1.5, 0.5, ResampleMethod::Nearest), Some(vec![Some(40.0)]));
        assert_eq!(r.sample(1.0, 1.0, ResampleMethod::Bilinear), Some(vec![Some(25.0)]));
        assert_eq!(r.sample(5.0, 5.0, ResampleMethod::Nearest), None);
    }
}
