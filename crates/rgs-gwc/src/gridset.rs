use rgs_core::crs::MERCATOR_ORIGIN_SHIFT;
use rgs_core::BoundingBox;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GridSet {
    pub name: String,
    pub srs: String,
    pub extent: BoundingBox,
    pub tile_width: u32,
    pub tile_height: u32,
    pub levels: u8,
    pub root_cols: u64,
    pub root_rows: u64,
    pub description: String,
}

impl GridSet {
    pub fn matrix_dims(&self, z: u8) -> (u64, u64) {
        let factor = 1u64.checked_shl(z as u32).unwrap_or(1);
        (self.root_cols.saturating_mul(factor), self.root_rows.saturating_mul(factor))
    }

    /// Computes tile world bbox where `row = 0` is TOP (standard WMTS/XYZ).
    pub fn tile_bbox_top_down(&self, z: u8, col: u64, row: u64) -> BoundingBox {
        let (cols, rows) = self.matrix_dims(z);
        let tw = self.extent.width() / cols.max(1) as f64;
        let th = self.extent.height() / rows.max(1) as f64;
        let minx = self.extent.minx + col as f64 * tw;
        let maxx = minx + tw;
        let maxy = self.extent.maxy - row as f64 * th;
        let miny = maxy - th;
        BoundingBox::new(minx, miny, maxx, maxy, &self.srs)
    }

    /// Computes tile world bbox where `y = 0` is BOTTOM (standard TMS).
    pub fn tile_bbox_tms(&self, z: u8, x: u64, y: u64) -> BoundingBox {
        let (_cols, rows) = self.matrix_dims(z);
        let top_down_row = rows.saturating_sub(1).saturating_sub(y);
        self.tile_bbox_top_down(z, x, top_down_row)
    }

    pub fn scale_denominator(&self, z: u8) -> f64 {
        let (cols, _) = self.matrix_dims(z);
        let res = self.extent.width() / (cols.max(1) as f64 * self.tile_width.max(1) as f64);
        let meters_per_unit = if self.srs == "EPSG:4326" || self.srs == "CRS:84" {
            111_319.490_793_273_58
        } else {
            1.0
        };
        (res * meters_per_unit) / 0.00028
    }
}

pub struct GridSetRegistry {
    sets: parking_lot::RwLock<BTreeMap<String, GridSet>>,
}

impl Default for GridSetRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl GridSetRegistry {
    pub fn new() -> Self {
        let mut m = BTreeMap::new();
        m.insert(
            "EPSG:4326".to_string(),
            GridSet {
                name: "EPSG:4326".into(),
                srs: "EPSG:4326".into(),
                extent: BoundingBox::new(-180.0, -90.0, 180.0, 90.0, "EPSG:4326"),
                tile_width: 256,
                tile_height: 256,
                levels: 22,
                root_cols: 2,
                root_rows: 1,
                description: "GeoServer default WGS84 Plate Carree GridSet (2x1 root)".into(),
            },
        );
        m.insert(
            "EPSG:900913".to_string(),
            GridSet {
                name: "EPSG:900913".into(),
                srs: "EPSG:3857".into(),
                extent: BoundingBox::new(
                    -MERCATOR_ORIGIN_SHIFT,
                    -MERCATOR_ORIGIN_SHIFT,
                    MERCATOR_ORIGIN_SHIFT,
                    MERCATOR_ORIGIN_SHIFT,
                    "EPSG:3857",
                ),
                tile_width: 256,
                tile_height: 256,
                levels: 22,
                root_cols: 1,
                root_rows: 1,
                description: "Web Mercator / GoogleMapsCompatible (1x1 root)".into(),
            },
        );
        m.insert(
            "WebMercatorQuad".to_string(),
            GridSet {
                name: "WebMercatorQuad".into(),
                srs: "EPSG:3857".into(),
                extent: BoundingBox::new(
                    -MERCATOR_ORIGIN_SHIFT,
                    -MERCATOR_ORIGIN_SHIFT,
                    MERCATOR_ORIGIN_SHIFT,
                    MERCATOR_ORIGIN_SHIFT,
                    "EPSG:3857",
                ),
                tile_width: 256,
                tile_height: 256,
                levels: 22,
                root_cols: 1,
                root_rows: 1,
                description: "OGC TileMatrixSet WebMercatorQuad".into(),
            },
        );
        m.insert(
            "WorldCRS84Quad".to_string(),
            GridSet {
                name: "WorldCRS84Quad".into(),
                srs: "CRS:84".into(),
                extent: BoundingBox::new(-180.0, -90.0, 180.0, 90.0, "CRS:84"),
                tile_width: 256,
                tile_height: 256,
                levels: 20,
                root_cols: 2,
                root_rows: 1,
                description: "OGC TileMatrixSet WorldCRS84Quad".into(),
            },
        );
        Self {
            sets: parking_lot::RwLock::new(m),
        }
    }

    pub fn get(&self, name: &str) -> Option<GridSet> {
        let g = self.sets.read();
        if let Some(s) = g.get(name) {
            return Some(s.clone());
        }
        if name == "EPSG:3857" || name.eq_ignore_ascii_case("GoogleMapsCompatible") {
            return g.get("EPSG:900913").cloned();
        }
        g.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    }

    pub fn list(&self) -> Vec<GridSet> {
        self.sets.read().values().cloned().collect()
    }

    pub fn insert(&self, gs: GridSet) {
        self.sets.write().insert(gs.name.clone(), gs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gridset_bbox_math() {
        let reg = GridSetRegistry::new();
        let g4326 = reg.get("EPSG:4326").unwrap();
        let west = g4326.tile_bbox_top_down(0, 0, 0);
        assert_eq!(west.minx, -180.0);
        assert_eq!(west.maxx, 0.0);
        assert_eq!(west.miny, -90.0);
        assert_eq!(west.maxy, 90.0);

        let g3857 = reg.get("EPSG:900913").unwrap();
        let z0 = g3857.tile_bbox_top_down(0, 0, 0);
        assert!(z0.minx < -20_000_000.0 && z0.maxx > 20_000_000.0);
    }
}
