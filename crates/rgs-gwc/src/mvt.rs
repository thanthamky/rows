//! Pure-Rust Mapbox Vector Tile (MVT 2.1) protobuf encoder.
//! Zero build-time `protoc` dependency; directly readable by MapLibre, OpenLayers, QGIS.

use geo_types::{Geometry, LineString};
use rgs_core::{AttributeValue, BoundingBox, Feature};
use std::collections::HashMap;

const EXTENT: i32 = 4096;

pub fn encode_mvt_tile(layer_name: &str, features: &[Feature], bbox: &BoundingBox) -> Vec<u8> {
    let mut keys: Vec<String> = Vec::new();
    let mut key_idx: HashMap<String, u32> = HashMap::new();
    let mut vals: Vec<AttributeValue> = Vec::new();
    let mut val_idx: HashMap<String, u32> = HashMap::new();

    let mut feat_msgs: Vec<Vec<u8>> = Vec::new();
    let w = bbox.width().max(1e-12);
    let h = bbox.height().max(1e-12);
    let to_tile = |x: f64, y: f64| -> (i32, i32) {
        let tx = (((x - bbox.minx) / w) * EXTENT as f64).round() as i32;
        let ty = (((bbox.maxy - y) / h) * EXTENT as f64).round() as i32;
        (tx, ty)
    };

    for (i, f) in features.iter().enumerate() {
        let Some(geom) = &f.geometry else { continue };
        let (gtype, commands) = encode_geometry(geom, &to_tile);
        if commands.is_empty() {
            continue;
        }
        let mut tags = Vec::new();
        for (k, v) in &f.properties {
            if v.is_null() {
                continue;
            }
            let ki = *key_idx.entry(k.clone()).or_insert_with(|| {
                let id = keys.len() as u32;
                keys.push(k.clone());
                id
            });
            let vkey = format!("{v:?}");
            let vi = *val_idx.entry(vkey).or_insert_with(|| {
                let id = vals.len() as u32;
                vals.push(v.clone());
                id
            });
            tags.push(ki);
            tags.push(vi);
        }

        let mut fbuf = Vec::new();
        write_field_varint(&mut fbuf, 1, (i + 1) as u64); // id
        write_field_packed_u32(&mut fbuf, 2, &tags); // tags
        write_field_varint(&mut fbuf, 3, gtype as u64); // GeomType
        write_field_packed_u32(&mut fbuf, 4, &commands); // geometry
        feat_msgs.push(fbuf);
    }

    // Build Layer message
    let mut lbuf = Vec::new();
    write_field_varint(&mut lbuf, 15, 2); // version = 2
    write_field_bytes(&mut lbuf, 1, layer_name.as_bytes()); // name
    for fm in feat_msgs {
        write_field_bytes(&mut lbuf, 2, &fm); // features
    }
    for k in &keys {
        write_field_bytes(&mut lbuf, 3, k.as_bytes()); // keys
    }
    for v in &vals {
        let mut vbuf = Vec::new();
        match v {
            AttributeValue::String(s) => write_field_bytes(&mut vbuf, 1, s.as_bytes()),
            AttributeValue::Float(f) => {
                vbuf.push((3 << 3) | 1);
                vbuf.extend_from_slice(&f.to_le_bytes());
            }
            AttributeValue::Int(n) => {
                if *n >= 0 {
                    write_field_varint(&mut vbuf, 5, *n as u64);
                } else {
                    write_field_varint(&mut vbuf, 6, zigzag(*n as i64) as u64);
                }
            }
            AttributeValue::Bool(b) => write_field_varint(&mut vbuf, 7, if *b { 1 } else { 0 }),
            other => write_field_bytes(&mut vbuf, 1, other.as_string_lossy().as_bytes()),
        }
        write_field_bytes(&mut lbuf, 4, &vbuf); // values
    }
    write_field_varint(&mut lbuf, 5, EXTENT as u64); // extent

    // Wrap Layer in Tile message (field 3)
    let mut out = Vec::new();
    write_field_bytes(&mut out, 3, &lbuf);
    out
}

fn encode_geometry(geom: &Geometry<f64>, to_tile: &impl Fn(f64, f64) -> (i32, i32)) -> (u32, Vec<u32>) {
    let mut cmds = Vec::new();
    let mut cx = 0i32;
    let mut cy = 0i32;

    match geom {
        Geometry::Point(p) => {
            let (tx, ty) = to_tile(p.x(), p.y());
            cmds.push(cmd_int(1, 1));
            cmds.push(zigzag_i32(tx - cx));
            cmds.push(zigzag_i32(ty - cy));
            (1, cmds)
        }
        Geometry::MultiPoint(mp) => {
            cmds.push(cmd_int(1, mp.0.len() as u32));
            for p in &mp.0 {
                let (tx, ty) = to_tile(p.x(), p.y());
                cmds.push(zigzag_i32(tx - cx));
                cmds.push(zigzag_i32(ty - cy));
                cx = tx;
                cy = ty;
            }
            (1, cmds)
        }
        Geometry::LineString(ls) => {
            encode_line(ls, to_tile, &mut cx, &mut cy, &mut cmds);
            (2, cmds)
        }
        Geometry::MultiLineString(ml) => {
            for ls in &ml.0 {
                encode_line(ls, to_tile, &mut cx, &mut cy, &mut cmds);
            }
            (2, cmds)
        }
        Geometry::Polygon(p) => {
            encode_ring(p.exterior(), to_tile, &mut cx, &mut cy, &mut cmds);
            for h in p.interiors() {
                encode_ring(h, to_tile, &mut cx, &mut cy, &mut cmds);
            }
            (3, cmds)
        }
        Geometry::MultiPolygon(mp) => {
            for p in &mp.0 {
                encode_ring(p.exterior(), to_tile, &mut cx, &mut cy, &mut cmds);
                for h in p.interiors() {
                    encode_ring(h, to_tile, &mut cx, &mut cy, &mut cmds);
                }
            }
            (3, cmds)
        }
        _ => (0, cmds),
    }
}

fn encode_line(
    ls: &LineString<f64>,
    to_tile: &impl Fn(f64, f64) -> (i32, i32),
    cx: &mut i32,
    cy: &mut i32,
    cmds: &mut Vec<u32>,
) {
    if ls.0.len() < 2 {
        return;
    }
    let pts: Vec<(i32, i32)> = ls.0.iter().map(|c| to_tile(c.x, c.y)).collect();
    cmds.push(cmd_int(1, 1));
    cmds.push(zigzag_i32(pts[0].0 - *cx));
    cmds.push(zigzag_i32(pts[0].1 - *cy));
    *cx = pts[0].0;
    *cy = pts[0].1;

    cmds.push(cmd_int(2, (pts.len() - 1) as u32));
    for &(tx, ty) in &pts[1..] {
        cmds.push(zigzag_i32(tx - *cx));
        cmds.push(zigzag_i32(ty - *cy));
        *cx = tx;
        *cy = ty;
    }
}

fn encode_ring(
    ls: &LineString<f64>,
    to_tile: &impl Fn(f64, f64) -> (i32, i32),
    cx: &mut i32,
    cy: &mut i32,
    cmds: &mut Vec<u32>,
) {
    if ls.0.len() < 4 {
        return;
    }
    let pts: Vec<(i32, i32)> = ls.0[..ls.0.len() - 1].iter().map(|c| to_tile(c.x, c.y)).collect();
    cmds.push(cmd_int(1, 1));
    cmds.push(zigzag_i32(pts[0].0 - *cx));
    cmds.push(zigzag_i32(pts[0].1 - *cy));
    *cx = pts[0].0;
    *cy = pts[0].1;

    cmds.push(cmd_int(2, (pts.len() - 1) as u32));
    for &(tx, ty) in &pts[1..] {
        cmds.push(zigzag_i32(tx - *cx));
        cmds.push(zigzag_i32(ty - *cy));
        *cx = tx;
        *cy = ty;
    }
    cmds.push(cmd_int(7, 1)); // ClosePath
}

fn cmd_int(id: u32, count: u32) -> u32 {
    (id & 0x7) | (count << 3)
}

fn zigzag_i32(n: i32) -> u32 {
    ((n << 1) ^ (n >> 31)) as u32
}

fn zigzag(n: i64) -> i64 {
    (n << 1) ^ (n >> 63)
}

fn write_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(((v as u8) & 0x7F) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn write_field_varint(out: &mut Vec<u8>, field: u32, val: u64) {
    write_varint(out, ((field << 3) | 0) as u64);
    write_varint(out, val);
}

fn write_field_bytes(out: &mut Vec<u8>, field: u32, data: &[u8]) {
    write_varint(out, ((field << 3) | 2) as u64);
    write_varint(out, data.len() as u64);
    out.extend_from_slice(data);
}

fn write_field_packed_u32(out: &mut Vec<u8>, field: u32, vals: &[u32]) {
    if vals.is_empty() {
        return;
    }
    let mut tmp = Vec::new();
    for &v in vals {
        write_varint(&mut tmp, v as u64);
    }
    write_field_bytes(out, field, &tmp);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgs_core::wkt_to_geometry;
    use std::collections::BTreeMap;

    #[test]
    fn test_encode_mvt_non_empty() {
        let mut props = BTreeMap::new();
        props.insert("name".into(), AttributeValue::String("Bangkok".into()));
        let f = Feature::new("1", Some(wkt_to_geometry("POINT(100.5 13.75)").unwrap()), props);
        let tile = encode_mvt_tile("cities", &[f], &BoundingBox::new(100.0, 13.0, 101.0, 14.0, "EPSG:4326"));
        assert!(!tile.is_empty());
        assert_eq!(tile[0], 0x1A); // field 3 (Layer), wire type 2 (bytes)
        assert!(tile.windows(7).any(|w| w == b"Bangkok"));
    }
}
