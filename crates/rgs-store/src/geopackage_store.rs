use crate::wkb::decode_gpkg_geom;
use crate::{apply_query_options_in_memory, QueryOptions, StoreError, StoreResult, VectorDataStore};
use async_trait::async_trait;
use dashmap::DashMap;
use parking_lot::Mutex;
use rgs_core::{
    geometry_bbox, AttributeDef, AttributeKind, AttributeValue, BoundingBox, CrsRegistry, Feature,
    FeatureCollection, FeatureSchema,
};
use rstar::{RTree, RTreeObject, AABB};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

#[derive(Clone)]
struct GpkgIndexedEntry {
    idx: usize,
    envelope: AABB<[f64; 2]>,
}

impl RTreeObject for GpkgIndexedEntry {
    type Envelope = AABB<[f64; 2]>;
    fn envelope(&self) -> Self::Envelope {
        self.envelope
    }
}

struct LoadedGpkgLayer {
    schema: FeatureSchema,
    features: Vec<Arc<Feature>>,
    bbox: BoundingBox,
    rtree: RTree<GpkgIndexedEntry>,
}

struct GpkgLayerMeta {
    table_name: String,
    geom_col: String,
    geom_type: String,
    crs: String,
    bbox: BoundingBox,
}

pub struct GeoPackageDataStore {
    conn: Mutex<Connection>,
    layers: BTreeMap<String, GpkgLayerMeta>,
    cache: DashMap<String, Arc<LoadedGpkgLayer>>,
    crs: Arc<CrsRegistry>,
}

impl GeoPackageDataStore {
    pub fn open(path: impl AsRef<Path>, crs: Arc<CrsRegistry>) -> StoreResult<Self> {
        let conn = Connection::open_with_flags(
            path.as_ref(),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| StoreError::Connection(format!("Failed to open GeoPackage: {e}")))?;

        let mut layers = BTreeMap::new();
        let mut stmt = conn
            .prepare(
                "SELECT c.table_name, c.min_x, c.min_y, c.max_x, c.max_y, c.srs_id,
                        g.column_name, g.geometry_type_name
                 FROM gpkg_contents c
                 LEFT JOIN gpkg_geometry_columns g ON c.table_name = g.table_name
                 WHERE c.data_type = 'features'",
            )
            .map_err(|e| StoreError::Query(format!("Invalid GeoPackage metadata: {e}")))?;

        let rows = stmt
            .query_map([], |row| {
                let table_name: String = row.get(0)?;
                let min_x: f64 = row.get::<_, Option<f64>>(1)?.unwrap_or(-180.0);
                let min_y: f64 = row.get::<_, Option<f64>>(2)?.unwrap_or(-90.0);
                let max_x: f64 = row.get::<_, Option<f64>>(3)?.unwrap_or(180.0);
                let max_y: f64 = row.get::<_, Option<f64>>(4)?.unwrap_or(90.0);
                let srs_id: i64 = row.get::<_, Option<i64>>(5)?.unwrap_or(4326);
                let geom_col: String = row
                    .get::<_, Option<String>>(6)?
                    .unwrap_or_else(|| "geom".to_string());
                let geom_type: String = row
                    .get::<_, Option<String>>(7)?
                    .unwrap_or_else(|| "Geometry".to_string());
                Ok((table_name, min_x, min_y, max_x, max_y, srs_id, geom_col, geom_type))
            })
            .map_err(|e| StoreError::Query(e.to_string()))?;

        for r in rows.flatten() {
            let crs_code = if r.5 == 4326 || r.5 == 0 {
                "EPSG:4326".to_string()
            } else {
                format!("EPSG:{}", r.5)
            };
            layers.insert(
                r.0.clone(),
                GpkgLayerMeta {
                    table_name: r.0,
                    geom_col: r.6,
                    geom_type: r.7,
                    crs: crs_code.clone(),
                    bbox: BoundingBox::new(r.1, r.2, r.3, r.4, crs_code),
                },
            );
        }
        drop(stmt);

        Ok(Self {
            conn: Mutex::new(conn),
            layers,
            cache: DashMap::new(),
            crs,
        })
    }

    fn load_layer_cached(&self, layer: &str) -> StoreResult<Arc<LoadedGpkgLayer>> {
        let m = self.meta(layer)?;
        if let Some(hit) = self.cache.get(&m.table_name) {
            return Ok(hit.value().clone());
        }
        let (schema, features) = self.load_schema_and_features(m)?;
        let mut rtree_items = Vec::with_capacity(features.len());
        let mut acc: Option<BoundingBox> = None;
        for (idx, f) in features.iter().enumerate() {
            if let Some(g) = &f.geometry {
                if let Some(bb) = geometry_bbox(g, &m.crs) {
                    rtree_items.push(GpkgIndexedEntry {
                        idx,
                        envelope: AABB::from_corners([bb.minx, bb.miny], [bb.maxx, bb.maxy]),
                    });
                    acc = Some(match acc {
                        Some(a) => a.union(&bb),
                        None => bb,
                    });
                }
            }
        }
        let bbox = if m.bbox.is_valid() && m.bbox.width() > 0.0 {
            m.bbox.clone()
        } else {
            acc.unwrap_or_else(|| m.bbox.clone())
        };
        let loaded = Arc::new(LoadedGpkgLayer {
            schema,
            features: features.into_iter().map(Arc::new).collect(),
            bbox,
            rtree: RTree::bulk_load(rtree_items),
        });
        self.cache.insert(m.table_name.clone(), loaded.clone());
        Ok(loaded)
    }

    fn meta(&self, layer: &str) -> StoreResult<&GpkgLayerMeta> {
        self.layers
            .get(layer)
            .or_else(|| {
                self.layers
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(layer))
                    .map(|(_, v)| v)
            })
            .ok_or_else(|| StoreError::NotFound(format!("GeoPackage layer '{layer}'")))
    }

    fn load_schema_and_features(&self, meta: &GpkgLayerMeta) -> StoreResult<(FeatureSchema, Vec<Feature>)> {
        let conn = self.conn.lock();
        let safe_table = meta.table_name.replace('"', "\"\"");
        let mut pragma = conn
            .prepare(&format!("PRAGMA table_info(\"{safe_table}\")"))
            .map_err(|e| StoreError::Query(e.to_string()))?;

        let mut col_names = Vec::new();
        let mut attrs = Vec::new();
        let mut pk_col = None;

        let p_rows = pragma
            .query_map([], |row| {
                let name: String = row.get(1)?;
                let ctype: String = row.get(2)?;
                let notnull: i64 = row.get(3)?;
                let pk: i64 = row.get(5)?;
                Ok((name, ctype, notnull, pk))
            })
            .map_err(|e| StoreError::Query(e.to_string()))?;

        for (name, ctype, notnull, pk) in p_rows.flatten() {
            if pk > 0 {
                pk_col = Some(name.clone());
            }
            col_names.push(name.clone());
            if name.eq_ignore_ascii_case(&meta.geom_col) {
                continue;
            }
            let up = ctype.to_uppercase();
            let kind = if up.contains("INT") {
                AttributeKind::Long
            } else if up.contains("REAL") || up.contains("DOUBLE") || up.contains("FLOAT") {
                AttributeKind::Double
            } else if up.contains("BOOL") {
                AttributeKind::Boolean
            } else if up.contains("DATETIME") {
                AttributeKind::DateTime
            } else if up.contains("DATE") {
                AttributeKind::Date
            } else {
                AttributeKind::String
            };
            attrs.push(AttributeDef {
                name,
                kind,
                nullable: notnull == 0,
            });
        }
        drop(pragma);

        let sql_cols: String = col_names
            .iter()
            .map(|c| format!("\"{}\"", c.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(", ");
        let mut stmt = conn
            .prepare(&format!("SELECT {sql_cols} FROM \"{safe_table}\""))
            .map_err(|e| StoreError::Query(e.to_string()))?;

        let mut features = Vec::new();
        let mut rows = stmt.query([]).map_err(|e| StoreError::Query(e.to_string()))?;
        let mut idx = 0usize;
        while let Some(row) = rows.next().map_err(|e| StoreError::Query(e.to_string()))? {
            idx += 1;
            let mut geom = None;
            let mut props = BTreeMap::new();
            let mut fid = format!("{}.{idx}", meta.table_name);
            for (ci, col) in col_names.iter().enumerate() {
                let val_ref = row.get_ref(ci).map_err(|e| StoreError::Query(e.to_string()))?;
                if col.eq_ignore_ascii_case(&meta.geom_col) {
                    if let ValueRef::Blob(bytes) = val_ref {
                        if let Ok((g, _)) = decode_gpkg_geom(bytes) {
                            geom = Some(g);
                        }
                    }
                    continue;
                }
                let attr = match val_ref {
                    ValueRef::Null => AttributeValue::Null,
                    ValueRef::Integer(i) => AttributeValue::Int(i),
                    ValueRef::Real(f) => AttributeValue::Float(f),
                    ValueRef::Text(t) => AttributeValue::String(String::from_utf8_lossy(t).into_owned()),
                    ValueRef::Blob(b) => AttributeValue::String(format!("<{} bytes>", b.len())),
                };
                if pk_col.as_deref() == Some(col.as_str()) {
                    fid = format!("{}.{}", meta.table_name, attr.as_string_lossy());
                }
                props.insert(col.clone(), attr);
            }
            features.push(Feature::new(fid, geom, props));
        }

        let schema = FeatureSchema {
            name: meta.table_name.clone(),
            geometry_column: meta.geom_col.clone(),
            geometry_type: meta.geom_type.clone(),
            crs: meta.crs.clone(),
            attributes: attrs,
            primary_key: pk_col,
        };
        Ok((schema, features))
    }
}

#[async_trait]
impl VectorDataStore for GeoPackageDataStore {
    async fn list_layers(&self) -> StoreResult<Vec<String>> {
        Ok(self.layers.keys().cloned().collect())
    }

    async fn describe(&self, layer: &str) -> StoreResult<FeatureSchema> {
        Ok(self.load_layer_cached(layer)?.schema.clone())
    }

    async fn bounds(&self, layer: &str) -> StoreResult<BoundingBox> {
        Ok(self.load_layer_cached(layer)?.bbox.clone())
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
        let loaded = self.load_layer_cached(layer)?;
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

        let owned: Vec<Feature> = candidates.into_iter().map(|a| (*a).clone()).collect();
        let fc = apply_query_options_in_memory(owned, &loaded.schema, opts, &self.crs);
        Ok((fc.schema, fc.features.into_iter().map(Arc::new).collect()))
    }

    fn store_kind(&self) -> &'static str {
        "GeoPackage"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reads_geoserver_natural_earth_gpkg() {
        let p = Path::new("/home/geo/rustgeoserver/reference/geoserver/data/release/data/ne/natural_earth.gpkg");
        if p.exists() {
            let store = GeoPackageDataStore::open(p, Arc::new(CrsRegistry::new())).unwrap();
            assert!(!store.layers.is_empty());
            let first = store.layers.keys().next().unwrap().clone();
            let (schema, feats) = store.load_schema_and_features(store.meta(&first).unwrap()).unwrap();
            assert!(!feats.is_empty(), "layer {first} should have features");
            assert!(!schema.attributes.is_empty());
        }
    }
}
