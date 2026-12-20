pub mod gdal_fallback;
pub mod geojson_store;
pub mod geopackage_store;
pub mod memory_store;
pub mod postgis_store;
pub mod raster_store;
pub mod shapefile_store;
pub mod wkb;
pub mod wms_client;

use async_trait::async_trait;
use dashmap::DashMap;
use geo_types::Geometry;
use rgs_core::{
    BoundingBox, Catalog, CoverageStoreInfo, CrsRegistry, DataStoreInfo, Feature,
    FeatureCollection, FeatureSchema, Filter, RasterData,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum StoreError {
    #[error("Not found: {0}")]
    NotFound(String),
    #[error("Unsupported store/format: {0}")]
    Unsupported(String),
    #[error("Connection error: {0}")]
    Connection(String),
    #[error("Query error: {0}")]
    Query(String),
    #[error("Read-only store: {0}")]
    ReadOnly(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Core error: {0}")]
    Core(#[from] rgs_core::CoreError),
}

pub type StoreResult<T> = Result<T, StoreError>;

#[derive(Debug, Clone, Default)]
pub struct QueryOptions {
    pub bbox: Option<BoundingBox>,
    pub filter: Option<Filter>,
    pub max_features: Option<usize>,
    pub start_index: usize,
    pub property_names: Option<Vec<String>>,
    pub sort_by: Option<(String, bool)>, // (field, ascending)
    pub target_crs: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DiscoveredLayer {
    pub name: String,
    pub native_crs: String,
    pub bbox: BoundingBox,
    pub geometry_type: String,
    pub feature_count: Option<usize>,
}

#[async_trait]
pub trait VectorDataStore: Send + Sync {
    async fn list_layers(&self) -> StoreResult<Vec<String>>;
    async fn describe(&self, layer: &str) -> StoreResult<FeatureSchema>;
    async fn bounds(&self, layer: &str) -> StoreResult<BoundingBox>;
    async fn query(&self, layer: &str, opts: &QueryOptions) -> StoreResult<FeatureCollection>;
    async fn query_arc(&self, layer: &str, opts: &QueryOptions) -> StoreResult<(FeatureSchema, Vec<Arc<Feature>>)> {
        let fc = self.query(layer, opts).await?;
        Ok((fc.schema, fc.features.into_iter().map(Arc::new).collect()))
    }
    async fn count(&self, layer: &str, opts: &QueryOptions) -> StoreResult<usize> {
        let mut q = opts.clone();
        q.max_features = None;
        q.start_index = 0;
        Ok(self.query(layer, &q).await?.features.len())
    }
    async fn insert(&self, _layer: &str, _features: Vec<Feature>) -> StoreResult<Vec<String>> {
        Err(StoreError::ReadOnly("Insert not supported by this store".into()))
    }
    async fn update(
        &self,
        _layer: &str,
        _filter: &Filter,
        _props: &BTreeMap<String, rgs_core::AttributeValue>,
        _geom: Option<Geometry<f64>>,
    ) -> StoreResult<usize> {
        Err(StoreError::ReadOnly("Update not supported by this store".into()))
    }
    async fn delete(&self, _layer: &str, _filter: &Filter) -> StoreResult<usize> {
        Err(StoreError::ReadOnly("Delete not supported by this store".into()))
    }
    fn store_kind(&self) -> &'static str;
}

#[async_trait]
pub trait RasterCoverageStore: Send + Sync {
    async fn read_raster(&self, target_bbox: Option<&BoundingBox>) -> StoreResult<RasterData>;
    async fn read_raster_arc(&self, target_bbox: Option<&BoundingBox>) -> StoreResult<Arc<RasterData>> {
        Ok(Arc::new(self.read_raster(target_bbox).await?))
    }
    async fn metadata(&self) -> StoreResult<(BoundingBox, String, usize, usize, usize)>;
    fn store_kind(&self) -> &'static str;
}

pub struct StoreManager {
    catalog: Arc<Catalog>,
    pub crs: Arc<CrsRegistry>,
    vector_cache: DashMap<String, Arc<dyn VectorDataStore>>,
    raster_cache: DashMap<String, Arc<dyn RasterCoverageStore>>,
    pub memory_stores: DashMap<String, Arc<memory_store::MemoryDataStore>>,
}

impl StoreManager {
    pub fn new(catalog: Arc<Catalog>, crs: Arc<CrsRegistry>) -> Self {
        Self {
            catalog,
            crs,
            vector_cache: DashMap::new(),
            raster_cache: DashMap::new(),
            memory_stores: DashMap::new(),
        }
    }

    pub fn invalidate(&self, key: &str) {
        self.vector_cache.remove(key);
        self.raster_cache.remove(key);
    }

    pub fn clear_cache(&self) {
        self.vector_cache.clear();
        self.raster_cache.clear();
    }

    pub fn cached_counts(&self) -> (usize, usize) {
        (self.vector_cache.len(), self.raster_cache.len())
    }

    pub async fn get_vector_store(&self, ds: &DataStoreInfo) -> StoreResult<Arc<dyn VectorDataStore>> {
        let key = format!("{}:{}", ds.workspace, ds.name);
        if let Some(cached) = self.vector_cache.get(&key) {
            return Ok(cached.value().clone());
        }
        let store = self.build_vector_store(ds).await?;
        self.vector_cache.insert(key, store.clone());
        Ok(store)
    }

    async fn build_vector_store(&self, ds: &DataStoreInfo) -> StoreResult<Arc<dyn VectorDataStore>> {
        let t = ds.store_type.to_lowercase();
        let dbtype = ds
            .connection_parameters
            .get("dbtype")
            .map(|s| s.to_lowercase())
            .unwrap_or_default();
        let url_param = ds
            .connection_parameters
            .get("url")
            .or_else(|| ds.connection_parameters.get("database"))
            .or_else(|| ds.connection_parameters.get("path"))
            .cloned()
            .unwrap_or_default();

        if t.contains("postgis") || dbtype == "postgis" {
            let pg = postgis_store::PostgisDataStore::connect(&ds.connection_parameters, self.crs.clone()).await?;
            return Ok(Arc::new(pg));
        }

        if t.contains("memory") || dbtype == "memory" {
            let key = format!("{}:{}", ds.workspace, ds.name);
            let mem = self
                .memory_stores
                .entry(key)
                .or_insert_with(|| Arc::new(memory_store::MemoryDataStore::new()))
                .clone();
            return Ok(mem);
        }

        let resolved: PathBuf = self.catalog.resolve_data_path(&url_param);
        let ext = resolved
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        if t.contains("geopkg") || t.contains("geopackage") || dbtype == "geopkg" || ext == "gpkg" {
            let gpkg = geopackage_store::GeoPackageDataStore::open(&resolved, self.crs.clone())?;
            return Ok(Arc::new(gpkg));
        }

        if t.contains("geojson") || dbtype == "geojson" || ext == "geojson" || ext == "json" {
            let gj = geojson_store::GeoJsonDataStore::open(&resolved, self.crs.clone())?;
            return Ok(Arc::new(gj));
        }

        if t.contains("shapefile") || t.contains("directory") || ext == "shp" || resolved.is_dir() {
            let shp = shapefile_store::ShapefileDataStore::open(&resolved, self.crs.clone())?;
            return Ok(Arc::new(shp));
        }

        // GDAL/OGR fallback for exotic vector formats (KML, GPX, DXF, MapInfo, FileGDB, etc.)
        if gdal_fallback::gdal_available() && resolved.exists() {
            let gdal = gdal_fallback::GdalVectorDataStore::open(&resolved, self.crs.clone())?;
            return Ok(Arc::new(gdal));
        }

        Err(StoreError::Unsupported(format!(
            "Cannot open DataStore '{}' (type='{}', url='{}')",
            ds.name, ds.store_type, url_param
        )))
    }

    pub async fn get_raster_store(&self, cs: &CoverageStoreInfo) -> StoreResult<Arc<dyn RasterCoverageStore>> {
        let key = format!("{}:{}", cs.workspace, cs.name);
        if let Some(cached) = self.raster_cache.get(&key) {
            return Ok(cached.value().clone());
        }
        let path = self.catalog.resolve_data_path(&cs.url);
        let t = cs.store_type.to_lowercase();
        let store: Arc<dyn RasterCoverageStore> = if t.contains("mosaic") || path.is_dir() {
            Arc::new(raster_store::ImageMosaicStore::open(&path, self.crs.clone())?)
        } else if t.contains("arcgrid") || path.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("asc")).unwrap_or(false) {
            Arc::new(raster_store::ArcGridStore::open(&path, self.crs.clone())?)
        } else if t.contains("worldimage") || matches!(path.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref(), Some("png" | "jpg" | "jpeg" | "gif")) {
            Arc::new(raster_store::WorldImageStore::open(&path, self.crs.clone())?)
        } else {
            Arc::new(raster_store::GeoTiffStore::open(&path, self.crs.clone())?)
        };
        self.raster_cache.insert(key, store.clone());
        Ok(store)
    }

    pub async fn test_datastore(&self, ds: &DataStoreInfo) -> StoreResult<Vec<String>> {
        let store = self.build_vector_store(ds).await?;
        store.list_layers().await
    }
}

pub fn apply_query_options_in_memory(
    mut features: Vec<Feature>,
    schema: &FeatureSchema,
    opts: &QueryOptions,
    crs: &CrsRegistry,
) -> FeatureCollection {
    // 1. Reproject features to target_crs first if requested and different
    let mut out_schema = schema.clone();
    if let Some(target) = &opts.target_crs {
        let tc = CrsRegistry::normalize_code(target);
        let sc = CrsRegistry::normalize_code(&schema.crs);
        if tc != sc {
            let mut ok = true;
            let reprojected: Vec<Feature> = features
                .iter()
                .map(|f| {
                    let g = f.geometry.as_ref().and_then(|geom| {
                        crs.transform_geometry(geom, &sc, &tc).ok()
                    });
                    if f.geometry.is_some() && g.is_none() {
                        ok = false;
                    }
                    Feature::new(f.id.clone(), g, f.properties.clone())
                })
                .collect();
            if ok {
                features = reprojected;
                out_schema.crs = tc;
            }
        }
    }

    // 2. BBOX filter (transform bbox into out_schema.crs if needed)
    if let Some(bb) = &opts.bbox {
        let query_bb = crs
            .transform_bbox(bb, &out_schema.crs)
            .unwrap_or_else(|_| bb.clone());
        features.retain(|f| {
            f.bbox(&out_schema.crs)
                .map(|fb| fb.intersects(&query_bb))
                .unwrap_or(false)
        });
    }

    // 3. Attribute / CQL / OGC Filter
    if let Some(filter) = &opts.filter {
        features.retain(|f| rgs_core::evaluate_filter(filter, f));
    }

    // 4. Sort
    if let Some((sort_col, asc)) = &opts.sort_by {
        features.sort_by(|a, b| {
            let va = a.get_property(sort_col);
            let vb = b.get_property(sort_col);
            let ord = match (va.and_then(|v| v.as_f64()), vb.and_then(|v| v.as_f64())) {
                (Some(na), Some(nb)) => na.partial_cmp(&nb).unwrap_or(std::cmp::Ordering::Equal),
                _ => {
                    let sa = va.map(|v| v.as_string_lossy()).unwrap_or_default();
                    let sb = vb.map(|v| v.as_string_lossy()).unwrap_or_default();
                    sa.cmp(&sb)
                }
            };
            if *asc { ord } else { ord.reverse() }
        });
    }

    let total_matched = features.len();

    // 5. Paging
    if opts.start_index > 0 {
        if opts.start_index >= features.len() {
            features.clear();
        } else {
            features = features.split_off(opts.start_index);
        }
    }
    if let Some(limit) = opts.max_features {
        features.truncate(limit);
    }

    // 6. Property projection
    if let Some(prop_names) = &opts.property_names {
        if !prop_names.is_empty() {
            let lower: Vec<String> = prop_names.iter().map(|s| s.to_lowercase()).collect();
            for f in &mut features {
                f.properties
                    .retain(|k, _| lower.iter().any(|p| p == &k.to_lowercase()));
            }
        }
    }

    // 7. Compute collection bbox
    let mut bbox: Option<BoundingBox> = None;
    for f in &features {
        if let Some(fb) = f.bbox(&out_schema.crs) {
            bbox = Some(match bbox {
                Some(acc) => acc.union(&fb),
                None => fb,
            });
        }
    }

    FeatureCollection {
        schema: out_schema,
        features,
        total_matched: Some(total_matched),
        bbox,
    }
}
