use geo_types::{Coord, Geometry, GeometryCollection, LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon};

/// Decodes OGC WKB or PostGIS EWKB (both LE and BE, 2D/Z/M/ZM, optional SRID).
pub fn decode_wkb(bytes: &[u8]) -> Result<(Geometry<f64>, Option<i32>), String> {
    let mut cur = Cursor { data: bytes, pos: 0 };
    cur.read_geometry()
}

/// Decodes GeoPackage Binary Geometry (GPB header + WKB payload).
pub fn decode_gpkg_geom(bytes: &[u8]) -> Result<(Geometry<f64>, Option<i32>), String> {
    if bytes.len() < 8 || bytes[0] != b'G' || bytes[1] != b'P' {
        // Fallback: try raw WKB
        return decode_wkb(bytes);
    }
    let flags = bytes[3];
    let empty = (flags & 0x10) != 0;
    if empty {
        return Err("Empty GeoPackage geometry".into());
    }
    let env_ind = (flags >> 1) & 0x07;
    let env_len = match env_ind {
        0 => 0usize,
        1 => 32,
        2 | 3 => 48,
        4 => 64,
        _ => return Err(format!("Invalid GPB envelope indicator: {env_ind}")),
    };
    let le = (flags & 0x01) != 0;
    let srs_id = if le {
        i32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]])
    } else {
        i32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]])
    };
    let wkb_start = 8 + env_len;
    if wkb_start >= bytes.len() {
        return Err("Truncated GPB geometry".into());
    }
    let (geom, _) = decode_wkb(&bytes[wkb_start..])?;
    Ok((geom, Some(srs_id)))
}

/// Encodes a `geo_types::Geometry<f64>` as PostGIS-compatible little-endian EWKB with SRID.
pub fn encode_ewkb(geom: &Geometry<f64>, srid: i32) -> Vec<u8> {
    let mut out = Vec::new();
    write_geom(geom, Some(srid), &mut out);
    out
}

/// Encodes standard little-endian WKB (no SRID).
pub fn encode_wkb(geom: &Geometry<f64>) -> Vec<u8> {
    let mut out = Vec::new();
    write_geom(geom, None, &mut out);
    out
}

fn write_geom(geom: &Geometry<f64>, srid: Option<i32>, out: &mut Vec<u8>) {
    let srid_flag = if srid.is_some() { 0x2000_0000u32 } else { 0 };
    let write_hdr = |buf: &mut Vec<u8>, gtype: u32| {
        buf.push(1u8); // LE
        buf.extend_from_slice(&(gtype | srid_flag).to_le_bytes());
        if let Some(s) = srid {
            buf.extend_from_slice(&s.to_le_bytes());
        }
    };
    match geom {
        Geometry::Point(p) => {
            write_hdr(out, 1);
            out.extend_from_slice(&p.x().to_le_bytes());
            out.extend_from_slice(&p.y().to_le_bytes());
        }
        Geometry::LineString(ls) => {
            write_hdr(out, 2);
            write_ring(ls, out);
        }
        Geometry::Line(l) => {
            write_hdr(out, 2);
            out.extend_from_slice(&2u32.to_le_bytes());
            out.extend_from_slice(&l.start.x.to_le_bytes());
            out.extend_from_slice(&l.start.y.to_le_bytes());
            out.extend_from_slice(&l.end.x.to_le_bytes());
            out.extend_from_slice(&l.end.y.to_le_bytes());
        }
        Geometry::Polygon(p) => {
            write_hdr(out, 3);
            let nrings = 1 + p.interiors().len() as u32;
            out.extend_from_slice(&nrings.to_le_bytes());
            write_ring(p.exterior(), out);
            for r in p.interiors() {
                write_ring(r, out);
            }
        }
        Geometry::MultiPoint(mp) => {
            write_hdr(out, 4);
            out.extend_from_slice(&(mp.0.len() as u32).to_le_bytes());
            for p in &mp.0 {
                write_geom(&Geometry::Point(*p), None, out);
            }
        }
        Geometry::MultiLineString(ml) => {
            write_hdr(out, 5);
            out.extend_from_slice(&(ml.0.len() as u32).to_le_bytes());
            for ls in &ml.0 {
                write_geom(&Geometry::LineString(ls.clone()), None, out);
            }
        }
        Geometry::MultiPolygon(mp) => {
            write_hdr(out, 6);
            out.extend_from_slice(&(mp.0.len() as u32).to_le_bytes());
            for p in &mp.0 {
                write_geom(&Geometry::Polygon(p.clone()), None, out);
            }
        }
        Geometry::GeometryCollection(gc) => {
            write_hdr(out, 7);
            out.extend_from_slice(&(gc.0.len() as u32).to_le_bytes());
            for g in &gc.0 {
                write_geom(g, None, out);
            }
        }
        Geometry::Rect(r) => write_geom(&Geometry::Polygon(r.to_polygon()), srid, out),
        Geometry::Triangle(t) => write_geom(&Geometry::Polygon(t.to_polygon()), srid, out),
    }
}

fn write_ring(ls: &LineString<f64>, out: &mut Vec<u8>) {
    out.extend_from_slice(&(ls.0.len() as u32).to_le_bytes());
    for c in &ls.0 {
        out.extend_from_slice(&c.x.to_le_bytes());
        out.extend_from_slice(&c.y.to_le_bytes());
    }
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn read_u8(&mut self) -> Result<u8, String> {
        let b = *self.data.get(self.pos).ok_or("Unexpected EOF in WKB")?;
        self.pos += 1;
        Ok(b)
    }

    fn read_u32(&mut self, le: bool) -> Result<u32, String> {
        let slice = self.data.get(self.pos..self.pos + 4).ok_or("Unexpected EOF in WKB u32")?;
        self.pos += 4;
        let arr: [u8; 4] = slice.try_into().unwrap();
        Ok(if le { u32::from_le_bytes(arr) } else { u32::from_be_bytes(arr) })
    }

    fn read_f64(&mut self, le: bool) -> Result<f64, String> {
        let slice = self.data.get(self.pos..self.pos + 8).ok_or("Unexpected EOF in WKB f64")?;
        self.pos += 8;
        let arr: [u8; 8] = slice.try_into().unwrap();
        Ok(if le { f64::from_le_bytes(arr) } else { f64::from_be_bytes(arr) })
    }

    fn read_coord(&mut self, le: bool, dims: usize) -> Result<Coord<f64>, String> {
        let x = self.read_f64(le)?;
        let y = self.read_f64(le)?;
        for _ in 2..dims {
            let _ = self.read_f64(le)?;
        }
        Ok(Coord { x, y })
    }

    fn read_ring(&mut self, le: bool, dims: usize) -> Result<LineString<f64>, String> {
        let count = self.read_u32(le)? as usize;
        if count > 10_000_000 {
            return Err("Absurd WKB ring length".into());
        }
        let mut coords = Vec::with_capacity(count);
        for _ in 0..count {
            coords.push(self.read_coord(le, dims)?);
        }
        Ok(LineString(coords))
    }

    fn read_geometry(&mut self) -> Result<(Geometry<f64>, Option<i32>), String> {
        let byte_order = self.read_u8()?;
        let le = byte_order == 1;
        let raw_type = self.read_u32(le)?;

        let has_srid = (raw_type & 0x2000_0000) != 0;
        let ewkb_z = (raw_type & 0x8000_0000) != 0;
        let ewkb_m = (raw_type & 0x4000_0000) != 0;

        let srid = if has_srid {
            Some(self.read_u32(le)? as i32)
        } else {
            None
        };

        let base_iso = raw_type & 0x0FFF_FFFF;
        let gtype = base_iso % 1000;
        let iso_dim = base_iso / 1000;
        let dims = 2
            + if ewkb_z || iso_dim == 1 || iso_dim == 3 { 1 } else { 0 }
            + if ewkb_m || iso_dim == 2 || iso_dim == 3 { 1 } else { 0 };

        let geom = match gtype {
            1 => {
                let c = self.read_coord(le, dims)?;
                Geometry::Point(Point(c))
            }
            2 => Geometry::LineString(self.read_ring(le, dims)?),
            3 => {
                let nrings = self.read_u32(le)? as usize;
                if nrings == 0 {
                    Geometry::Polygon(Polygon::new(LineString(vec![]), vec![]))
                } else {
                    let ext = self.read_ring(le, dims)?;
                    let mut ints = Vec::with_capacity(nrings.saturating_sub(1));
                    for _ in 1..nrings {
                        ints.push(self.read_ring(le, dims)?);
                    }
                    Geometry::Polygon(Polygon::new(ext, ints))
                }
            }
            4 => {
                let n = self.read_u32(le)? as usize;
                let mut pts = Vec::with_capacity(n);
                for _ in 0..n {
                    if let (Geometry::Point(p), _) = self.read_geometry()? {
                        pts.push(p);
                    }
                }
                Geometry::MultiPoint(MultiPoint(pts))
            }
            5 => {
                let n = self.read_u32(le)? as usize;
                let mut ls = Vec::with_capacity(n);
                for _ in 0..n {
                    if let (Geometry::LineString(l), _) = self.read_geometry()? {
                        ls.push(l);
                    }
                }
                Geometry::MultiLineString(MultiLineString(ls))
            }
            6 => {
                let n = self.read_u32(le)? as usize;
                let mut polys = Vec::with_capacity(n);
                for _ in 0..n {
                    if let (Geometry::Polygon(p), _) = self.read_geometry()? {
                        polys.push(p);
                    }
                }
                Geometry::MultiPolygon(MultiPolygon(polys))
            }
            7 => {
                let n = self.read_u32(le)? as usize;
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    let (g, _) = self.read_geometry()?;
                    items.push(g);
                }
                Geometry::GeometryCollection(GeometryCollection(items))
            }
            other => return Err(format!("Unsupported WKB geometry type: {other}")),
        };
        Ok((geom, srid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgs_core::wkt_to_geometry;

    #[test]
    fn test_ewkb_roundtrip() {
        let g = wkt_to_geometry("MULTIPOLYGON(((0 0, 10 0, 10 10, 0 10, 0 0),(2 2, 4 2, 4 4, 2 4, 2 2)))").unwrap();
        let bytes = encode_ewkb(&g, 4326);
        let (decoded, srid) = decode_wkb(&bytes).unwrap();
        assert_eq!(srid, Some(4326));
        assert_eq!(decoded, g);
    }
}
