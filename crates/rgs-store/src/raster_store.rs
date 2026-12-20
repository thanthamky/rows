use crate::{RasterCoverageStore, StoreError, StoreResult};
use async_trait::async_trait;
use rgs_core::{BoundingBox, CrsRegistry, RasterBand, RasterData, SampleType};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tiff::decoder::{Decoder, DecodingResult};
use tiff::tags::Tag;

const TAG_MODEL_PIXEL_SCALE: u16 = 33550;
const TAG_MODEL_TIEPOINT: u16 = 33922;
const TAG_MODEL_TRANSFORMATION: u16 = 34264;
const TAG_GEO_KEY_DIRECTORY: u16 = 34735;
const TAG_GDAL_NODATA: u16 = 42113;

pub struct GeoTiffStore {
    path: PathBuf,
    crs: Arc<CrsRegistry>,
    meta: (BoundingBox, String, usize, usize, usize),
    cached: Arc<RasterData>,
}

impl GeoTiffStore {
    pub fn open(path: impl AsRef<Path>, crs: Arc<CrsRegistry>) -> StoreResult<Self> {
        let p = path.as_ref().to_path_buf();
        if !p.exists() {
            return Err(StoreError::NotFound(format!("GeoTIFF not found: {}", p.display())));
        }
        let raster = Arc::new(read_geotiff_file(&p)?);
        let meta = (raster.bbox.clone(), raster.crs.clone(), raster.width, raster.height, raster.bands.len());
        Ok(Self { path: p, crs, meta, cached: raster })
    }
}

#[async_trait]
impl RasterCoverageStore for GeoTiffStore {
    async fn read_raster(&self, _target_bbox: Option<&BoundingBox>) -> StoreResult<RasterData> {
        let _ = (&self.crs, &self.path);
        Ok((*self.cached).clone())
    }

    async fn read_raster_arc(&self, _target_bbox: Option<&BoundingBox>) -> StoreResult<Arc<RasterData>> {
        Ok(self.cached.clone())
    }

    async fn metadata(&self) -> StoreResult<(BoundingBox, String, usize, usize, usize)> {
        Ok(self.meta.clone())
    }

    fn store_kind(&self) -> &'static str {
        "GeoTIFF"
    }
}

pub fn read_geotiff_file(path: &Path) -> StoreResult<RasterData> {
    let file = File::open(path)?;
    let mut dec = Decoder::new(file)
        .map_err(|e| StoreError::Query(format!("TIFF decode error {}: {e}", path.display())))?;
    let (w, h) = dec
        .dimensions()
        .map_err(|e| StoreError::Query(format!("TIFF dims error: {e}")))?;
    let width = w as usize;
    let height = h as usize;

    let pixel_scale = read_f64_vec(&mut dec, TAG_MODEL_PIXEL_SCALE);
    let tiepoint = read_f64_vec(&mut dec, TAG_MODEL_TIEPOINT);
    let transform = read_f64_vec(&mut dec, TAG_MODEL_TRANSFORMATION);
    let geokeys = read_u16_vec(&mut dec, TAG_GEO_KEY_DIRECTORY);
    let nodata = dec
        .get_tag_ascii_string(Tag::from_u16_exhaustive(TAG_GDAL_NODATA))
        .ok()
        .and_then(|s| s.trim_matches('\0').trim().parse::<f64>().ok());

    let crs_code = parse_geokeys_epsg(&geokeys).unwrap_or_else(|| {
        // Check sidecar .prj file
        let prj = path.with_extension("prj");
        fs::read_to_string(prj)
            .map(|wkt| CrsRegistry::new().guess_from_wkt(&wkt))
            .unwrap_or_else(|_| "EPSG:4326".to_string())
    });

    let bbox = if let (Some(scale), Some(tp)) = (&pixel_scale, &tiepoint) {
        if scale.len() >= 2 && tp.len() >= 6 {
            let minx = tp[3] - tp[0] * scale[0];
            let maxy = tp[4] + tp[1] * scale[1];
            let maxx = minx + (width as f64) * scale[0];
            let miny = maxy - (height as f64) * scale[1];
            BoundingBox::new(minx, miny, maxx, maxy, &crs_code)
        } else {
            fallback_world_file_bbox(path, width, height, &crs_code)
        }
    } else if let Some(m) = &transform {
        if m.len() >= 16 {
            let minx = m[3];
            let maxy = m[7];
            let maxx = minx + m[0] * width as f64;
            let miny = maxy + m[5] * height as f64;
            BoundingBox::new(minx.min(maxx), miny.min(maxy), minx.max(maxx), miny.max(maxy), &crs_code)
        } else {
            fallback_world_file_bbox(path, width, height, &crs_code)
        }
    } else {
        fallback_world_file_bbox(path, width, height, &crs_code)
    };

    let decoded = dec
        .read_image()
        .map_err(|e| StoreError::Query(format!("TIFF read_image error {}: {e}", path.display())))?;
    let total_pixels = width * height;

    let (sample_type, flat): (SampleType, Vec<f64>) = match decoded {
        DecodingResult::U8(v) => (SampleType::U8, v.into_iter().map(|x| x as f64).collect()),
        DecodingResult::U16(v) => (SampleType::U16, v.into_iter().map(|x| x as f64).collect()),
        DecodingResult::I16(v) => (SampleType::I16, v.into_iter().map(|x| x as f64).collect()),
        DecodingResult::I32(v) => (SampleType::I32, v.into_iter().map(|x| x as f64).collect()),
        DecodingResult::U32(v) => (SampleType::I32, v.into_iter().map(|x| x as f64).collect()),
        DecodingResult::F32(v) => (SampleType::F32, v.into_iter().map(|x| x as f64).collect()),
        DecodingResult::F64(v) => (SampleType::F64, v),
        DecodingResult::I8(v) => (SampleType::I16, v.into_iter().map(|x| x as f64).collect()),
        DecodingResult::U64(v) => (SampleType::F64, v.into_iter().map(|x| x as f64).collect()),
        DecodingResult::I64(v) => (SampleType::F64, v.into_iter().map(|x| x as f64).collect()),
    };

    let nbands = (flat.len() / total_pixels.max(1)).max(1);
    let mut bands = Vec::with_capacity(nbands);
    for b in 0..nbands {
        let mut data = Vec::with_capacity(total_pixels);
        for px in 0..total_pixels {
            data.push(flat.get(px * nbands + b).copied().unwrap_or(0.0));
        }
        let bname = match (nbands, b) {
            (1, 0) => "GRAY_INDEX".to_string(),
            (3 | 4, 0) => "RED_BAND".to_string(),
            (3 | 4, 1) => "GREEN_BAND".to_string(),
            (3 | 4, 2) => "BLUE_BAND".to_string(),
            (4, 3) => "ALPHA_BAND".to_string(),
            _ => format!("BAND_{}", b + 1),
        };
        bands.push(RasterBand::new(bname, sample_type, data, nodata));
    }

    Ok(RasterData {
        width,
        height,
        bbox,
        crs: crs_code,
        bands,
    })
}

fn read_f64_vec(dec: &mut Decoder<File>, tag_num: u16) -> Option<Vec<f64>> {
    dec.get_tag_f64_vec(Tag::from_u16_exhaustive(tag_num)).ok()
}

fn read_u16_vec(dec: &mut Decoder<File>, tag_num: u16) -> Option<Vec<u16>> {
    dec.get_tag_u16_vec(Tag::from_u16_exhaustive(tag_num)).ok()
}

fn parse_geokeys_epsg(keys: &Option<Vec<u16>>) -> Option<String> {
    let k = keys.as_ref()?;
    if k.len() < 4 {
        return None;
    }
    let num_keys = k[3] as usize;
    let mut geo_epsg = None;
    let mut proj_epsg = None;
    for i in 0..num_keys {
        let base = 4 + i * 4;
        if base + 3 >= k.len() {
            break;
        }
        let key_id = k[base];
        let tiff_loc = k[base + 1];
        let val = k[base + 3];
        if tiff_loc == 0 && val > 0 && val != 32767 {
            if key_id == 3072 {
                proj_epsg = Some(val); // ProjectedCSTypeGeoKey
            } else if key_id == 2048 {
                geo_epsg = Some(val); // GeographicTypeGeoKey
            }
        }
    }
    proj_epsg
        .or(geo_epsg)
        .map(|code| format!("EPSG:{code}"))
}

fn fallback_world_file_bbox(path: &Path, w: usize, h: usize, crs: &str) -> BoundingBox {
    let exts = ["tfw", "wld", "pgw", "jgw", "pngw", "jpgw", "tifw"];
    for ext in exts {
        let wf = path.with_extension(ext);
        if let Ok(content) = fs::read_to_string(&wf) {
            let nums: Vec<f64> = content.lines().filter_map(|l| l.trim().parse().ok()).collect();
            if nums.len() >= 6 {
                let dx = nums[0];
                let dy = nums[3];
                let x0 = nums[4] - dx / 2.0;
                let y0 = nums[5] - dy / 2.0;
                let x1 = x0 + dx * w as f64;
                let y1 = y0 + dy * h as f64;
                return BoundingBox::new(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1), crs);
            }
        }
    }
    BoundingBox::new(-180.0, -90.0, 180.0, 90.0, crs)
}

pub struct WorldImageStore {
    path: PathBuf,
    raster: Arc<RasterData>,
}

impl WorldImageStore {
    pub fn open(path: impl AsRef<Path>, _crs: Arc<CrsRegistry>) -> StoreResult<Self> {
        let p = path.as_ref().to_path_buf();
        let img = image::open(&p)
            .map_err(|e| StoreError::Query(format!("WorldImage decode error: {e}")))?
            .to_rgba8();
        let w = img.width() as usize;
        let h = img.height() as usize;
        let prj = p.with_extension("prj");
        let crs_code = fs::read_to_string(prj)
            .map(|wkt| CrsRegistry::new().guess_from_wkt(&wkt))
            .unwrap_or_else(|_| "EPSG:4326".to_string());
        let bbox = fallback_world_file_bbox(&p, w, h, &crs_code);
        let mut r = Vec::with_capacity(w * h);
        let mut g = Vec::with_capacity(w * h);
        let mut b = Vec::with_capacity(w * h);
        let mut a = Vec::with_capacity(w * h);
        for px in img.pixels() {
            r.push(px[0] as f64);
            g.push(px[1] as f64);
            b.push(px[2] as f64);
            a.push(px[3] as f64);
        }
        let raster = RasterData {
            width: w,
            height: h,
            bbox,
            crs: crs_code,
            bands: vec![
                RasterBand::new("RED_BAND", SampleType::U8, r, None),
                RasterBand::new("GREEN_BAND", SampleType::U8, g, None),
                RasterBand::new("BLUE_BAND", SampleType::U8, b, None),
                RasterBand::new("ALPHA_BAND", SampleType::U8, a, None),
            ],
        };
        Ok(Self { path: p, raster: Arc::new(raster) })
    }
}

#[async_trait]
impl RasterCoverageStore for WorldImageStore {
    async fn read_raster(&self, _target_bbox: Option<&BoundingBox>) -> StoreResult<RasterData> {
        let _ = &self.path;
        Ok((*self.raster).clone())
    }
    async fn read_raster_arc(&self, _target_bbox: Option<&BoundingBox>) -> StoreResult<Arc<RasterData>> {
        Ok(self.raster.clone())
    }
    async fn metadata(&self) -> StoreResult<(BoundingBox, String, usize, usize, usize)> {
        Ok((self.raster.bbox.clone(), self.raster.crs.clone(), self.raster.width, self.raster.height, self.raster.bands.len()))
    }
    fn store_kind(&self) -> &'static str {
        "WorldImage"
    }
}

pub struct ArcGridStore {
    raster: Arc<RasterData>,
}

impl ArcGridStore {
    pub fn open(path: impl AsRef<Path>, _crs: Arc<CrsRegistry>) -> StoreResult<Self> {
        let p = path.as_ref();
        let text = fs::read_to_string(p)?;
        let mut ncols = 0usize;
        let mut nrows = 0usize;
        let mut xll = 0.0f64;
        let mut yll = 0.0f64;
        let mut cell = 1.0f64;
        let mut nodata: Option<f64> = Some(-9999.0);
        let mut vals = Vec::new();
        let mut in_data = false;

        for line in text.lines() {
            let t = line.trim();
            if t.is_empty() { continue; }
            if !in_data {
                let parts: Vec<&str> = t.split_whitespace().collect();
                if parts.len() == 2 {
                    match parts[0].to_lowercase().as_str() {
                        "ncols" => ncols = parts[1].parse().unwrap_or(0),
                        "nrows" => nrows = parts[1].parse().unwrap_or(0),
                        "xllcorner" => xll = parts[1].parse().unwrap_or(0.0),
                        "yllcorner" => yll = parts[1].parse().unwrap_or(0.0),
                        "xllcenter" => xll = parts[1].parse::<f64>().unwrap_or(0.0) - cell / 2.0,
                        "yllcenter" => yll = parts[1].parse::<f64>().unwrap_or(0.0) - cell / 2.0,
                        "cellsize" => cell = parts[1].parse().unwrap_or(1.0),
                        "nodata_value" => nodata = parts[1].parse().ok(),
                        _ => {
                            in_data = true;
                            for p in parts {
                                if let Ok(v) = p.parse::<f64>() { vals.push(v); }
                            }
                        }
                    }
                    continue;
                }
                in_data = true;
            }
            for tok in t.split_whitespace() {
                if let Ok(v) = tok.parse::<f64>() {
                    vals.push(v);
                }
            }
        }
        let bbox = BoundingBox::new(xll, yll, xll + ncols as f64 * cell, yll + nrows as f64 * cell, "EPSG:4326");
        Ok(Self {
            raster: Arc::new(RasterData {
                width: ncols,
                height: nrows,
                bbox,
                crs: "EPSG:4326".to_string(),
                bands: vec![RasterBand::new("GRAY_INDEX", SampleType::F32, vals, nodata)],
            }),
        })
    }
}

#[async_trait]
impl RasterCoverageStore for ArcGridStore {
    async fn read_raster(&self, _target_bbox: Option<&BoundingBox>) -> StoreResult<RasterData> {
        Ok((*self.raster).clone())
    }
    async fn read_raster_arc(&self, _target_bbox: Option<&BoundingBox>) -> StoreResult<Arc<RasterData>> {
        Ok(self.raster.clone())
    }
    async fn metadata(&self) -> StoreResult<(BoundingBox, String, usize, usize, usize)> {
        Ok((self.raster.bbox.clone(), self.raster.crs.clone(), self.raster.width, self.raster.height, self.raster.bands.len()))
    }
    fn store_kind(&self) -> &'static str {
        "ArcGrid"
    }
}

/// GeoServer ImageMosaic reader: caches decoded GeoTIFF tiles in memory and composites intersecting tiles fast.
pub struct ImageMosaicStore {
    tiles: Vec<RasterData>,
    bbox: BoundingBox,
    crs: String,
    bands: usize,
}

impl ImageMosaicStore {
    pub fn open(dir: impl AsRef<Path>, _crs: Arc<CrsRegistry>) -> StoreResult<Self> {
        let p = dir.as_ref();
        let actual_dir = if p.is_file() {
            p.parent().unwrap_or(p)
        } else {
            p
        };
        let mut paths = Vec::new();
        for entry in fs::read_dir(actual_dir)? {
            let ep = entry?.path();
            if matches!(
                ep.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()).as_deref(),
                Some("tif" | "tiff")
            ) {
                paths.push(ep);
            }
        }
        paths.sort();
        if paths.is_empty() {
            return Err(StoreError::NotFound("ImageMosaic directory contains no GeoTIFF tiles".into()));
        }
        let mut union_bb: Option<BoundingBox> = None;
        let mut crs_code = "EPSG:4326".to_string();
        let mut bands = 1usize;
        let mut tiles = Vec::with_capacity(paths.len());
        for t in &paths {
            if let Ok(r) = read_geotiff_file(t) {
                crs_code = r.crs.clone();
                bands = r.bands.len().max(bands);
                union_bb = Some(match union_bb {
                    Some(a) => a.union(&r.bbox),
                    None => r.bbox.clone(),
                });
                tiles.push(r);
            }
        }
        Ok(Self {
            tiles,
            bbox: union_bb.unwrap_or_default(),
            crs: crs_code,
            bands,
        })
    }
}

#[async_trait]
impl RasterCoverageStore for ImageMosaicStore {
    async fn read_raster(&self, target_bbox: Option<&BoundingBox>) -> StoreResult<RasterData> {
        let out_w = 512usize;
        let out_h = 384usize;
        let bb = target_bbox.cloned().unwrap_or_else(|| self.bbox.clone());
        let intersecting: Vec<&RasterData> = self.tiles.iter().filter(|r| r.bbox.intersects(&bb)).collect();
        let nbands = intersecting.first().map(|r| r.bands.len()).unwrap_or(self.bands);
        let mut out_bands: Vec<Vec<f64>> = vec![vec![f64::NAN; out_w * out_h]; nbands];
        let bw = bb.width();
        let bh = bb.height();
        let dx = bw / out_w as f64;
        let dy = bh / out_h as f64;
        for row in 0..out_h {
            let y = bb.maxy - (row as f64 + 0.5) * dy;
            let row_off = row * out_w;
            for col in 0..out_w {
                let x = bb.minx + (col as f64 + 0.5) * dx;
                for tile in &intersecting {
                    let tb = &tile.bbox;
                    if x < tb.minx || x > tb.maxx || y < tb.miny || y > tb.maxy {
                        continue;
                    }
                    let tc = (((x - tb.minx) / tb.width().max(1e-15)) * tile.width as f64) as isize;
                    let tr = (((tb.maxy - y) / tb.height().max(1e-15)) * tile.height as f64) as isize;
                    if tc < 0 || tr < 0 || tc >= tile.width as isize || tr >= tile.height as isize {
                        continue;
                    }
                    let idx = (tr as usize) * tile.width + (tc as usize);
                    for (bi, band) in tile.bands.iter().enumerate() {
                        if bi < nbands {
                            let v = band.data[idx];
                            if !band.is_nodata(v) {
                                out_bands[bi][row_off + col] = v;
                            }
                        }
                    }
                    break;
                }
            }
        }
        Ok(RasterData {
            width: out_w,
            height: out_h,
            bbox: bb,
            crs: self.crs.clone(),
            bands: out_bands
                .into_iter()
                .enumerate()
                .map(|(i, data)| RasterBand::new(format!("BAND_{}", i + 1), SampleType::U8, data, None))
                .collect(),
        })
    }
    async fn metadata(&self) -> StoreResult<(BoundingBox, String, usize, usize, usize)> {
        Ok((self.bbox.clone(), self.crs.clone(), 512, 256, self.bands))
    }
    fn store_kind(&self) -> &'static str {
        "ImageMosaic"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reads_geoserver_sfdem_geotiff() {
        let p = Path::new("/home/geo/rustgeoserver/reference/geoserver/data/release/data/sf/sfdem.tif");
        if p.exists() {
            let r = read_geotiff_file(p).unwrap();
            assert!(r.width > 100 && r.height > 100);
            assert_eq!(r.crs, "EPSG:26713", "got crs {}", r.crs);
            assert!((r.bbox.minx - 589980.0).abs() < 1.0, "got minx {}", r.bbox.minx);
            assert!((r.bbox.maxy - 4928010.0).abs() < 1.0, "got maxy {}", r.bbox.maxy);
            assert_eq!(r.bands.len(), 1);
            assert!(r.bands[0].min >= 1000.0, "nodata leaked into min: {}", r.bands[0].min);
            assert!(r.bands[0].max > r.bands[0].min && r.bands[0].max < 2000.0);
        }
    }

    #[test]
    fn test_reads_all_sample_coverages_and_mosaic() {
        let base = Path::new("/home/geo/rustgeoserver/sample_data");
        if !base.exists() { return; }
        for rel in [
            "coverages/arc_sample/precip30min.tif",
            "coverages/img_sample/Pk50095.tif",
            "coverages/img_sample/usa.tif",
        ] {
            let r = read_geotiff_file(&base.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
            assert!(r.width > 0 && r.height > 0 && !r.bands.is_empty(), "{rel}");
        }
        let m = ImageMosaicStore::open(
            base.join("coverages/mosaic_sample/mosaic.shp"),
            Arc::new(CrsRegistry::new()),
        )
        .unwrap();
        assert!(m.tiles.len() >= 10, "expected >=10 mosaic tiles, got {}", m.tiles.len());
    }
}
