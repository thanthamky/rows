use crate::geojson_store::GeoJsonDataStore;
use crate::{QueryOptions, StoreError, StoreResult, VectorDataStore};
use async_trait::async_trait;
use rgs_core::{BoundingBox, CrsRegistry, FeatureCollection, FeatureSchema};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, LazyLock};

static GDAL_AVAILABLE: LazyLock<bool> = LazyLock::new(|| {
    Command::new("ogrinfo")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
});

static GDAL_VERSION: LazyLock<Option<String>> = LazyLock::new(|| {
    let out = Command::new("gdalinfo").arg("--version").output().ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        None
    }
});

pub fn gdal_available() -> bool {
    *GDAL_AVAILABLE
}

pub fn gdal_version() -> Option<String> {
    GDAL_VERSION.clone()
}

/// Converts any GDAL-readable raster (LZW/Deflate/JPEG/JP2/IMG/etc.) into an uncompressed GeoTIFF
/// so the pure-Rust `tiff` reader can ingest it reliably.
pub fn gdal_normalize_geotiff(src: impl AsRef<Path>, dst: impl AsRef<Path>) -> StoreResult<()> {
    let src = src.as_ref();
    let dst = dst.as_ref();
    let out = Command::new("gdal_translate")
        .args([
            "-of",
            "GTiff",
            "-co",
            "COMPRESS=NONE",
            "-co",
            "TILED=NO",
            src.to_str().unwrap_or(""),
            dst.to_str().unwrap_or(""),
        ])
        .output()
        .map_err(|e| StoreError::Connection(format!("gdal_translate invocation failed: {e}")))?;
    if !out.status.success() {
        return Err(StoreError::Query(format!(
            "gdal_translate failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(())
}

/// GDAL/OGR fallback vector store: converts any OGR-supported format (KML, GPX, DXF,
/// MapInfo TAB, FileGDB, FlatGeobuf, etc.) to GeoJSON via `ogr2ogr` into a temp file.
pub struct GdalVectorDataStore {
    inner: GeoJsonDataStore,
    _tmp: tempfile::TempDir,
    _src: PathBuf,
}

impl GdalVectorDataStore {
    pub fn open(path: impl AsRef<Path>, crs: Arc<CrsRegistry>) -> StoreResult<Self> {
        let src = path.as_ref().to_path_buf();
        let tmp = tempfile::tempdir()?;
        let out_gj = tmp.path().join(format!(
            "{}.geojson",
            src.file_stem().and_then(|s| s.to_str()).unwrap_or("layer")
        ));
        let status = Command::new("ogr2ogr")
            .args([
                "-f",
                "GeoJSON",
                "-t_srs",
                "EPSG:4326",
                out_gj.to_str().unwrap_or("out.geojson"),
                src.to_str().unwrap_or(""),
            ])
            .output()
            .map_err(|e| StoreError::Connection(format!("ogr2ogr invocation failed: {e}")))?;
        if !status.status.success() {
            return Err(StoreError::Query(format!(
                "ogr2ogr failed: {}",
                String::from_utf8_lossy(&status.stderr)
            )));
        }
        let inner = GeoJsonDataStore::open(&out_gj, crs)?;
        Ok(Self {
            inner,
            _tmp: tmp,
            _src: src,
        })
    }
}

#[async_trait]
impl VectorDataStore for GdalVectorDataStore {
    async fn list_layers(&self) -> StoreResult<Vec<String>> {
        self.inner.list_layers().await
    }
    async fn describe(&self, layer: &str) -> StoreResult<FeatureSchema> {
        self.inner.describe(layer).await
    }
    async fn bounds(&self, layer: &str) -> StoreResult<BoundingBox> {
        self.inner.bounds(layer).await
    }
    async fn query(&self, layer: &str, opts: &QueryOptions) -> StoreResult<FeatureCollection> {
        self.inner.query(layer, opts).await
    }
    fn store_kind(&self) -> &'static str {
        "GDAL/OGR"
    }
}
