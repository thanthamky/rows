use crate::{apply_query_options_in_memory, QueryOptions, StoreError, StoreResult, VectorDataStore};
use async_trait::async_trait;
use dashmap::DashMap;
use geo::{Area, Contains};
use geo_types::{Coord, Geometry, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon};
use rgs_core::{
    geometry_bbox, AttributeDef, AttributeKind, AttributeValue, BoundingBox, CrsRegistry, Feature,
    FeatureCollection, FeatureSchema,
};
use rstar::{RTree, RTreeObject, AABB};
use shapefile::dbase::FieldValue;
use shapefile::Shape;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone)]
struct IndexedEntry {
    idx: usize,
    envelope: AABB<[f64; 2]>,
}

impl RTreeObject for IndexedEntry {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.envelope
    }
}

struct LoadedShapefile {
    schema: FeatureSchema,
    features: Vec<Arc<Feature>>,
    bbox: BoundingBox,
    rtree: RTree<IndexedEntry>,
}

pub struct ShapefileDataStore {
    files: BTreeMap<String, PathBuf>,
    cache: DashMap<String, Arc<LoadedShapefile>>,
    crs: Arc<CrsRegistry>,
}

impl ShapefileDataStore {
    pub fn open(path: impl AsRef<Path>, crs: Arc<CrsRegistry>) -> StoreResult<Self> {
        let p = path.as_ref();
        let mut files = BTreeMap::new();
        if p.is_file() {
            let name = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("layer")
                .to_string();
            files.insert(name, p.to_path_buf());
        } else if p.is_dir() {
            for entry in fs::read_dir(p)? {
                let ep = entry?.path();
                if ep
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("shp"))
                    .unwrap_or(false)
                {
                    if let Some(stem) = ep.file_stem().and_then(|s| s.to_str()) {
                        files.insert(stem.to_string(), ep);
                    }
                }
            }
        } else {
            return Err(StoreError::NotFound(format!("Shapefile path not found: {}", p.display())));
        }
        Ok(Self {
            files,
            cache: DashMap::new(),
            crs,
        })
    }

    fn load_layer(&self, name: &str) -> StoreResult<Arc<LoadedShapefile>> {
        if let Some(c) = self.cache.get(name) {
            return Ok(c.value().clone());
        }
        let path = self
            .files
            .get(name)
            .or_else(|| {
                self.files
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(name))
                    .map(|(_, v)| v)
            })
            .ok_or_else(|| StoreError::NotFound(format!("Shapefile layer '{name}'")))?
            .clone();

        let prj_path = path.with_extension("prj");
        let native_crs = fs::read_to_string(&prj_path)
            .map(|wkt| self.crs.guess_from_wkt(&wkt))
            .unwrap_or_else(|_| "EPSG:4326".to_string());

        let mut reader = shapefile::Reader::from_path(&path)
            .map_err(|e| StoreError::Query(format!("Failed to open shapefile {}: {e}", path.display())))?;

        let mut attr_defs: BTreeMap<String, AttributeKind> = BTreeMap::new();
        let mut features = Vec::new();
        let mut rtree_items = Vec::new();
        let mut bbox: Option<BoundingBox> = None;
        let mut geom_type = "Geometry".to_string();

        for (i, item) in reader.iter_shapes_and_records().enumerate() {
            let (shape, record) = item
                .map_err(|e| StoreError::Query(format!("Shapefile read error at record {i}: {e}")))?;
            let geom = shape_to_geo(shape);
            if let Some(ref g) = geom {
                if geom_type == "Geometry" {
                    geom_type = rgs_core::feature::geometry_type_name(g).to_string();
                }
                if let Some(bb) = geometry_bbox(g, &native_crs) {
                    rtree_items.push(IndexedEntry {
                        idx: features.len(),
                        envelope: AABB::from_corners([bb.minx, bb.miny], [bb.maxx, bb.maxy]),
                    });
                    bbox = Some(match bbox {
                        Some(a) => a.union(&bb),
                        None => bb,
                    });
                }
            }
            let mut props = BTreeMap::new();
            for (k, v) in record.into_iter() {
                let (kind, val) = dbf_value(v);
                attr_defs.entry(k.clone()).or_insert(kind);
                props.insert(k, val);
            }
            features.push(Arc::new(Feature::new(format!("{name}.{}", i + 1), geom, props)));
        }

        let schema = FeatureSchema {
            name: name.to_string(),
            geometry_column: "the_geom".to_string(),
            geometry_type: geom_type,
            crs: native_crs.clone(),
            attributes: attr_defs
                .into_iter()
                .map(|(n, kind)| AttributeDef {
                    name: n,
                    kind,
                    nullable: true,
                })
                .collect(),
            primary_key: None,
        };
        let loaded = Arc::new(LoadedShapefile {
            schema,
            features,
            bbox: bbox.unwrap_or_else(|| BoundingBox::new(-180.0, -90.0, 180.0, 90.0, &native_crs)),
            rtree: RTree::bulk_load(rtree_items),
        });
        self.cache.insert(name.to_string(), loaded.clone());
        Ok(loaded)
    }
}

fn dbf_value(v: FieldValue) -> (AttributeKind, AttributeValue) {
    match v {
        FieldValue::Character(Some(s)) => (AttributeKind::String, AttributeValue::String(s.trim().to_string())),
        FieldValue::Character(None) => (AttributeKind::String, AttributeValue::Null),
        FieldValue::Numeric(Some(n)) => {
            if n.fract() == 0.0 && n.abs() < 9e15 {
                (AttributeKind::Long, AttributeValue::Int(n as i64))
            } else {
                (AttributeKind::Double, AttributeValue::Float(n))
            }
        }
        FieldValue::Numeric(None) => (AttributeKind::Double, AttributeValue::Null),
        FieldValue::Float(Some(f)) => (AttributeKind::Double, AttributeValue::Float(f as f64)),
        FieldValue::Float(None) => (AttributeKind::Double, AttributeValue::Null),
        FieldValue::Double(d) => (AttributeKind::Double, AttributeValue::Float(d)),
        FieldValue::Integer(i) => (AttributeKind::Integer, AttributeValue::Int(i as i64)),
        FieldValue::Currency(c) => (AttributeKind::Double, AttributeValue::Float(c)),
        FieldValue::Logical(Some(b)) => (AttributeKind::Boolean, AttributeValue::Bool(b)),
        FieldValue::Logical(None) => (AttributeKind::Boolean, AttributeValue::Null),
        FieldValue::Date(Some(d)) => (
            AttributeKind::Date,
            AttributeValue::String(format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())),
        ),
        FieldValue::Date(None) => (AttributeKind::Date, AttributeValue::Null),
        FieldValue::DateTime(dt) => (
            AttributeKind::DateTime,
            AttributeValue::String(format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", dt.date().year(), dt.date().month(), dt.date().day(), dt.time().hours(), dt.time().minutes(), dt.time().seconds())),
        ),
        FieldValue::Memo(s) => (AttributeKind::String, AttributeValue::String(s)),
    }
}

fn shape_to_geo(shape: Shape) -> Option<Geometry<f64>> {
    match shape {
        Shape::NullShape => None,
        Shape::Point(p) => Some(Geometry::Point(Point::new(p.x, p.y))),
        Shape::PointM(p) => Some(Geometry::Point(Point::new(p.x, p.y))),
        Shape::PointZ(p) => Some(Geometry::Point(Point::new(p.x, p.y))),
        Shape::Multipoint(mp) => Some(Geometry::MultiPoint(MultiPoint(
            mp.into_inner().into_iter().map(|p| Point::new(p.x, p.y)).collect(),
        ))),
        Shape::MultipointM(mp) => Some(Geometry::MultiPoint(MultiPoint(
            mp.into_inner().into_iter().map(|p| Point::new(p.x, p.y)).collect(),
        ))),
        Shape::MultipointZ(mp) => Some(Geometry::MultiPoint(MultiPoint(
            mp.into_inner().into_iter().map(|p| Point::new(p.x, p.y)).collect(),
        ))),
        Shape::Polyline(pl) => {
            let lines: Vec<LineString<f64>> = pl
                .into_inner()
                .into_iter()
                .map(|part| LineString(part.into_iter().map(|p| Coord { x: p.x, y: p.y }).collect()))
                .collect();
            Some(Geometry::MultiLineString(MultiLineString(lines)))
        }
        Shape::PolylineM(pl) => {
            let lines: Vec<LineString<f64>> = pl
                .into_inner()
                .into_iter()
                .map(|part| LineString(part.into_iter().map(|p| Coord { x: p.x, y: p.y }).collect()))
                .collect();
            Some(Geometry::MultiLineString(MultiLineString(lines)))
        }
        Shape::PolylineZ(pl) => {
            let lines: Vec<LineString<f64>> = pl
                .into_inner()
                .into_iter()
                .map(|part| LineString(part.into_iter().map(|p| Coord { x: p.x, y: p.y }).collect()))
                .collect();
            Some(Geometry::MultiLineString(MultiLineString(lines)))
        }
        Shape::Polygon(poly) => rings_to_multipolygon(
            poly.into_inner()
                .into_iter()
                .map(|r| {
                    let pts = r.into_inner();
                    LineString(pts.into_iter().map(|p| Coord { x: p.x, y: p.y }).collect())
                })
                .collect(),
        ),
        Shape::PolygonM(poly) => rings_to_multipolygon(
            poly.into_inner()
                .into_iter()
                .map(|r| {
                    let pts = r.into_inner();
                    LineString(pts.into_iter().map(|p| Coord { x: p.x, y: p.y }).collect())
                })
                .collect(),
        ),
        Shape::PolygonZ(poly) => rings_to_multipolygon(
            poly.into_inner()
                .into_iter()
                .map(|r| {
                    let pts = r.into_inner();
                    LineString(pts.into_iter().map(|p| Coord { x: p.x, y: p.y }).collect())
                })
                .collect(),
        ),
        Shape::Multipatch(_) => None,
    }
}

/// Groups outer rings (CW in ESRI shapefile -> negative signed area) and inner holes (CCW).
fn rings_to_multipolygon(rings: Vec<LineString<f64>>) -> Option<Geometry<f64>> {
    if rings.is_empty() {
        return None;
    }
    let mut outers: Vec<(Polygon<f64>, Vec<LineString<f64>>)> = Vec::new();
    let mut holes: Vec<LineString<f64>> = Vec::new();
    for ring in rings {
        if ring.0.len() < 4 {
            continue;
        }
        let p = Polygon::new(ring.clone(), vec![]);
        if p.signed_area() <= 0.0 {
            outers.push((p, Vec::new()));
        } else {
            holes.push(ring);
        }
    }
    if outers.is_empty() {
        // Handle non-standard CCW-only outer rings gracefully
        return Some(Geometry::MultiPolygon(MultiPolygon(
            holes.into_iter().map(|r| Polygon::new(r, vec![])).collect(),
        )));
    }
    for hole in holes {
        let hp = Polygon::new(hole.clone(), vec![]);
        let mut attached = false;
        for (outer, o_holes) in &mut outers {
            if outer.contains(&hp) {
                o_holes.push(hole.clone());
                attached = true;
                break;
            }
        }
        if !attached {
            if let Some((_, o_holes)) = outers.first_mut() {
                o_holes.push(hole);
            }
        }
    }
    let polys = outers
        .into_iter()
        .map(|(outer, holes)| Polygon::new(outer.exterior().clone(), holes))
        .collect();
    Some(Geometry::MultiPolygon(MultiPolygon(polys)))
}

#[async_trait]
impl VectorDataStore for ShapefileDataStore {
    async fn list_layers(&self) -> StoreResult<Vec<String>> {
        Ok(self.files.keys().cloned().collect())
    }

    async fn describe(&self, layer: &str) -> StoreResult<FeatureSchema> {
        Ok(self.load_layer(layer)?.schema.clone())
    }

    async fn bounds(&self, layer: &str) -> StoreResult<BoundingBox> {
        Ok(self.load_layer(layer)?.bbox.clone())
    }

    async fn query(&self, layer: &str, opts: &QueryOptions) -> StoreResult<FeatureCollection> {
        let (schema, arcs) = self.query_arc(layer, opts).await?;
        let features: Vec<Feature> = arcs
            .into_iter()
            .map(|a| Arc::try_unwrap(a).unwrap_or_else(|r| (*r).clone()))
            .collect();
        Ok(FeatureCollection { schema, total_matched: Some(features.len()), features, bbox: None })
    }

    async fn query_arc(&self, layer: &str, opts: &QueryOptions) -> StoreResult<(FeatureSchema, Vec<Arc<Feature>>)> {
        let loaded = self.load_layer(layer)?;
        let need_reproj = opts
            .target_crs
            .as_deref()
            .map(|t| CrsRegistry::normalize_code(t) != CrsRegistry::normalize_code(&loaded.schema.crs))
            .unwrap_or(false);
        let fast_unfiltered = !need_reproj
            && opts.filter.is_none()
            && opts.sort_by.is_none()
            && opts.property_names.is_none()
            && opts.start_index == 0;

        let candidates: Vec<Arc<Feature>> = if let Some(bb) = &opts.bbox {
            let native_bb = self
                .crs
                .transform_bbox(bb, &loaded.schema.crs)
                .unwrap_or_else(|_| bb.clone());
            let env = AABB::from_corners([native_bb.minx, native_bb.miny], [native_bb.maxx, native_bb.maxy]);
            loaded
                .rtree
                .locate_in_envelope_intersecting(&env)
                .map(|e| loaded.features[e.idx].clone())
                .collect()
        } else {
            loaded.features.clone()
        };

        if fast_unfiltered {
            let mut out = candidates;
            if let Some(max) = opts.max_features {
                out.truncate(max);
            }
            return Ok((loaded.schema.clone(), out));
        }

        // Only clone when transforming/filtering/projecting attributes.
        let owned: Vec<Feature> = candidates.into_iter().map(|a| (*a).clone()).collect();
        let fc = apply_query_options_in_memory(owned, &loaded.schema, opts, &self.crs);
        Ok((fc.schema, fc.features.into_iter().map(Arc::new).collect()))
    }

    fn store_kind(&self) -> &'static str {
        "Shapefile"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reads_geoserver_states_shapefile() {
        let p = Path::new("/home/geo/rustgeoserver/reference/geoserver/data/release/data/shapefiles/states.shp");
        if p.exists() {
            let store = ShapefileDataStore::open(p, Arc::new(CrsRegistry::new())).unwrap();
            let loaded = store.load_layer("states").unwrap();
            assert_eq!(loaded.features.len(), 49);
            assert!(loaded.features.iter().any(|f| {
                f.get_property("STATE_NAME")
                    .map(|v| v.as_string_lossy() == "Texas")
                    .unwrap_or(false)
            }));
        }
    }
}
