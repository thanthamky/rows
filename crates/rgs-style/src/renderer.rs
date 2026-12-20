use crate::sld::*;
use crate::{StyleError, StyleResult};
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};
use geo::Centroid;
use geo_types::{Coord, Geometry, LineString, Polygon};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ColorType, DynamicImage, ImageEncoder, ImageFormat, RgbaImage};
use once_cell::sync::Lazy;
use rgs_core::xml_util::xml_escape;
use rgs_core::{evaluate_filter, BoundingBox, CoordTransform, Feature, RasterData};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, StrokeDash, Transform,
};

static SYSTEM_FONT_BYTES: Lazy<Option<Vec<u8>>> = Lazy::new(|| {
    let candidates = [
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    ];
    for p in candidates {
        if let Ok(bytes) = std::fs::read(p) {
            return Some(bytes);
        }
    }
    None
});

static SYSTEM_FONT: Lazy<Option<FontRef<'static>>> = Lazy::new(|| {
    SYSTEM_FONT_BYTES
        .as_deref()
        .and_then(|b| FontRef::try_from_slice(b).ok())
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputImageFormat {
    Png,
    Jpeg,
    Gif,
}

impl OutputImageFormat {
    pub fn from_mime(mime: &str) -> Option<Self> {
        let m = mime.to_lowercase();
        if m.contains("png") {
            Some(OutputImageFormat::Png)
        } else if m.contains("jpeg") || m.contains("jpg") {
            Some(OutputImageFormat::Jpeg)
        } else if m.contains("gif") {
            Some(OutputImageFormat::Gif)
        } else {
            None
        }
    }

    pub fn mime(&self) -> &'static str {
        match self {
            OutputImageFormat::Png => "image/png",
            OutputImageFormat::Jpeg => "image/jpeg",
            OutputImageFormat::Gif => "image/gif",
        }
    }
}

pub struct MapCanvas {
    pub width: u32,
    pub height: u32,
    pub bbox: BoundingBox,
    pub pixmap: Pixmap,
    occupied_labels: Vec<(f32, f32, f32, f32)>,
}

impl MapCanvas {
    pub fn new(width: u32, height: u32, bbox: BoundingBox, bg: Option<Rgba>) -> StyleResult<Self> {
        let w = width.clamp(1, 4096);
        let h = height.clamp(1, 4096);
        let mut pixmap = Pixmap::new(w, h)
            .ok_or_else(|| StyleError::Render("Failed to allocate pixmap".into()))?;
        if let Some(c) = bg {
            pixmap.fill(Color::from_rgba8(c.r, c.g, c.b, c.a));
        }
        Ok(Self {
            width: w,
            height: h,
            bbox,
            pixmap,
            occupied_labels: Vec::new(),
        })
    }

    pub fn scale_denominator(&self) -> f64 {
        // OGC standard pixel size = 0.28 mm = 0.00028 m
        let is_deg = self.bbox.crs == "EPSG:4326" || self.bbox.crs == "CRS:84" || self.bbox.crs == "EPSG:4269";
        let span_m = if is_deg {
            self.bbox.width() * 111_319.49079327358
        } else {
            self.bbox.width()
        };
        (span_m / self.width.max(1) as f64) / 0.00028
    }

    fn world_to_px(&self, x: f64, y: f64) -> (f32, f32) {
        let px = ((x - self.bbox.minx) / self.bbox.width().max(1e-15)) * self.width as f64;
        let py = ((self.bbox.maxy - y) / self.bbox.height().max(1e-15)) * self.height as f64;
        (px as f32, py as f32)
    }

    pub fn render_raster(&mut self, raster: &RasterData, style: &StyleDef, styles_dir: Option<&Path>) {
        self.render_raster_reprojected(raster, style, styles_dir, None);
    }

    /// Single-pass raster renderer: optionally applies a pre-compiled zero-alloc `CoordTransform`
    /// from canvas CRS (`self.bbox.crs`) to `raster.crs`, eliminating intermediate raster allocations.
    pub fn render_raster_reprojected(
        &mut self,
        raster: &RasterData,
        style: &StyleDef,
        styles_dir: Option<&Path>,
        dst_to_src: Option<&CoordTransform>,
    ) {
        let _ = styles_dir;
        let rsym = style
            .rules
            .iter()
            .flat_map(|r| r.symbolizers.iter())
            .find_map(|s| match s {
                Symbolizer::Raster(rs) => Some(rs.clone()),
                _ => None,
            })
            .unwrap_or(RasterSymbolizer {
                opacity: 1.0,
                colormap_type: ColorMapType::Ramp,
                colormap: Vec::new(),
            });

        let dst_data = self.pixmap.data_mut();
        let w = self.width as usize;
        let h = self.height as usize;
        let bb_w = self.bbox.width();
        let bb_h = self.bbox.height();
        let bb_minx = self.bbox.minx;
        let bb_maxy = self.bbox.maxy;
        let dx = bb_w / w.max(1) as f64;
        let dy = bb_h / h.max(1) as f64;
        let is_rgb = raster.bands.len() >= 3 && rsym.colormap.is_empty();
        let bmax0 = raster.bands.first().map(|b| b.max).unwrap_or(255.0);
        let bmax1 = raster.bands.get(1).map(|b| b.max).unwrap_or(255.0);
        let bmax2 = raster.bands.get(2).map(|b| b.max).unwrap_or(255.0);
        let rmin = raster.bbox.minx;
        let rmax = raster.bbox.maxx;
        let rminy = raster.bbox.miny;
        let rmaxy = raster.bbox.maxy;
        let rw = raster.width;
        let rh = raster.height;
        if rw == 0 || rh == 0 || raster.bands.is_empty() {
            return;
        }
        let r_inv_w = rw as f64 / raster.bbox.width().max(1e-15);
        let r_inv_h = rh as f64 / raster.bbox.height().max(1e-15);
        let band0 = &raster.bands[0];
        let band1 = raster.bands.get(1);
        let band2 = raster.bands.get(2);
        let band3 = raster.bands.get(3);
        let b0_span = (band0.max - band0.min).max(1e-9);
        let b0_min = band0.min;
        let has_cmap = !rsym.colormap.is_empty();
        let opacity = rsym.opacity;
        let op_f64 = opacity as f64;
        let alpha_u8 = (255.0 * opacity).clamp(0.0, 255.0) as u8;

        // Precompute a 17×17 bilinear reprojection grid (289 proj4rs calls instead of 262,144 for 512×512).
        // Sub-0.01 px accurate for smooth conformal projections over map/tile extents.
        const G: usize = 16;
        let grid: Option<Vec<(f64, f64)>> = dst_to_src.and_then(|tf| {
            let mut nodes = Vec::with_capacity((G + 1) * (G + 1));
            for gy in 0..=G {
                let ty = gy as f64 / G as f64;
                let wy = bb_maxy - ty * bb_h;
                for gx in 0..=G {
                    let tx = gx as f64 / G as f64;
                    let wx = bb_minx + tx * bb_w;
                    let p = tf.apply(wx, wy)?;
                    nodes.push(p);
                }
            }
            Some(nodes)
        });
        let g_stride = G + 1;
        let inv_w_f = if w > 0 { G as f64 / w as f64 } else { 0.0 };
        let inv_h_f = if h > 0 { G as f64 / h as f64 } else { 0.0 };

        for row in 0..h {
            let wy = bb_maxy - (row as f64 + 0.5) * dy;
            if dst_to_src.is_none() && (wy < rminy || wy > rmaxy) {
                continue;
            }
            let row_off = row * w;
            let (gy_i, fy) = if grid.is_some() {
                let gy_f = ((row as f64 + 0.5) * inv_h_f).clamp(0.0, G as f64 - 1e-9);
                let gi = gy_f as usize;
                (gi, gy_f - gi as f64)
            } else {
                (0, 0.0)
            };
            for col in 0..w {
                let (sx, sy) = if let Some(ref g) = grid {
                    let gx_f = ((col as f64 + 0.5) * inv_w_f).clamp(0.0, G as f64 - 1e-9);
                    let gi = gx_f as usize;
                    let fx = gx_f - gi as f64;
                    let i00 = gy_i * g_stride + gi;
                    let (x00, y00) = g[i00];
                    let (x10, y10) = g[i00 + 1];
                    let (x01, y01) = g[i00 + g_stride];
                    let (x11, y11) = g[i00 + g_stride + 1];
                    let sx = (1.0 - fy) * ((1.0 - fx) * x00 + fx * x10) + fy * ((1.0 - fx) * x01 + fx * x11);
                    let sy = (1.0 - fy) * ((1.0 - fx) * y00 + fx * y10) + fy * ((1.0 - fx) * y01 + fx * y11);
                    (sx, sy)
                } else {
                    let wx = bb_minx + (col as f64 + 0.5) * dx;
                    match dst_to_src {
                        Some(tf) => {
                            let Some(p) = tf.apply(wx, wy) else { continue };
                            p
                        }
                        None => (wx, wy),
                    }
                };
                if sx < rmin || sx > rmax || sy < rminy || sy > rmaxy {
                    continue;
                }
                let rc = ((sx - rmin) * r_inv_w) as isize;
                let rr = ((rmaxy - sy) * r_inv_h) as isize;
                if rc < 0 || rr < 0 || rc >= rw as isize || rr >= rh as isize {
                    continue;
                }
                let r_idx = (rr as usize) * rw + (rc as usize);
                // Zero-allocation direct band read!
                let rgba = if is_rgb {
                    let v0 = band0.data[r_idx];
                    if band0.is_nodata(v0) { continue; }
                    let b1 = band1.unwrap();
                    let v1 = b1.data[r_idx];
                    if b1.is_nodata(v1) { continue; }
                    let b2 = band2.unwrap();
                    let v2 = b2.data[r_idx];
                    if b2.is_nodata(v2) { continue; }
                    let a_val = match band3 {
                        Some(b3) => {
                            let va = b3.data[r_idx];
                            if b3.is_nodata(va) { 255.0 } else { va }
                        }
                        None => 255.0,
                    };
                    let norm = |v: f64, bmax: f64| -> u8 {
                        if bmax > 255.0 {
                            ((v / bmax) * 255.0).clamp(0.0, 255.0) as u8
                        } else {
                            v.clamp(0.0, 255.0) as u8
                        }
                    };
                    Rgba::new(
                        norm(v0, bmax0),
                        norm(v1, bmax1),
                        norm(v2, bmax2),
                        (a_val.clamp(0.0, 255.0) * op_f64) as u8,
                    )
                } else {
                    let val = band0.data[r_idx];
                    if band0.is_nodata(val) {
                        continue;
                    }
                    if has_cmap {
                        eval_colormap(val, &rsym.colormap, rsym.colormap_type).with_opacity(opacity)
                    } else {
                        let t = (((val - b0_min) / b0_span).clamp(0.0, 1.0) * 255.0) as u8;
                        Rgba::new(t, t, t, alpha_u8)
                    }
                };
                if rgba.a == 0 {
                    continue;
                }
                blend_pixel_premul(dst_data, (row_off + col) * 4, rgba);
            }
        }
    }

    pub fn render_features(&mut self, features: &[Feature], style: &StyleDef, styles_dir: Option<&Path>) {
        self.render_feature_refs(features.iter(), style, styles_dir);
    }

    pub fn render_features_arc(&mut self, features: &[Arc<Feature>], style: &StyleDef, styles_dir: Option<&Path>) {
        self.render_feature_refs(features.iter().map(|f| f.as_ref()), style, styles_dir);
    }

    fn render_feature_refs<'a, I>(&mut self, features: I, style: &StyleDef, styles_dir: Option<&Path>)
    where
        I: Iterator<Item = &'a Feature> + Clone,
    {
        let scale = self.scale_denominator();
        let active_rules: Vec<&RuleDef> = style
            .rules
            .iter()
            .filter(|r| {
                r.min_scale.map(|min| scale >= min).unwrap_or(true)
                    && r.max_scale.map(|max| scale < max).unwrap_or(true)
            })
            .collect();

        // Pass 1: polygons, lines, points
        for feat in features.clone() {
            let Some(geom) = &feat.geometry else { continue };
            let mut matched_any = false;
            for rule in active_rules.iter().filter(|r| !r.is_else) {
                let ok = rule
                    .filter
                    .as_ref()
                    .map(|f| evaluate_filter(f, feat))
                    .unwrap_or(true);
                if !ok {
                    continue;
                }
                matched_any = true;
                for sym in &rule.symbolizers {
                    self.draw_geom_symbolizer(geom, sym, styles_dir);
                }
            }
            if !matched_any {
                for rule in active_rules.iter().filter(|r| r.is_else) {
                    for sym in &rule.symbolizers {
                        self.draw_geom_symbolizer(geom, sym, styles_dir);
                    }
                }
            }
        }

        // Pass 2: labels drawn cleanly on top with collision avoidance
        for feat in features {
            let Some(geom) = &feat.geometry else { continue };
            for rule in active_rules.iter().filter(|r| !r.is_else) {
                let ok = rule
                    .filter
                    .as_ref()
                    .map(|f| evaluate_filter(f, feat))
                    .unwrap_or(true);
                if !ok {
                    continue;
                }
                for sym in &rule.symbolizers {
                    if let Symbolizer::Text(ts) = sym {
                        let text = ts
                            .label_property
                            .as_deref()
                            .and_then(|p| feat.get_property(p).map(|v| v.as_string_lossy()))
                            .or_else(|| ts.label_literal.clone())
                            .unwrap_or_default();
                        if !text.trim().is_empty() {
                            if let Some(c) = label_anchor(geom) {
                                let (px, py) = self.world_to_px(c.x, c.y);
                                self.draw_text(
                                    &text,
                                    px + ts.displacement_x,
                                    py - ts.displacement_y,
                                    ts,
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    fn draw_geom_symbolizer(&mut self, geom: &Geometry<f64>, sym: &Symbolizer, styles_dir: Option<&Path>) {
        match sym {
            Symbolizer::Polygon(ps) => match geom {
                Geometry::Polygon(p) => self.draw_polygon(p, ps),
                Geometry::MultiPolygon(mp) => {
                    for p in &mp.0 {
                        self.draw_polygon(p, ps);
                    }
                }
                Geometry::Rect(r) => self.draw_polygon(&r.to_polygon(), ps),
                Geometry::LineString(ls) => self.draw_linestring(ls, &ps.stroke.clone().unwrap_or_default()),
                Geometry::MultiLineString(ml) => {
                    let s = ps.stroke.clone().unwrap_or_default();
                    for l in &ml.0 {
                        self.draw_linestring(l, &s);
                    }
                }
                _ => {}
            },
            Symbolizer::Line(lsym) => match geom {
                Geometry::LineString(ls) => self.draw_linestring(ls, &lsym.stroke),
                Geometry::MultiLineString(ml) => {
                    for ls in &ml.0 {
                        self.draw_linestring(ls, &lsym.stroke);
                    }
                }
                Geometry::Line(l) => self.draw_linestring(&LineString(vec![l.start, l.end]), &lsym.stroke),
                Geometry::Polygon(p) => self.draw_linestring(p.exterior(), &lsym.stroke),
                Geometry::MultiPolygon(mp) => {
                    for p in &mp.0 {
                        self.draw_linestring(p.exterior(), &lsym.stroke);
                    }
                }
                _ => {}
            },
            Symbolizer::Point(ps) => match geom {
                Geometry::Point(p) => {
                    let (px, py) = self.world_to_px(p.x(), p.y());
                    self.draw_graphic(px, py, &ps.graphic, styles_dir);
                }
                Geometry::MultiPoint(mp) => {
                    for p in &mp.0 {
                        let (px, py) = self.world_to_px(p.x(), p.y());
                        self.draw_graphic(px, py, &ps.graphic, styles_dir);
                    }
                }
                other => {
                    if let Some(c) = other.centroid() {
                        let (px, py) = self.world_to_px(c.x(), c.y());
                        self.draw_graphic(px, py, &ps.graphic, styles_dir);
                    }
                }
            },
            Symbolizer::Text(_) | Symbolizer::Raster(_) => {}
        }
    }

    fn draw_polygon(&mut self, poly: &Polygon<f64>, ps: &PolygonSymbolizer) {
        let mut pb = PathBuilder::new();
        add_ring(&mut pb, poly.exterior(), self);
        for hole in poly.interiors() {
            add_ring(&mut pb, hole, self);
        }
        let Some(path) = pb.finish() else { return };

        if let Some(fill) = &ps.fill {
            let c = fill.color.with_opacity(fill.opacity);
            let mut paint = Paint::default();
            paint.set_color_rgba8(c.r, c.g, c.b, c.a);
            paint.anti_alias = true;
            self.pixmap.fill_path(&path, &paint, FillRule::EvenOdd, Transform::identity(), None);
        }
        if let Some(stroke) = &ps.stroke {
            self.stroke_path(&path, stroke);
        }
    }

    fn draw_linestring(&mut self, ls: &LineString<f64>, stroke: &StrokeDef) {
        if ls.0.len() < 2 {
            return;
        }
        let mut pb = PathBuilder::new();
        let (x0, y0) = self.world_to_px(ls.0[0].x, ls.0[0].y);
        pb.move_to(x0, y0);
        for c in &ls.0[1..] {
            let (x, y) = self.world_to_px(c.x, c.y);
            pb.line_to(x, y);
        }
        if let Some(path) = pb.finish() {
            self.stroke_path(&path, stroke);
        }
    }

    fn stroke_path(&mut self, path: &tiny_skia::Path, stroke_def: &StrokeDef) {
        let c = stroke_def.color.with_opacity(stroke_def.opacity);
        let mut paint = Paint::default();
        paint.set_color_rgba8(c.r, c.g, c.b, c.a);
        paint.anti_alias = true;
        let mut stroke = Stroke {
            width: stroke_def.width.max(0.25),
            line_cap: match stroke_def.linecap.as_str() {
                "butt" => LineCap::Butt,
                "square" => LineCap::Square,
                _ => LineCap::Round,
            },
            line_join: match stroke_def.linejoin.as_str() {
                "miter" => LineJoin::Miter,
                "bevel" => LineJoin::Bevel,
                _ => LineJoin::Round,
            },
            dash: if !stroke_def.dasharray.is_empty() {
                StrokeDash::new(stroke_def.dasharray.clone(), 0.0)
            } else {
                None
            },
            ..Stroke::default()
        };
        stroke.width = stroke_def.width.max(0.25);
        self.pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), None);
    }

    fn draw_graphic(&mut self, cx: f32, cy: f32, g: &GraphicDef, styles_dir: Option<&Path>) {
        // Attempt ExternalGraphic SVG/PNG rendering first
        if let (Some(href), Some(sdir)) = (&g.external_href, styles_dir) {
            if !href.contains("..") && !href.starts_with("http") {
                let asset = sdir.join(href);
                if asset.exists() {
                    if asset.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("svg")).unwrap_or(false) {
                        if let Ok(svg_bytes) = std::fs::read(&asset) {
                            let opts = resvg::usvg::Options::default();
                            if let Ok(tree) = resvg::usvg::Tree::from_data(&svg_bytes, &opts) {
                                let sz = g.size.max(8.0);
                                let tsize = tree.size();
                                let sx = sz / tsize.width().max(1.0);
                                let sy = sz / tsize.height().max(1.0);
                                let tf = Transform::from_translate(cx - sz / 2.0, cy - sz / 2.0)
                                    .pre_scale(sx, sy);
                                let mut mut_pm = self.pixmap.as_mut();
                                resvg::render(&tree, tf, &mut mut_pm);
                                return;
                            }
                        }
                    }
                }
            }
        }

        let r = (g.size / 2.0).max(2.0);
        let path = match g.mark {
            MarkKind::Circle => {
                let mut pb = PathBuilder::new();
                pb.push_circle(cx, cy, r);
                pb.finish()
            }
            MarkKind::Square => {
                let mut pb = PathBuilder::new();
                pb.move_to(cx - r, cy - r);
                pb.line_to(cx + r, cy - r);
                pb.line_to(cx + r, cy + r);
                pb.line_to(cx - r, cy + r);
                pb.close();
                pb.finish()
            }
            MarkKind::Triangle => {
                let mut pb = PathBuilder::new();
                pb.move_to(cx, cy - r);
                pb.line_to(cx + r, cy + r);
                pb.line_to(cx - r, cy + r);
                pb.close();
                pb.finish()
            }
            MarkKind::Star => {
                let mut pb = PathBuilder::new();
                for i in 0..10 {
                    let ang = std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::PI / 5.0;
                    let rad = if i % 2 == 0 { r } else { r * 0.45 };
                    let x = cx + rad * ang.cos();
                    let y = cy - rad * ang.sin();
                    if i == 0 { pb.move_to(x, y); } else { pb.line_to(x, y); }
                }
                pb.close();
                pb.finish()
            }
            MarkKind::Cross => {
                let mut pb = PathBuilder::new();
                pb.move_to(cx - r, cy);
                pb.line_to(cx + r, cy);
                pb.move_to(cx, cy - r);
                pb.line_to(cx, cy + r);
                pb.finish()
            }
            _ => {
                let mut pb = PathBuilder::new();
                pb.move_to(cx - r, cy - r);
                pb.line_to(cx + r, cy + r);
                pb.move_to(cx + r, cy - r);
                pb.line_to(cx - r, cy + r);
                pb.finish()
            }
        };
        let Some(path) = path else { return };
        let tf = if g.rotation.abs() > 0.01 {
            Transform::from_rotate_at(g.rotation, cx, cy)
        } else {
            Transform::identity()
        };
        if let Some(fill) = &g.fill {
            let c = fill.color.with_opacity(fill.opacity);
            let mut paint = Paint::default();
            paint.set_color_rgba8(c.r, c.g, c.b, c.a);
            paint.anti_alias = true;
            self.pixmap.fill_path(&path, &paint, FillRule::Winding, tf, None);
        }
        if let Some(stroke) = &g.stroke {
            let c = stroke.color.with_opacity(stroke.opacity);
            let mut paint = Paint::default();
            paint.set_color_rgba8(c.r, c.g, c.b, c.a);
            paint.anti_alias = true;
            let st = Stroke {
                width: stroke.width.max(0.5),
                ..Stroke::default()
            };
            self.pixmap.stroke_path(&path, &paint, &st, tf, None);
        }
    }

    fn draw_text(&mut self, text: &str, cx: f32, cy: f32, ts: &TextSymbolizer) {
        let Some(font) = SYSTEM_FONT.as_ref() else { return };
        let scale = PxScale::from(ts.font_size.clamp(7.0, 48.0));
        let scaled = font.as_scaled(scale);

        let mut total_w = 0.0f32;
        for ch in text.chars() {
            total_w += scaled.h_advance(scaled.glyph_id(ch));
        }
        let h = scaled.height();
        let x0 = cx - total_w / 2.0;
        let y0 = cy - h / 2.0;

        // Collision check
        let pad = 3.0;
        let rect = (x0 - pad, y0 - pad, x0 + total_w + pad, y0 + h + pad);
        if self.occupied_labels.iter().any(|o| {
            rect.0 < o.2 && rect.2 > o.0 && rect.1 < o.3 && rect.3 > o.1
        }) {
            return;
        }
        self.occupied_labels.push(rect);

        let baseline = y0 + scaled.ascent();
        // Rasterize glyph run ONCE into a tight local mask, then stamp halo + fill!
        let hr = if ts.halo_radius > 0.1 { ts.halo_radius.ceil().min(4.0) as i32 } else { 0 };
        let bx0 = (x0.floor() as i32) - hr - 2;
        let by0 = (y0.floor() as i32) - hr - 2;
        let bw = (total_w.ceil() as i32) + hr * 2 + 6;
        let bh = (h.ceil() as i32) + hr * 2 + 6;
        if bw <= 0 || bh <= 0 {
            return;
        }
        let bwu = bw as usize;
        let bhu = bh as usize;
        let mut mask = vec![0u8; bwu * bhu];
        let mut pen_x = x0;
        for ch in text.chars() {
            let gid = scaled.glyph_id(ch);
            let glyph = gid.with_scale_and_position(scale, ab_glyph::point(pen_x, baseline));
            pen_x += scaled.h_advance(gid);
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, cov| {
                    if cov <= 0.02 { return; }
                    let lx = bounds.min.x as i32 + gx as i32 - bx0;
                    let ly = bounds.min.y as i32 + gy as i32 - by0;
                    if lx >= 0 && lx < bw && ly >= 0 && ly < bh {
                        let a = (cov * 255.0).round() as u8;
                        let cell = &mut mask[(ly as usize) * bwu + (lx as usize)];
                        if a > *cell { *cell = a; }
                    }
                });
            }
        }

        let pw = self.pixmap.width() as i32;
        let ph = self.pixmap.height() as i32;
        let buf = self.pixmap.data_mut();
        if hr > 0 {
            let hc = ts.halo_color.with_opacity(ts.halo_opacity);
            let hr2 = hr * hr + 1;
            let mut halo = vec![0u8; bwu * bhu];
            for ly in 0..bh {
                for lx in 0..bw {
                    let a = mask[(ly as usize) * bwu + (lx as usize)];
                    if a == 0 { continue; }
                    for dy in -hr..=hr {
                        let ty = ly + dy;
                        if ty < 0 || ty >= bh { continue; }
                        for dx in -hr..=hr {
                            if dx * dx + dy * dy > hr2 { continue; }
                            let tx = lx + dx;
                            if tx >= 0 && tx < bw {
                                let dst = &mut halo[(ty as usize) * bwu + (tx as usize)];
                                if a > *dst { *dst = a; }
                            }
                        }
                    }
                }
            }
            for ly in 0..bh {
                let py = by0 + ly;
                if py < 0 || py >= ph { continue; }
                for lx in 0..bw {
                    let cov = halo[(ly as usize) * bwu + (lx as usize)];
                    if cov == 0 { continue; }
                    let px = bx0 + lx;
                    if px >= 0 && px < pw {
                        let a = ((hc.a as u32 * cov as u32 + 127) / 255) as u8;
                        blend_pixel_premul(buf, ((py as usize) * (pw as usize) + (px as usize)) * 4, Rgba::new(hc.r, hc.g, hc.b, a));
                    }
                }
            }
        }
        let tc = ts.fill_color.with_opacity(ts.fill_opacity);
        for ly in 0..bh {
            let py = by0 + ly;
            if py < 0 || py >= ph { continue; }
            for lx in 0..bw {
                let cov = mask[(ly as usize) * bwu + (lx as usize)];
                if cov == 0 { continue; }
                let px = bx0 + lx;
                if px >= 0 && px < pw {
                    let a = ((tc.a as u32 * cov as u32 + 127) / 255) as u8;
                    blend_pixel_premul(buf, ((py as usize) * (pw as usize) + (px as usize)) * 4, Rgba::new(tc.r, tc.g, tc.b, a));
                }
            }
        }
    }

    pub fn encode(&self, format: OutputImageFormat) -> StyleResult<Vec<u8>> {
        encode_image(&self.pixmap, format)
    }
}

fn add_ring(pb: &mut PathBuilder, ring: &LineString<f64>, canvas: &MapCanvas) {
    if ring.0.len() < 3 {
        return;
    }
    let (x0, y0) = canvas.world_to_px(ring.0[0].x, ring.0[0].y);
    pb.move_to(x0, y0);
    let mut lx = x0;
    let mut ly = y0;
    let mut emitted = 1usize;
    for c in &ring.0[1..] {
        let (x, y) = canvas.world_to_px(c.x, c.y);
        let dx = x - lx;
        let dy = y - ly;
        if dx * dx + dy * dy >= 0.25 {
            pb.line_to(x, y);
            lx = x;
            ly = y;
            emitted += 1;
        }
    }
    if emitted >= 3 {
        pb.close();
    }
}

fn label_anchor(geom: &Geometry<f64>) -> Option<Coord<f64>> {
    match geom {
        Geometry::Point(p) => Some(p.0),
        Geometry::LineString(ls) => ls.0.get(ls.0.len() / 2).copied(),
        Geometry::MultiLineString(ml) => ml.0.first().and_then(|ls| ls.0.get(ls.0.len() / 2).copied()),
        other => other.centroid().map(|p| p.0),
    }
}

fn rasterize_text_run(
    pixmap: &mut Pixmap,
    font: &FontRef<'_>,
    scale: PxScale,
    text: &str,
    mut x: f32,
    baseline_y: f32,
    color: Rgba,
) {
    let scaled = font.as_scaled(scale);
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    let buf = pixmap.data_mut();
    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        let glyph = gid.with_scale_and_position(scale, ab_glyph::point(x, baseline_y));
        x += scaled.h_advance(gid);
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, cov| {
                let px = bounds.min.x as i32 + gx as i32;
                let py = bounds.min.y as i32 + gy as i32;
                if px >= 0 && px < pw && py >= 0 && py < ph && cov > 0.02 {
                    let a = ((color.a as f32) * cov).round() as u8;
                    let idx = ((py as usize) * (pw as usize) + (px as usize)) * 4;
                    blend_pixel_premul(buf, idx, Rgba::new(color.r, color.g, color.b, a));
                }
            });
        }
    }
}

#[inline]
fn blend_pixel_premul(dst: &mut [u8], idx: usize, src: Rgba) {
    if src.a == 255 {
        dst[idx] = src.r;
        dst[idx + 1] = src.g;
        dst[idx + 2] = src.b;
        dst[idx + 3] = 255;
        return;
    }
    let sa = src.a as u32;
    let inv = 255 - sa;
    dst[idx] = ((src.r as u32 * sa + dst[idx] as u32 * inv + 127) / 255) as u8;
    dst[idx + 1] = ((src.g as u32 * sa + dst[idx + 1] as u32 * inv + 127) / 255) as u8;
    dst[idx + 2] = ((src.b as u32 * sa + dst[idx + 2] as u32 * inv + 127) / 255) as u8;
    dst[idx + 3] = (sa + (dst[idx + 3] as u32 * inv + 127) / 255).min(255) as u8;
}

fn eval_colormap(val: f64, entries: &[ColorMapEntry], kind: ColorMapType) -> Rgba {
    if entries.is_empty() {
        return Rgba::new(128, 128, 128, 255);
    }
    if entries.len() == 1 {
        return entries[0].color.with_opacity(entries[0].opacity);
    }
    match kind {
        ColorMapType::Values => {
            for e in entries {
                if (val - e.quantity).abs() < 1e-6 {
                    return e.color.with_opacity(e.opacity);
                }
            }
            Rgba::new(0, 0, 0, 0)
        }
        ColorMapType::Intervals => {
            for e in entries {
                if val < e.quantity {
                    return e.color.with_opacity(e.opacity);
                }
            }
            entries.last().unwrap().color.with_opacity(entries.last().unwrap().opacity)
        }
        ColorMapType::Ramp => {
            if val <= entries[0].quantity {
                return entries[0].color.with_opacity(entries[0].opacity);
            }
            for win in entries.windows(2) {
                let (a, b) = (&win[0], &win[1]);
                if val <= b.quantity {
                    let t = ((val - a.quantity) / (b.quantity - a.quantity).max(1e-9)).clamp(0.0, 1.0) as f32;
                    let lerp = |x: u8, y: u8| -> u8 { (x as f32 + (y as f32 - x as f32) * t).round() as u8 };
                    let op = a.opacity + (b.opacity - a.opacity) * t;
                    return Rgba::new(lerp(a.color.r, b.color.r), lerp(a.color.g, b.color.g), lerp(a.color.b, b.color.b), 255)
                        .with_opacity(op);
                }
            }
            let last = entries.last().unwrap();
            last.color.with_opacity(last.opacity)
        }
    }
}

pub fn encode_image(pixmap: &Pixmap, format: OutputImageFormat) -> StyleResult<Vec<u8>> {
    match format {
        OutputImageFormat::Png => {
            let w = pixmap.width();
            let h = pixmap.height();
            let data = pixmap.data();
            let mut all_opaque = true;
            let mut all_gray = true;
            for px in data.chunks_exact(4) {
                if px[3] != 255 {
                    all_opaque = false;
                }
                if px[0] != px[1] || px[1] != px[2] {
                    all_gray = false;
                }
                if !all_opaque && !all_gray {
                    break;
                }
            }
            if all_opaque && all_gray {
                // 1 byte/px lossless grayscale PNG — 4× smaller & faster for DEM/NDVI/SAR rasters!
                let mut luma = Vec::with_capacity((w * h) as usize);
                for px in data.chunks_exact(4) {
                    luma.push(px[0]);
                }
                let mut buf = Vec::with_capacity(((w * h) / 2).max(256) as usize);
                let enc = PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, FilterType::Sub);
                enc.write_image(&luma, w, h, ColorType::L8.into())
                    .map_err(|e| StyleError::Render(e.to_string()))?;
                return Ok(buf);
            }
            if all_opaque {
                // 3 bytes/px opaque RGB PNG — 25% smaller & faster than RGBA8!
                let mut rgb = Vec::with_capacity((w * h * 3) as usize);
                for px in data.chunks_exact(4) {
                    rgb.extend_from_slice(&px[..3]);
                }
                let mut buf = Vec::with_capacity(((w * h) as usize).max(256));
                let enc = PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, FilterType::Sub);
                enc.write_image(&rgb, w, h, ColorType::Rgb8.into())
                    .map_err(|e| StyleError::Render(e.to_string()))?;
                return Ok(buf);
            }
            if all_gray {
                // 2 bytes/px grayscale+alpha PNG (e.g. rotated NDVI with transparent corners).
                let mut la = Vec::with_capacity((w * h * 2) as usize);
                for px in data.chunks_exact(4) {
                    let a = px[3];
                    if a == 255 || a == 0 {
                        la.push(px[0]);
                        la.push(a);
                    } else {
                        let au = a as u32;
                        la.push(((px[0] as u32 * 255 + au / 2) / au).min(255) as u8);
                        la.push(a);
                    }
                }
                let mut buf = Vec::with_capacity(((w * h) as usize).max(256));
                let enc = PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, FilterType::Sub);
                enc.write_image(&la, w, h, ColorType::La8.into())
                    .map_err(|e| StyleError::Render(e.to_string()))?;
                return Ok(buf);
            }
            let mut raw = vec![0u8; data.len()];
            for (src, dst) in data.chunks_exact(4).zip(raw.chunks_exact_mut(4)) {
                let a = src[3];
                if a == 255 || a == 0 {
                    dst.copy_from_slice(src);
                } else {
                    let au = a as u32;
                    dst[0] = ((src[0] as u32 * 255 + au / 2) / au).min(255) as u8;
                    dst[1] = ((src[1] as u32 * 255 + au / 2) / au).min(255) as u8;
                    dst[2] = ((src[2] as u32 * 255 + au / 2) / au).min(255) as u8;
                    dst[3] = a;
                }
            }
            let mut buf = Vec::with_capacity((w * h) as usize);
            let enc = PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, FilterType::Sub);
            enc.write_image(&raw, w, h, ColorType::Rgba8.into())
                .map_err(|e| StyleError::Render(e.to_string()))?;
            Ok(buf)
        }
        OutputImageFormat::Jpeg => {
            // Direct single-allocation RGB8 un-premultiply (skips RgbaImage + to_rgb8 copy!).
            let w = pixmap.width();
            let h = pixmap.height();
            let data = pixmap.data();
            let mut rgb = Vec::with_capacity((w * h * 3) as usize);
            for px in data.chunks_exact(4) {
                let a = px[3];
                if a == 0 {
                    rgb.extend_from_slice(&[255, 255, 255]);
                } else if a == 255 {
                    rgb.extend_from_slice(&px[..3]);
                } else {
                    let af = a as u32;
                    let inv = 255 - af;
                    rgb.push((px[0] as u32 + inv).min(255) as u8);
                    rgb.push((px[1] as u32 + inv).min(255) as u8);
                    rgb.push((px[2] as u32 + inv).min(255) as u8);
                }
            }
            let mut buf = Vec::with_capacity(((w * h) / 2).max(1024) as usize);
            let enc = JpegEncoder::new_with_quality(&mut buf, 85);
            enc.write_image(&rgb, w, h, ColorType::Rgb8.into())
                .map_err(|e| StyleError::Render(e.to_string()))?;
            Ok(buf)
        }
        OutputImageFormat::Gif => {
            let w = pixmap.width();
            let h = pixmap.height();
            let mut raw = Vec::with_capacity((w * h * 4) as usize);
            for px in pixmap.data().chunks_exact(4) {
                let a = px[3];
                if a == 0 {
                    raw.extend_from_slice(&[255, 255, 255, 255]);
                } else if a == 255 {
                    raw.extend_from_slice(px);
                } else {
                    let au = a as u32;
                    raw.push(((px[0] as u32 * 255 + au / 2) / au).min(255) as u8);
                    raw.push(((px[1] as u32 * 255 + au / 2) / au).min(255) as u8);
                    raw.push(((px[2] as u32 * 255 + au / 2) / au).min(255) as u8);
                    raw.push(a);
                }
            }
            let rgba = RgbaImage::from_raw(w, h, raw)
                .ok_or_else(|| StyleError::Render("Failed to build RGBA image".into()))?;
            let mut buf = Cursor::new(Vec::new());
            DynamicImage::ImageRgba8(rgba)
                .write_to(&mut buf, ImageFormat::Gif)
                .map_err(|e| StyleError::Render(e.to_string()))?;
            Ok(buf.into_inner())
        }
    }
}

/// Renders an SVG vector map directly from features + SLD style.
pub fn render_features_svg(features: &[Feature], style: &StyleDef, bbox: &BoundingBox, width: u32, height: u32) -> String {
    let mut svg = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}">"#,
    );
    let tx = |x: f64| ((x - bbox.minx) / bbox.width().max(1e-15)) * width as f64;
    let ty = |y: f64| ((bbox.maxy - y) / bbox.height().max(1e-15)) * height as f64;

    for feat in features {
        let Some(geom) = &feat.geometry else { continue };
        for rule in &style.rules {
            if rule.is_else { continue; }
            if let Some(f) = &rule.filter {
                if !evaluate_filter(f, feat) { continue; }
            }
            for sym in &rule.symbolizers {
                match (sym, geom) {
                    (Symbolizer::Polygon(ps), Geometry::Polygon(p)) => {
                        let d: String = p.exterior().0.iter().enumerate().map(|(i, c)| format!("{}{:.2},{:.2} ", if i == 0 { "M" } else { "L" }, tx(c.x), ty(c.y))).collect();
                        let fill = ps.fill.as_ref().map(|f| f.color.to_hex()).unwrap_or_else(|| "none".into());
                        let stroke = ps.stroke.as_ref().map(|s| s.color.to_hex()).unwrap_or_else(|| "none".into());
                        let sw = ps.stroke.as_ref().map(|s| s.width).unwrap_or(0.0);
                        svg.push_str(&format!(r#"<path d="{d}Z" fill="{fill}" stroke="{stroke}" stroke-width="{sw}"/>"#));
                    }
                    (Symbolizer::Polygon(ps), Geometry::MultiPolygon(mp)) => {
                        let fill = ps.fill.as_ref().map(|f| f.color.to_hex()).unwrap_or_else(|| "none".into());
                        let stroke = ps.stroke.as_ref().map(|s| s.color.to_hex()).unwrap_or_else(|| "none".into());
                        let sw = ps.stroke.as_ref().map(|s| s.width).unwrap_or(0.0);
                        for p in &mp.0 {
                            let d: String = p.exterior().0.iter().enumerate().map(|(i, c)| format!("{}{:.2},{:.2} ", if i == 0 { "M" } else { "L" }, tx(c.x), ty(c.y))).collect();
                            svg.push_str(&format!(r#"<path d="{d}Z" fill="{fill}" stroke="{stroke}" stroke-width="{sw}"/>"#));
                        }
                    }
                    (Symbolizer::Line(ls), Geometry::LineString(l)) => {
                        let pts: String = l.0.iter().map(|c| format!("{:.2},{:.2} ", tx(c.x), ty(c.y))).collect();
                        svg.push_str(&format!(r#"<polyline points="{pts}" fill="none" stroke="{}" stroke-width="{}"/>"#, ls.stroke.color.to_hex(), ls.stroke.width));
                    }
                    (Symbolizer::Point(ps), Geometry::Point(p)) => {
                        let fill = ps.graphic.fill.as_ref().map(|f| f.color.to_hex()).unwrap_or_else(|| "#e03c3c".into());
                        svg.push_str(&format!(r#"<circle cx="{:.2}" cy="{:.2}" r="{:.2}" fill="{fill}"/>"#, tx(p.x()), ty(p.y()), ps.graphic.size / 2.0));
                    }
                    _ => {}
                }
            }
        }
    }
    svg.push_str("</svg>");
    let _ = xml_escape;
    svg
}

/// Renders a crisp GetLegendGraphic PNG showing every rule swatch and label.
pub fn render_legend_graphic(style: &StyleDef, swatch_w: u32, swatch_h: u32) -> StyleResult<Vec<u8>> {
    let row_h = swatch_h.max(20) + 6;
    let total_rows = style
        .rules
        .iter()
        .map(|r| {
            r.symbolizers
                .iter()
                .find_map(|s| match s {
                    Symbolizer::Raster(rs) if !rs.colormap.is_empty() => Some(rs.colormap.len()),
                    _ => None,
                })
                .unwrap_or(1)
        })
        .sum::<usize>()
        .max(1);
    let height = (total_rows as u32 * row_h + 10).clamp(24, 2048);
    let width = (swatch_w.max(24) + 190).clamp(160, 600);
    let mut canvas = MapCanvas::new(
        width,
        height,
        BoundingBox::new(0.0, 0.0, width as f64, height as f64, "EPSG:404000"),
        Some(Rgba::new(255, 255, 255, 255)),
    )?;

    let mut y = 6.0f32;
    let sw = swatch_w.max(20) as f32;
    let sh = swatch_h.max(18) as f32;

    for rule in &style.rules {
        let mut handled_colormap = false;
        for sym in &rule.symbolizers {
            match sym {
                Symbolizer::Raster(rs) if !rs.colormap.is_empty() => {
                    handled_colormap = true;
                    for e in &rs.colormap {
                        let mut pb = PathBuilder::new();
                        pb.move_to(6.0, y);
                        pb.line_to(6.0 + sw, y);
                        pb.line_to(6.0 + sw, y + sh);
                        pb.line_to(6.0, y + sh);
                        pb.close();
                        if let Some(path) = pb.finish() {
                            let mut paint = Paint::default();
                            paint.set_color_rgba8(e.color.r, e.color.g, e.color.b, (e.opacity * 255.0) as u8);
                            canvas.pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                            canvas.stroke_path(&path, &StrokeDef { color: Rgba::new(80, 80, 80, 255), width: 0.8, ..Default::default() });
                        }
                        let lbl = e.label.clone().unwrap_or_else(|| format!("{:.1}", e.quantity));
                        draw_legend_label(&mut canvas.pixmap, 14.0 + sw, y + sh / 2.0 + 4.0, &lbl);
                        y += row_h as f32;
                    }
                }
                Symbolizer::Polygon(ps) => {
                    let mut pb = PathBuilder::new();
                    pb.move_to(6.0, y + 2.0);
                    pb.line_to(6.0 + sw, y + 2.0);
                    pb.line_to(6.0 + sw, y + sh - 2.0);
                    pb.line_to(6.0, y + sh - 2.0);
                    pb.close();
                    if let Some(path) = pb.finish() {
                        if let Some(fill) = &ps.fill {
                            let c = fill.color.with_opacity(fill.opacity);
                            let mut paint = Paint::default();
                            paint.set_color_rgba8(c.r, c.g, c.b, c.a);
                            canvas.pixmap.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                        }
                        if let Some(st) = &ps.stroke {
                            canvas.stroke_path(&path, st);
                        }
                    }
                }
                Symbolizer::Line(ls) => {
                    let mut pb = PathBuilder::new();
                    pb.move_to(6.0, y + sh / 2.0);
                    pb.line_to(6.0 + sw, y + sh / 2.0);
                    if let Some(path) = pb.finish() {
                        canvas.stroke_path(&path, &ls.stroke);
                    }
                }
                Symbolizer::Point(ps) => {
                    canvas.draw_graphic(6.0 + sw / 2.0, y + sh / 2.0, &ps.graphic, None);
                }
                _ => {}
            }
        }
        if !handled_colormap {
            let lbl = if !rule.title.is_empty() { &rule.title } else { &rule.name };
            draw_legend_label(&mut canvas.pixmap, 14.0 + sw, y + sh / 2.0 + 4.0, lbl);
            y += row_h as f32;
        }
    }
    canvas.encode(OutputImageFormat::Png)
}

fn draw_legend_label(pixmap: &mut Pixmap, x: f32, baseline_y: f32, text: &str) {
    let Some(bytes) = SYSTEM_FONT_BYTES.as_ref() else { return };
    let Ok(font) = FontRef::try_from_slice(bytes) else { return };
    rasterize_text_run(pixmap, &font, PxScale::from(12.0), text, x, baseline_y, Rgba::new(30, 40, 50, 255));
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgs_core::wkt_to_geometry;
    use std::collections::BTreeMap;

    #[test]
    fn test_renders_png_jpeg_svg_and_legend() {
        let g = wkt_to_geometry("POLYGON((0 0, 10 0, 10 10, 0 10, 0 0))").unwrap();
        let mut props = BTreeMap::new();
        props.insert("NAME".into(), rgs_core::AttributeValue::String("Demo".into()));
        let feats = vec![Feature::new("f.1", Some(g), props)];
        let bb = BoundingBox::new(-2.0, -2.0, 12.0, 12.0, "EPSG:4326");
        let style = StyleDef::default_polygon();

        let mut c = MapCanvas::new(128, 128, bb.clone(), Some(Rgba::new(255, 255, 255, 255))).unwrap();
        c.render_features(&feats, &style, None);
        let png = c.encode(OutputImageFormat::Png).unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        let jpg = c.encode(OutputImageFormat::Jpeg).unwrap();
        assert!(jpg.starts_with(&[0xFF, 0xD8]));
        let svg = render_features_svg(&feats, &style, &bb, 128, 128);
        assert!(svg.contains("<path"));
        let legend = render_legend_graphic(&style, 24, 20).unwrap();
        assert!(legend.starts_with(b"\x89PNG"));
    }
}
