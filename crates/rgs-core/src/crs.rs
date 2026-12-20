use crate::model::BoundingBox;
use crate::{CoreError, CoreResult};
use geo_types::{Coord, Geometry, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon};
use proj4rs::proj::Proj;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::process::Command;

thread_local! {
    static PROJ_CACHE: RefCell<HashMap<String, Proj>> = RefCell::new(HashMap::new());
}

fn with_cached_proj_pair<R>(from_p4: &str, to_p4: &str, f: impl FnOnce(&Proj, &Proj) -> R) -> Option<R> {
    PROJ_CACHE.with(|cell| {
        let mut map = cell.borrow_mut();
        if !map.contains_key(from_p4) {
            let compiled = Proj::from_proj_string(from_p4).ok()?;
            map.insert(from_p4.to_string(), compiled);
        }
        if !map.contains_key(to_p4) {
            let compiled = Proj::from_proj_string(to_p4).ok()?;
            map.insert(to_p4.to_string(), compiled);
        }
        let from = map.get(from_p4)?;
        let to = map.get(to_p4)?;
        Some(f(from, to))
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrsInfo {
    pub code: String,
    pub authority: String,
    pub number: u32,
    pub name: String,
    pub proj4: String,
    pub is_geographic: bool,
    pub lat_lon_axis_order: bool,
    pub wkt: String,
}

pub enum CoordTransform {
    Identity,
    Wgs84ToMerc,
    MercToWgs84,
    ProjPair {
        from: Proj,
        to: Proj,
        src_geo: bool,
        dst_geo: bool,
    },
}

impl CoordTransform {
    #[inline]
    pub fn apply(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        match self {
            CoordTransform::Identity => Some((x, y)),
            CoordTransform::Wgs84ToMerc => Some(wgs84_to_mercator(x, y)),
            CoordTransform::MercToWgs84 => Some(mercator_to_wgs84(x, y)),
            CoordTransform::ProjPair { from, to, src_geo, dst_geo } => {
                let mut pt = if *src_geo {
                    (x.to_radians(), y.to_radians(), 0.0)
                } else {
                    (x, y, 0.0)
                };
                proj4rs::transform::transform(from, to, &mut pt).ok()?;
                let out = if *dst_geo {
                    (pt.0.to_degrees(), pt.1.to_degrees())
                } else {
                    (pt.0, pt.1)
                };
                if out.0.is_finite() && out.1.is_finite() {
                    Some(out)
                } else {
                    None
                }
            }
        }
    }
}

pub struct CrsRegistry {
    entries: BTreeMap<String, CrsInfo>,
}

impl Default for CrsRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl CrsRegistry {
    pub fn new() -> Self {
        let mut entries = BTreeMap::new();
        let mut add = |num: u32, name: &str, proj4: &str, is_geo: bool, lat_lon: bool, wkt: &str| {
            let code = format!("EPSG:{num}");
            entries.insert(
                code.clone(),
                CrsInfo {
                    code,
                    authority: "EPSG".to_string(),
                    number: num,
                    name: name.to_string(),
                    proj4: proj4.to_string(),
                    is_geographic: is_geo,
                    lat_lon_axis_order: lat_lon,
                    wkt: wkt.to_string(),
                },
            );
        };

        add(
            4326,
            "WGS 84",
            "+proj=longlat +datum=WGS84 +no_defs",
            true,
            true,
            r#"GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433],AUTHORITY["EPSG","4326"]]"#,
        );
        add(
            3857,
            "WGS 84 / Pseudo-Mercator",
            "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +wktext +no_defs",
            false,
            false,
            r#"PROJCS["WGS 84 / Pseudo-Mercator",GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]],PROJECTION["Mercator_1SP"],PARAMETER["central_meridian",0],PARAMETER["scale_factor",1],PARAMETER["false_easting",0],PARAMETER["false_northing",0],UNIT["metre",1],AUTHORITY["EPSG","3857"]]"#,
        );
        add(
            900913,
            "Google Maps Global Mercator",
            "+proj=merc +a=6378137 +b=6378137 +lat_ts=0 +lon_0=0 +x_0=0 +y_0=0 +k=1 +units=m +nadgrids=@null +wktext +no_defs",
            false,
            false,
            r#"PROJCS["Google Maps Global Mercator",GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433]],PROJECTION["Mercator_1SP"],UNIT["metre",1],AUTHORITY["EPSG","900913"]]"#,
        );
        add(
            3395,
            "WGS 84 / World Mercator",
            "+proj=merc +lon_0=0 +k=1 +x_0=0 +y_0=0 +datum=WGS84 +units=m +no_defs",
            false,
            false,
            r#"PROJCS["WGS 84 / World Mercator",AUTHORITY["EPSG","3395"]]"#,
        );
        add(
            4269,
            "NAD83",
            "+proj=longlat +datum=NAD83 +no_defs",
            true,
            true,
            r#"GEOGCS["NAD83",DATUM["North_American_Datum_1983",SPHEROID["GRS 1980",6378137,298.257222101]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433],AUTHORITY["EPSG","4269"]]"#,
        );
        add(
            4267,
            "NAD27",
            "+proj=longlat +ellps=clrk66 +towgs84=-8,160,176,0,0,0,0 +no_defs",
            true,
            true,
            r#"GEOGCS["NAD27",DATUM["North_American_Datum_1927",SPHEROID["Clarke 1866",6378206.4,294.978698213898]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433],AUTHORITY["EPSG","4267"]]"#,
        );
        add(
            26713,
            "NAD27 / UTM zone 13N",
            "+proj=utm +zone=13 +ellps=clrk66 +towgs84=-8,160,176,0,0,0,0 +units=m +no_defs",
            false,
            false,
            r#"PROJCS["NAD27 / UTM zone 13N",GEOGCS["NAD27",DATUM["North_American_Datum_1927",SPHEROID["Clarke 1866",6378206.4,294.978698213898]]],PROJECTION["Transverse_Mercator"],PARAMETER["central_meridian",-105],PARAMETER["scale_factor",0.9996],PARAMETER["false_easting",500000],PARAMETER["false_northing",0],UNIT["metre",1],AUTHORITY["EPSG","26713"]]"#,
        );
        add(
            24047,
            "Indian 1975 / UTM zone 47N",
            "+proj=utm +zone=47 +a=6377276.345 +rf=300.8017 +towgs84=210,814,289,0,0,0,0 +units=m +no_defs",
            false,
            false,
            r#"PROJCS["Indian 1975 / UTM zone 47N",UNIT["metre",1],AUTHORITY["EPSG","24047"]]"#,
        );
        add(
            24048,
            "Indian 1975 / UTM zone 48N",
            "+proj=utm +zone=48 +a=6377276.345 +rf=300.8017 +towgs84=210,814,289,0,0,0,0 +units=m +no_defs",
            false,
            false,
            r#"PROJCS["Indian 1975 / UTM zone 48N",UNIT["metre",1],AUTHORITY["EPSG","24048"]]"#,
        );
        add(
            2154,
            "RGF93 / Lambert-93",
            "+proj=lcc +lat_1=49 +lat_2=44 +lat_0=46.5 +lon_0=3 +x_0=700000 +y_0=6600000 +ellps=GRS80 +towgs84=0,0,0,0,0,0,0 +units=m +no_defs",
            false,
            false,
            r#"PROJCS["RGF93 / Lambert-93",UNIT["metre",1],AUTHORITY["EPSG","2154"]]"#,
        );
        add(
            27700,
            "OSGB 1936 / British National Grid",
            "+proj=tmerc +lat_0=49 +lon_0=-2 +k=0.9996012717 +x_0=400000 +y_0=-100000 +ellps=airy +towgs84=446.448,-125.157,542.06,0.15,0.247,0.842,-20.489 +units=m +no_defs",
            false,
            false,
            r#"PROJCS["OSGB 1936 / British National Grid",UNIT["metre",1],AUTHORITY["EPSG","27700"]]"#,
        );
        add(
            3035,
            "ETRS89-extended / LAEA Europe",
            "+proj=laea +lat_0=52 +lon_0=10 +x_0=4321000 +y_0=3210000 +ellps=GRS80 +units=m +no_defs",
            false,
            false,
            r#"PROJCS["ETRS89 / LAEA Europe",UNIT["metre",1],AUTHORITY["EPSG","3035"]]"#,
        );
        add(
            3005,
            "NAD83 / BC Albers",
            "+proj=aea +lat_1=50 +lat_2=58.5 +lat_0=45 +lon_0=-126 +x_0=1000000 +y_0=0 +datum=NAD83 +units=m +no_defs",
            false,
            false,
            r#"PROJCS["NAD83 / BC Albers",UNIT["metre",1],AUTHORITY["EPSG","3005"]]"#,
        );
        add(
            3413,
            "WGS 84 / NSIDC Sea Ice Polar Stereographic North",
            "+proj=stere +lat_0=90 +lat_ts=70 +lon_0=-45 +k=1 +x_0=0 +y_0=0 +datum=WGS84 +units=m +no_defs",
            false,
            false,
            r#"PROJCS["WGS 84 / NSIDC Sea Ice Polar Stereographic North",UNIT["metre",1],AUTHORITY["EPSG","3413"]]"#,
        );
        add(
            3031,
            "WGS 84 / Antarctic Polar Stereographic",
            "+proj=stere +lat_0=-90 +lat_ts=-71 +lon_0=0 +k=1 +x_0=0 +y_0=0 +datum=WGS84 +units=m +no_defs",
            false,
            false,
            r#"PROJCS["WGS 84 / Antarctic Polar Stereographic",UNIT["metre",1],AUTHORITY["EPSG","3031"]]"#,
        );
        add(
            25832,
            "ETRS89 / UTM zone 32N",
            "+proj=utm +zone=32 +ellps=GRS80 +units=m +no_defs",
            false,
            false,
            r#"PROJCS["ETRS89 / UTM zone 32N",UNIT["metre",1],AUTHORITY["EPSG","25832"]]"#,
        );
        add(
            25833,
            "ETRS89 / UTM zone 33N",
            "+proj=utm +zone=33 +ellps=GRS80 +units=m +no_defs",
            false,
            false,
            r#"PROJCS["ETRS89 / UTM zone 33N",UNIT["metre",1],AUTHORITY["EPSG","25833"]]"#,
        );
        add(
            404000,
            "Wildcard 2D Cartesian",
            "+proj=longlat +datum=WGS84 +no_defs",
            false,
            false,
            r#"LOCAL_CS["Wildcard 2D Cartesian plane in metric unit",LOCAL_DATUM["Unknown",0],UNIT["m",1],AUTHORITY["EPSG","404000"]]"#,
        );

        // Add all WGS84 UTM North (32601..=32660) & South (32701..=32760)
        for z in 1..=60u32 {
            let n_code = 32600 + z;
            add(
                n_code,
                &format!("WGS 84 / UTM zone {z}N"),
                &format!("+proj=utm +zone={z} +datum=WGS84 +units=m +no_defs"),
                false,
                false,
                &format!(r#"PROJCS["WGS 84 / UTM zone {z}N",UNIT["metre",1],AUTHORITY["EPSG","{n_code}"]]"#),
            );
            let s_code = 32700 + z;
            add(
                s_code,
                &format!("WGS 84 / UTM zone {z}S"),
                &format!("+proj=utm +zone={z} +south +datum=WGS84 +units=m +no_defs"),
                false,
                false,
                &format!(r#"PROJCS["WGS 84 / UTM zone {z}S",UNIT["metre",1],AUTHORITY["EPSG","{s_code}"]]"#),
            );
        }

        // CRS:84 alias (always lon,lat order!)
        entries.insert(
            "CRS:84".to_string(),
            CrsInfo {
                code: "CRS:84".to_string(),
                authority: "CRS".to_string(),
                number: 84,
                name: "WGS 84 (longitude-latitude)".to_string(),
                proj4: "+proj=longlat +datum=WGS84 +no_defs".to_string(),
                is_geographic: true,
                lat_lon_axis_order: false,
                wkt: r#"GEOGCS["WGS 84 (CRS84)",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433],AUTHORITY["OGC","CRS84"]]"#.to_string(),
            },
        );

        Self { entries }
    }

    pub fn normalize_code(raw: &str) -> String {
        let s = raw.trim();
        let up = s.to_uppercase();
        if up == "CRS:84" || up.ends_with(":CRS84") || up.ends_with("/CRS84") {
            return "CRS:84".to_string();
        }
        if let Some(pos) = up.rfind("EPSG:") {
            let num = up[pos + 5..].trim();
            let digits: String = num.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                if digits == "900913" {
                    return "EPSG:3857".to_string();
                }
                return format!("EPSG:{digits}");
            }
        }
        if let Some(pos) = up.rfind("EPSG::") {
            let num = up[pos + 6..].trim();
            let digits: String = num.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                if digits == "900913" {
                    return "EPSG:3857".to_string();
                }
                return format!("EPSG:{digits}");
            }
        }
        if let Some(pos) = up.rfind("/EPSG/") {
            let tail = &up[pos + 6..];
            let digits: String = tail
                .rsplit('/')
                .next()
                .unwrap_or("")
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !digits.is_empty() {
                return format!("EPSG:{digits}");
            }
        }
        if let Some(pos) = up.rfind(":EPSG::") {
            let digits: String = up[pos + 7..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if !digits.is_empty() {
                return format!("EPSG:{digits}");
            }
        }
        if s.chars().all(|c| c.is_ascii_digit()) && !s.is_empty() {
            return format!("EPSG:{s}");
        }
        up
    }

    pub fn get(&self, raw: &str) -> Option<&CrsInfo> {
        let norm = Self::normalize_code(raw);
        self.entries.get(&norm)
    }

    pub fn list(&self) -> Vec<&CrsInfo> {
        self.entries.values().collect()
    }

    pub fn search(&self, query: &str) -> Vec<&CrsInfo> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return self.entries.values().collect();
        }
        self.entries
            .values()
            .filter(|e| {
                e.code.to_lowercase().contains(&q)
                    || e.name.to_lowercase().contains(&q)
                    || e.proj4.to_lowercase().contains(&q)
            })
            .collect()
    }

    pub fn is_lat_lon_axis_order(&self, crs: &str) -> bool {
        self.get(crs).map(|c| c.lat_lon_axis_order).unwrap_or(false)
    }

    /// Infer an EPSG code from a .prj / WKT string.
    pub fn guess_from_wkt(&self, wkt: &str) -> String {
        let up = wkt.to_uppercase();
        if up.contains("3857") || up.contains("PSEUDO-MERCATOR") || up.contains("WEB_MERCATOR") {
            return "EPSG:3857".to_string();
        }
        if up.contains("26713") || (up.contains("NAD_1927") && up.contains("ZONE_13N")) {
            return "EPSG:26713".to_string();
        }
        if up.contains("24047") || (up.contains("INDIAN_1975") && up.contains("47N")) {
            return "EPSG:24047".to_string();
        }
        if up.contains("24048") || (up.contains("INDIAN_1975") && up.contains("48N")) {
            return "EPSG:24048".to_string();
        }
        if up.contains("NAD_1983") || up.contains("NAD83") {
            if !up.contains("PROJCS") {
                return "EPSG:4269".to_string();
            }
        }
        if up.contains("WGS_1984") || up.contains("WGS 84") {
            if up.contains("UTM") {
                if let Some(z) = extract_utm_zone(&up) {
                    let base = if up.contains("SOUTH") { 32700 } else { 32600 };
                    return format!("EPSG:{}", base + z);
                }
            }
            return "EPSG:4326".to_string();
        }
        // Generic AUTHORITY["EPSG","xxxx"] extraction
        if let Some(idx) = up.rfind("AUTHORITY[\"EPSG\",\"") {
            let tail = &up[idx + 18..];
            let digits: String = tail.chars().take_while(|c| c.is_ascii_digit()).collect();
            if !digits.is_empty() {
                return format!("EPSG:{digits}");
            }
        }
        "EPSG:4326".to_string()
    }

    /// Builds a zero-allocation reusable coordinate transformer for hot loops (raster resampling, large geometries).
    pub fn make_transform(&self, src_crs: &str, dst_crs: &str) -> Option<CoordTransform> {
        let src = Self::normalize_code(src_crs);
        let dst = Self::normalize_code(dst_crs);
        let src_eq = if src == "CRS:84" { "EPSG:4326" } else { src.as_str() };
        let dst_eq = if dst == "CRS:84" { "EPSG:4326" } else { dst.as_str() };
        if src_eq == dst_eq || dst_eq == "EPSG:404000" || src_eq == "EPSG:404000" {
            return Some(CoordTransform::Identity);
        }
        if src_eq == "EPSG:4326" && dst_eq == "EPSG:3857" {
            return Some(CoordTransform::Wgs84ToMerc);
        }
        if src_eq == "EPSG:3857" && dst_eq == "EPSG:4326" {
            return Some(CoordTransform::MercToWgs84);
        }
        let src_info = self.get(src_eq)?;
        let dst_info = self.get(dst_eq)?;
        let from = Proj::from_proj_string(&src_info.proj4).ok()?;
        let to = Proj::from_proj_string(&dst_info.proj4).ok()?;
        Some(CoordTransform::ProjPair {
            from,
            to,
            src_geo: src_info.is_geographic,
            dst_geo: dst_info.is_geographic,
        })
    }

    pub fn transform_point(&self, src_crs: &str, dst_crs: &str, x: f64, y: f64) -> CoreResult<(f64, f64)> {
        let src = Self::normalize_code(src_crs);
        let dst = Self::normalize_code(dst_crs);
        let src_eq = if src == "CRS:84" { "EPSG:4326" } else { src.as_str() };
        let dst_eq = if dst == "CRS:84" { "EPSG:4326" } else { dst.as_str() };

        if src_eq == dst_eq || dst_eq == "EPSG:404000" || src_eq == "EPSG:404000" {
            return Ok((x, y));
        }

        // Fast exact analytic formulas for WGS84 <-> Web Mercator
        if src_eq == "EPSG:4326" && dst_eq == "EPSG:3857" {
            return Ok(wgs84_to_mercator(x, y));
        }
        if src_eq == "EPSG:3857" && dst_eq == "EPSG:4326" {
            return Ok(mercator_to_wgs84(x, y));
        }

        // Pure-Rust proj4rs transformation for registered CRSes (thread-local cached Proj)
        if let (Some(src_info), Some(dst_info)) = (self.get(src_eq), self.get(dst_eq)) {
            let mut pt = if src_info.is_geographic {
                (x.to_radians(), y.to_radians(), 0.0)
            } else {
                (x, y, 0.0)
            };
            let ok = with_cached_proj_pair(&src_info.proj4, &dst_info.proj4, |from, to| {
                proj4rs::transform::transform(from, to, &mut pt).is_ok()
            })
            .unwrap_or(false);
            if ok {
                let out = if dst_info.is_geographic {
                    (pt.0.to_degrees(), pt.1.to_degrees())
                } else {
                    (pt.0, pt.1)
                };
                if out.0.is_finite() && out.1.is_finite() {
                    return Ok(out);
                }
            }
        }

        // Optional fallback to PROJ `cs2cs` CLI if installed on host / Docker image
        if let Ok(out) = cs2cs_transform(src_eq, dst_eq, x, y, self.is_lat_lon_axis_order(src_eq), self.is_lat_lon_axis_order(dst_eq)) {
            return Ok(out);
        }

        Err(CoreError::Crs(format!(
            "Unsupported coordinate transformation: {src_eq} -> {dst_eq}"
        )))
    }

    pub fn transform_bbox(&self, bbox: &BoundingBox, dst_crs: &str) -> CoreResult<BoundingBox> {
        let src_eq = Self::normalize_code(&bbox.crs);
        let dst_eq = Self::normalize_code(dst_crs);
        let s_cmp = if src_eq == "CRS:84" { "EPSG:4326" } else { src_eq.as_str() };
        let d_cmp = if dst_eq == "CRS:84" { "EPSG:4326" } else { dst_eq.as_str() };
        if s_cmp == d_cmp {
            return Ok(BoundingBox::new(bbox.minx, bbox.miny, bbox.maxx, bbox.maxy, dst_eq));
        }

        // Sample boundary points (5 per edge) to capture projection curvature accurately
        let mut minx = f64::INFINITY;
        let mut miny = f64::INFINITY;
        let mut maxx = f64::NEG_INFINITY;
        let mut maxy = f64::NEG_INFINITY;
        let steps = 4usize;
        for i in 0..=steps {
            let t = i as f64 / steps as f64;
            let samples = [
                (bbox.minx + (bbox.maxx - bbox.minx) * t, bbox.miny),
                (bbox.minx + (bbox.maxx - bbox.minx) * t, bbox.maxy),
                (bbox.minx, bbox.miny + (bbox.maxy - bbox.miny) * t),
                (bbox.maxx, bbox.miny + (bbox.maxy - bbox.miny) * t),
            ];
            for (sx, sy) in samples {
                if let Ok((tx, ty)) = self.transform_point(&bbox.crs, &dst_eq, sx, sy) {
                    if tx.is_finite() && ty.is_finite() {
                        minx = minx.min(tx);
                        miny = miny.min(ty);
                        maxx = maxx.max(tx);
                        maxy = maxy.max(ty);
                    }
                }
            }
        }
        if !minx.is_finite() {
            return Err(CoreError::Crs(format!(
                "Failed to transform bbox from {} to {}",
                bbox.crs, dst_eq
            )));
        }
        Ok(BoundingBox::new(minx, miny, maxx, maxy, dst_eq))
    }

    pub fn transform_geometry(
        &self,
        geom: &Geometry<f64>,
        src_crs: &str,
        dst_crs: &str,
    ) -> CoreResult<Geometry<f64>> {
        let s = Self::normalize_code(src_crs);
        let d = Self::normalize_code(dst_crs);
        let sc = if s == "CRS:84" { "EPSG:4326" } else { s.as_str() };
        let dc = if d == "CRS:84" { "EPSG:4326" } else { d.as_str() };
        if sc == dc {
            return Ok(geom.clone());
        }
        if let Some(tf) = self.make_transform(sc, dc) {
            return transform_geom_with(geom, &|c| {
                tf.apply(c.x, c.y)
                    .map(|(x, y)| Coord { x, y })
                    .ok_or_else(|| CoreError::Crs("Transform produced non-finite coordinate".into()))
            });
        }
        transform_geom_with(geom, &|c| {
            let (x, y) = self.transform_point(sc, dc, c.x, c.y)?;
            Ok(Coord { x, y })
        })
    }
}

fn transform_geom_with<F>(geom: &Geometry<f64>, tc: &F) -> CoreResult<Geometry<f64>>
where
    F: Fn(&Coord<f64>) -> CoreResult<Coord<f64>>,
{
    match geom {
        Geometry::Point(p) => Ok(Geometry::Point(Point(tc(&p.0)?))),
        Geometry::LineString(ls) => {
            let coords: CoreResult<Vec<_>> = ls.0.iter().map(tc).collect();
            Ok(Geometry::LineString(LineString(coords?)))
        }
        Geometry::Polygon(poly) => {
            let ext: CoreResult<Vec<_>> = poly.exterior().0.iter().map(tc).collect();
            let ints: CoreResult<Vec<LineString<f64>>> = poly
                .interiors()
                .iter()
                .map(|r| Ok(LineString(r.0.iter().map(tc).collect::<CoreResult<Vec<_>>>()?)))
                .collect();
            Ok(Geometry::Polygon(Polygon::new(LineString(ext?), ints?)))
        }
        Geometry::MultiPoint(mp) => {
            let pts: CoreResult<Vec<_>> = mp.0.iter().map(|p| Ok(Point(tc(&p.0)?))).collect();
            Ok(Geometry::MultiPoint(MultiPoint(pts?)))
        }
        Geometry::MultiLineString(ml) => {
            let lines: CoreResult<Vec<_>> = ml
                .0
                .iter()
                .map(|l| Ok(LineString(l.0.iter().map(tc).collect::<CoreResult<Vec<_>>>()?)))
                .collect();
            Ok(Geometry::MultiLineString(MultiLineString(lines?)))
        }
        Geometry::MultiPolygon(mp) => {
            let polys: CoreResult<Vec<_>> = mp
                .0
                .iter()
                .map(|p| {
                    let ext: CoreResult<Vec<_>> = p.exterior().0.iter().map(tc).collect();
                    let ints: CoreResult<Vec<LineString<f64>>> = p
                        .interiors()
                        .iter()
                        .map(|r| Ok(LineString(r.0.iter().map(tc).collect::<CoreResult<Vec<_>>>()?)))
                        .collect();
                    Ok(Polygon::new(LineString(ext?), ints?))
                })
                .collect();
            Ok(Geometry::MultiPolygon(MultiPolygon(polys?)))
        }
        Geometry::Line(l) => Ok(Geometry::LineString(LineString(vec![tc(&l.start)?, tc(&l.end)?]))),
        Geometry::Rect(r) => transform_geom_with(&Geometry::Polygon(r.to_polygon()), tc),
        Geometry::Triangle(t) => transform_geom_with(&Geometry::Polygon(t.to_polygon()), tc),
        Geometry::GeometryCollection(gc) => {
            let items: CoreResult<Vec<_>> = gc.0.iter().map(|g| transform_geom_with(g, tc)).collect();
            Ok(Geometry::GeometryCollection(geo_types::GeometryCollection(items?)))
        }
    }
}

pub const MERCATOR_ORIGIN_SHIFT: f64 = 20_037_508.342_789_244;

pub fn wgs84_to_mercator(lon: f64, lat: f64) -> (f64, f64) {
    let clamped_lat = lat.clamp(-85.051_128_779_806_6, 85.051_128_779_806_6);
    let x = lon * MERCATOR_ORIGIN_SHIFT / 180.0;
    let rad = clamped_lat.to_radians();
    let y = ((std::f64::consts::FRAC_PI_4 + rad / 2.0).tan().ln()) * (MERCATOR_ORIGIN_SHIFT / std::f64::consts::PI);
    (x, y)
}

pub fn mercator_to_wgs84(x: f64, y: f64) -> (f64, f64) {
    let lon = x * 180.0 / MERCATOR_ORIGIN_SHIFT;
    let lat = (2.0 * ((y * std::f64::consts::PI / MERCATOR_ORIGIN_SHIFT).exp()).atan()
        - std::f64::consts::FRAC_PI_2)
        .to_degrees();
    (lon, lat)
}

fn extract_utm_zone(up: &str) -> Option<u32> {
    let idx = up.find("ZONE")?;
    let tail = &up[idx + 4..];
    let digits: String = tail
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse::<u32>().ok().filter(|z| (1..=60).contains(z))
}

fn cs2cs_transform(src: &str, dst: &str, x: f64, y: f64, swap_in: bool, swap_out: bool) -> CoreResult<(f64, f64)> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new("cs2cs")
        .args(["-f", "%.8f", src, "+to", dst])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| CoreError::Crs(format!("cs2cs unavailable: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let (ix, iy) = if swap_in { (y, x) } else { (x, y) };
        let _ = writeln!(stdin, "{ix} {iy}");
    }
    let output = child
        .wait_with_output()
        .map_err(|e| CoreError::Crs(format!("cs2cs failed: {e}")))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let mut parts = text.split_whitespace();
    let ox: f64 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CoreError::Crs("cs2cs returned invalid X".into()))?;
    let oy: f64 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| CoreError::Crs("cs2cs returned invalid Y".into()))?;
    Ok(if swap_out { (oy, ox) } else { (ox, oy) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_wgs84_mercator_roundtrip() {
        let reg = CrsRegistry::new();
        let (mx, my) = reg.transform_point("EPSG:4326", "EPSG:3857", 100.5018, 13.7563).unwrap();
        let (lon, lat) = reg.transform_point("EPSG:3857", "EPSG:4326", mx, my).unwrap();
        assert!((lon - 100.5018).abs() < 1e-6);
        assert!((lat - 13.7563).abs() < 1e-6);
    }

    #[test]
    fn test_normalize_codes() {
        assert_eq!(CrsRegistry::normalize_code("urn:ogc:def:crs:EPSG::4326"), "EPSG:4326");
        assert_eq!(CrsRegistry::normalize_code("http://www.opengis.net/def/crs/EPSG/0/3857"), "EPSG:3857");
        assert_eq!(CrsRegistry::normalize_code("EPSG:900913"), "EPSG:3857");
        assert_eq!(CrsRegistry::normalize_code("CRS:84"), "CRS:84");
    }

    #[test]
    fn test_utm_transform() {
        let reg = CrsRegistry::new();
        let (ex, ny) = reg.transform_point("EPSG:4326", "EPSG:32647", 100.5018, 13.7563).unwrap();
        assert!((ex - 662_350.0).abs() < 1500.0, "unexpected easting: {ex}");
        assert!((ny - 1_521_200.0).abs() < 1500.0, "unexpected northing: {ny}");
        let (lon, lat) = reg.transform_point("EPSG:32647", "EPSG:4326", ex, ny).unwrap();
        assert!((lon - 100.5018).abs() < 1e-5);
        assert!((lat - 13.7563).abs() < 1e-5);
    }

    #[test]
    fn test_nad27_utm13n() {
        let reg = CrsRegistry::new();
        // Spearfish SD approx coordinates
        let (lon, lat) = reg.transform_point("EPSG:26713", "EPSG:4326", 595_000.0, 4_920_000.0).unwrap();
        assert!(lon > -104.2 && lon < -103.5, "lon={lon}");
        assert!(lat > 44.2 && lat < 44.6, "lat={lat}");
    }
}
