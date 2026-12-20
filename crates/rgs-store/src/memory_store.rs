use crate::{apply_query_options_in_memory, QueryOptions, StoreError, StoreResult, VectorDataStore};
use async_trait::async_trait;
use dashmap::DashMap;
use geo_types::Geometry;
use parking_lot::RwLock;
use rgs_core::{
    geometry_bbox, AttributeValue, BoundingBox, CrsRegistry, Feature, FeatureCollection,
    FeatureSchema, Filter,
};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

struct MemLayer {
    schema: FeatureSchema,
    features: Vec<Feature>,
}

#[derive(Default)]
pub struct MemoryDataStore {
    layers: DashMap<String, Arc<RwLock<MemLayer>>>,
}

impl MemoryDataStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_layer(&self, schema: FeatureSchema, features: Vec<Feature>) {
        self.layers.insert(
            schema.name.clone(),
            Arc::new(RwLock::new(MemLayer { schema, features })),
        );
    }
}

#[async_trait]
impl VectorDataStore for MemoryDataStore {
    async fn list_layers(&self) -> StoreResult<Vec<String>> {
        Ok(self.layers.iter().map(|e| e.key().clone()).collect())
    }

    async fn describe(&self, layer: &str) -> StoreResult<FeatureSchema> {
        let l = self
            .layers
            .get(layer)
            .ok_or_else(|| StoreError::NotFound(format!("Memory layer '{layer}'")))?;
        let s = l.read().schema.clone();
        Ok(s)
    }

    async fn bounds(&self, layer: &str) -> StoreResult<BoundingBox> {
        let l = self
            .layers
            .get(layer)
            .ok_or_else(|| StoreError::NotFound(format!("Memory layer '{layer}'")))?;
        let g = l.read();
        let mut acc: Option<BoundingBox> = None;
        for f in &g.features {
            if let Some(geom) = &f.geometry {
                if let Some(bb) = geometry_bbox(geom, &g.schema.crs) {
                    acc = Some(match acc {
                        Some(a) => a.union(&bb),
                        None => bb,
                    });
                }
            }
        }
        Ok(acc.unwrap_or_else(|| BoundingBox::new(-180.0, -90.0, 180.0, 90.0, &g.schema.crs)))
    }

    async fn query(&self, layer: &str, opts: &QueryOptions) -> StoreResult<FeatureCollection> {
        let l = self
            .layers
            .get(layer)
            .ok_or_else(|| StoreError::NotFound(format!("Memory layer '{layer}'")))?;
        let (schema, feats) = {
            let g = l.read();
            (g.schema.clone(), g.features.clone())
        };
        Ok(apply_query_options_in_memory(feats, &schema, opts, &CrsRegistry::new()))
    }

    async fn insert(&self, layer: &str, mut features: Vec<Feature>) -> StoreResult<Vec<String>> {
        let l = self
            .layers
            .entry(layer.to_string())
            .or_insert_with(|| {
                Arc::new(RwLock::new(MemLayer {
                    schema: FeatureSchema::empty(layer, "EPSG:4326"),
                    features: Vec::new(),
                }))
            })
            .clone();
        let mut g = l.write();
        let mut ids = Vec::new();
        for f in &mut features {
            if f.id.is_empty() {
                f.id = format!("{layer}.{}", Uuid::new_v4().simple());
            }
            ids.push(f.id.clone());
            g.features.push(f.clone());
        }
        Ok(ids)
    }

    async fn update(
        &self,
        layer: &str,
        filter: &Filter,
        props: &BTreeMap<String, AttributeValue>,
        geom: Option<Geometry<f64>>,
    ) -> StoreResult<usize> {
        let l = self
            .layers
            .get(layer)
            .ok_or_else(|| StoreError::NotFound(format!("Memory layer '{layer}'")))?;
        let mut g = l.write();
        let mut count = 0;
        for f in &mut g.features {
            if rgs_core::evaluate_filter(filter, f) {
                for (k, v) in props {
                    f.properties.insert(k.clone(), v.clone());
                }
                if let Some(new_g) = &geom {
                    f.geometry = Some(new_g.clone());
                }
                count += 1;
            }
        }
        Ok(count)
    }

    async fn delete(&self, layer: &str, filter: &Filter) -> StoreResult<usize> {
        let l = self
            .layers
            .get(layer)
            .ok_or_else(|| StoreError::NotFound(format!("Memory layer '{layer}'")))?;
        let mut g = l.write();
        let before = g.features.len();
        g.features.retain(|f| !rgs_core::evaluate_filter(filter, f));
        Ok(before - g.features.len())
    }

    fn store_kind(&self) -> &'static str {
        "Memory"
    }
}
