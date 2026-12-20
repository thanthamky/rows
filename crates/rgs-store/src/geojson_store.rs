use crate::{apply_query_options_in_memory, QueryOptions, StoreError, StoreResult, VectorDataStore};
use async_trait::async_trait;
use geo_types::Geometry;
use parking_lot::RwLock;
use rgs_core::catalog::atomic_write;
use rgs_core::{
    geometry_bbox, AttributeDef, AttributeKind, AttributeValue, BoundingBox, CrsRegistry, Feature,
    FeatureCollection, FeatureSchema, Filter,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

pub struct GeoJsonDataStore {
    path: PathBuf,
    layer_name: String,
    crs: Arc<CrsRegistry>,
    state: RwLock<(FeatureSchema, Vec<Feature>, BoundingBox)>,
}

impl GeoJsonDataStore {
    pub fn open(path: impl AsRef<Path>, crs: Arc<CrsRegistry>) -> StoreResult<Self> {
        let p = path.as_ref().to_path_buf();
        let layer_name = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("features")
            .to_string();
        let raw = fs::read_to_string(&p)?;
        let gj: geojson::GeoJson = raw
            .parse()
            .map_err(|e| StoreError::Query(format!("Invalid GeoJSON {}: {e}", p.display())))?;
        let (schema, features, bbox) = parse_geojson(&layer_name, gj);
        Ok(Self {
            path: p,
            layer_name,
            crs,
            state: RwLock::new((schema, features, bbox)),
        })
    }

    fn persist_locked(&self, schema: &FeatureSchema, features: &[Feature]) -> StoreResult<()> {
        let fc = FeatureCollection {
            schema: schema.clone(),
            features: features.to_vec(),
            total_matched: Some(features.len()),
            bbox: None,
        };
        let bytes = serde_json::to_vec_pretty(&fc.to_geojson())
            .map_err(|e| StoreError::Query(e.to_string()))?;
        atomic_write(&self.path, &bytes)?;
        Ok(())
    }
}

fn parse_geojson(name: &str, gj: geojson::GeoJson) -> (FeatureSchema, Vec<Feature>, BoundingBox) {
    let raw_features = match gj {
        geojson::GeoJson::FeatureCollection(fc) => fc.features,
        geojson::GeoJson::Feature(f) => vec![f],
        geojson::GeoJson::Geometry(g) => vec![geojson::Feature {
            bbox: None,
            geometry: Some(g),
            id: None,
            properties: None,
            foreign_members: None,
        }],
    };
    let mut features = Vec::with_capacity(raw_features.len());
    let mut attr_types: BTreeMap<String, AttributeKind> = BTreeMap::new();
    let mut geom_type = "Geometry".to_string();
    let mut bbox: Option<BoundingBox> = None;

    for (idx, rf) in raw_features.into_iter().enumerate() {
        let id = rf
            .id
            .map(|id| match id {
                geojson::feature::Id::String(s) => s,
                geojson::feature::Id::Number(n) => n.to_string(),
            })
            .unwrap_or_else(|| format!("{name}.{}", idx + 1));
        let geom: Option<Geometry<f64>> = rf.geometry.and_then(|g| g.try_into().ok());
        if let Some(ref g) = geom {
            if geom_type == "Geometry" {
                geom_type = rgs_core::feature::geometry_type_name(g).to_string();
            }
            if let Some(bb) = geometry_bbox(g, "EPSG:4326") {
                bbox = Some(match bbox {
                    Some(a) => a.union(&bb),
                    None => bb,
                });
            }
        }
        let mut props = BTreeMap::new();
        if let Some(map) = rf.properties {
            for (k, v) in map {
                let kind = match &v {
                    serde_json::Value::Bool(_) => AttributeKind::Boolean,
                    serde_json::Value::Number(n) if n.is_i64() => AttributeKind::Long,
                    serde_json::Value::Number(_) => AttributeKind::Double,
                    _ => AttributeKind::String,
                };
                attr_types.entry(k.clone()).or_insert(kind);
                props.insert(k, AttributeValue::from_json(&v));
            }
        }
        features.push(Feature::new(id, geom, props));
    }

    let attributes = attr_types
        .into_iter()
        .map(|(n, kind)| AttributeDef {
            name: n,
            kind,
            nullable: true,
        })
        .collect();
    let schema = FeatureSchema {
        name: name.to_string(),
        geometry_column: "geometry".to_string(),
        geometry_type: geom_type,
        crs: "EPSG:4326".to_string(),
        attributes,
        primary_key: None,
    };
    let final_bb = bbox.unwrap_or_default();
    (schema, features, final_bb)
}

#[async_trait]
impl VectorDataStore for GeoJsonDataStore {
    async fn list_layers(&self) -> StoreResult<Vec<String>> {
        Ok(vec![self.layer_name.clone()])
    }

    async fn describe(&self, _layer: &str) -> StoreResult<FeatureSchema> {
        Ok(self.state.read().0.clone())
    }

    async fn bounds(&self, _layer: &str) -> StoreResult<BoundingBox> {
        Ok(self.state.read().2.clone())
    }

    async fn query(&self, _layer: &str, opts: &QueryOptions) -> StoreResult<FeatureCollection> {
        let (schema, features) = {
            let g = self.state.read();
            (g.0.clone(), g.1.clone())
        };
        Ok(apply_query_options_in_memory(features, &schema, opts, &self.crs))
    }

    async fn insert(&self, _layer: &str, mut features: Vec<Feature>) -> StoreResult<Vec<String>> {
        let mut g = self.state.write();
        let mut ids = Vec::new();
        for f in &mut features {
            if f.id.is_empty() {
                f.id = format!("{}.{}", self.layer_name, Uuid::new_v4().simple());
            }
            if let Some(geom) = &f.geometry {
                if let Some(bb) = geometry_bbox(geom, &g.0.crs) {
                    g.2 = g.2.union(&bb);
                }
            }
            ids.push(f.id.clone());
            g.1.push(f.clone());
        }
        self.persist_locked(&g.0, &g.1)?;
        Ok(ids)
    }

    async fn update(
        &self,
        _layer: &str,
        filter: &Filter,
        props: &BTreeMap<String, AttributeValue>,
        geom: Option<Geometry<f64>>,
    ) -> StoreResult<usize> {
        let mut g = self.state.write();
        let mut updated = 0;
        for f in &mut g.1 {
            if rgs_core::evaluate_filter(filter, f) {
                for (k, v) in props {
                    f.properties.insert(k.clone(), v.clone());
                }
                if let Some(ng) = &geom {
                    f.geometry = Some(ng.clone());
                }
                updated += 1;
            }
        }
        if updated > 0 {
            self.persist_locked(&g.0, &g.1)?;
        }
        Ok(updated)
    }

    async fn delete(&self, _layer: &str, filter: &Filter) -> StoreResult<usize> {
        let mut g = self.state.write();
        let before = g.1.len();
        g.1.retain(|f| !rgs_core::evaluate_filter(filter, f));
        let deleted = before - g.1.len();
        if deleted > 0 {
            self.persist_locked(&g.0, &g.1)?;
        }
        Ok(deleted)
    }

    fn store_kind(&self) -> &'static str {
        "GeoJSON"
    }
}
