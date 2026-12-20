use crate::{StyleError, StyleResult};
use rgs_core::xml_util::XmlNode;
use rgs_core::{parse_ogc_xml_filter, Filter};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub fn with_opacity(self, opacity: f32) -> Self {
        let a = ((self.a as f32) * opacity.clamp(0.0, 1.0)).round() as u8;
        Self { a, ..self }
    }

    pub fn to_hex(&self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn from_hex(s: &str) -> Self {
        let c = s.trim().trim_start_matches('#');
        if c.len() == 6 {
            let r = u8::from_str_radix(&c[0..2], 16).unwrap_or(128);
            let g = u8::from_str_radix(&c[2..4], 16).unwrap_or(128);
            let b = u8::from_str_radix(&c[4..6], 16).unwrap_or(128);
            return Self::new(r, g, b, 255);
        }
        if c.len() == 3 {
            let r = u8::from_str_radix(&c[0..1], 16).unwrap_or(8) * 17;
            let g = u8::from_str_radix(&c[1..2], 16).unwrap_or(8) * 17;
            let b = u8::from_str_radix(&c[2..3], 16).unwrap_or(8) * 17;
            return Self::new(r, g, b, 255);
        }
        match s.trim().to_lowercase().as_str() {
            "white" => Self::new(255, 255, 255, 255),
            "black" => Self::new(0, 0, 0, 255),
            "red" => Self::new(220, 40, 40, 255),
            "green" => Self::new(40, 160, 40, 255),
            "blue" => Self::new(40, 90, 220, 255),
            "yellow" => Self::new(240, 210, 40, 255),
            "gray" | "grey" => Self::new(128, 128, 128, 255),
            _ => Self::new(170, 170, 170, 255),
        }
    }
}

#[derive(Debug, Clone)]
pub struct StrokeDef {
    pub color: Rgba,
    pub width: f32,
    pub opacity: f32,
    pub dasharray: Vec<f32>,
    pub linecap: String,
    pub linejoin: String,
}

impl Default for StrokeDef {
    fn default() -> Self {
        Self {
            color: Rgba::new(0, 0, 0, 255),
            width: 1.0,
            opacity: 1.0,
            dasharray: Vec::new(),
            linecap: "round".to_string(),
            linejoin: "round".to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FillDef {
    pub color: Rgba,
    pub opacity: f32,
    pub graphic_fill: Option<Box<GraphicDef>>,
}

impl Default for FillDef {
    fn default() -> Self {
        Self {
            color: Rgba::new(170, 170, 170, 255),
            opacity: 1.0,
            graphic_fill: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    Square,
    Circle,
    Triangle,
    Star,
    Cross,
    X,
    Slash,
    Backslash,
    VertLine,
    HorLine,
}

#[derive(Debug, Clone)]
pub struct GraphicDef {
    pub mark: MarkKind,
    pub fill: Option<FillDef>,
    pub stroke: Option<StrokeDef>,
    pub size: f32,
    pub rotation: f32,
    pub external_href: Option<String>,
    pub external_format: Option<String>,
}

impl Default for GraphicDef {
    fn default() -> Self {
        Self {
            mark: MarkKind::Circle,
            fill: Some(FillDef {
                color: Rgba::new(220, 60, 60, 255),
                opacity: 1.0,
                graphic_fill: None,
            }),
            stroke: Some(StrokeDef::default()),
            size: 8.0,
            rotation: 0.0,
            external_href: None,
            external_format: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PointSymbolizer {
    pub graphic: GraphicDef,
}

#[derive(Debug, Clone)]
pub struct LineSymbolizer {
    pub stroke: StrokeDef,
}

#[derive(Debug, Clone)]
pub struct PolygonSymbolizer {
    pub fill: Option<FillDef>,
    pub stroke: Option<StrokeDef>,
}

#[derive(Debug, Clone)]
pub struct TextSymbolizer {
    pub label_property: Option<String>,
    pub label_literal: Option<String>,
    pub font_family: String,
    pub font_size: f32,
    pub font_bold: bool,
    pub fill_color: Rgba,
    pub fill_opacity: f32,
    pub halo_radius: f32,
    pub halo_color: Rgba,
    pub halo_opacity: f32,
    pub displacement_x: f32,
    pub displacement_y: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMapType {
    Ramp,
    Intervals,
    Values,
}

#[derive(Debug, Clone)]
pub struct ColorMapEntry {
    pub color: Rgba,
    pub quantity: f64,
    pub opacity: f32,
    pub label: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RasterSymbolizer {
    pub opacity: f32,
    pub colormap_type: ColorMapType,
    pub colormap: Vec<ColorMapEntry>,
}

#[derive(Debug, Clone)]
pub enum Symbolizer {
    Point(PointSymbolizer),
    Line(LineSymbolizer),
    Polygon(PolygonSymbolizer),
    Text(TextSymbolizer),
    Raster(RasterSymbolizer),
}

#[derive(Debug, Clone)]
pub struct RuleDef {
    pub name: String,
    pub title: String,
    pub filter: Option<Filter>,
    pub is_else: bool,
    pub min_scale: Option<f64>,
    pub max_scale: Option<f64>,
    pub symbolizers: Vec<Symbolizer>,
}

#[derive(Debug, Clone)]
pub struct StyleDef {
    pub name: String,
    pub title: String,
    pub rules: Vec<RuleDef>,
}

impl StyleDef {
    pub fn default_polygon() -> Self {
        Self {
            name: "default_polygon".to_string(),
            title: "Default Polygon".to_string(),
            rules: vec![RuleDef {
                name: "polygon".into(),
                title: "Polygon".into(),
                filter: None,
                is_else: false,
                min_scale: None,
                max_scale: None,
                symbolizers: vec![Symbolizer::Polygon(PolygonSymbolizer {
                    fill: Some(FillDef {
                        color: Rgba::new(150, 190, 220, 255),
                        opacity: 0.75,
                        graphic_fill: None,
                    }),
                    stroke: Some(StrokeDef {
                        color: Rgba::new(40, 80, 120, 255),
                        width: 1.0,
                        opacity: 1.0,
                        ..Default::default()
                    }),
                })],
            }],
        }
    }

    pub fn default_line() -> Self {
        Self {
            name: "default_line".to_string(),
            title: "Default Line".to_string(),
            rules: vec![RuleDef {
                name: "line".into(),
                title: "Line".into(),
                filter: None,
                is_else: false,
                min_scale: None,
                max_scale: None,
                symbolizers: vec![Symbolizer::Line(LineSymbolizer {
                    stroke: StrokeDef {
                        color: Rgba::new(40, 100, 200, 255),
                        width: 1.6,
                        opacity: 1.0,
                        ..Default::default()
                    },
                })],
            }],
        }
    }

    pub fn default_point() -> Self {
        Self {
            name: "default_point".to_string(),
            title: "Default Point".to_string(),
            rules: vec![RuleDef {
                name: "point".into(),
                title: "Point".into(),
                filter: None,
                is_else: false,
                min_scale: None,
                max_scale: None,
                symbolizers: vec![Symbolizer::Point(PointSymbolizer {
                    graphic: GraphicDef::default(),
                })],
            }],
        }
    }

    pub fn default_raster() -> Self {
        Self {
            name: "default_raster".to_string(),
            title: "Default Raster".to_string(),
            rules: vec![RuleDef {
                name: "raster".into(),
                title: "Raster".into(),
                filter: None,
                is_else: false,
                min_scale: None,
                max_scale: None,
                symbolizers: vec![Symbolizer::Raster(RasterSymbolizer {
                    opacity: 1.0,
                    colormap_type: ColorMapType::Ramp,
                    colormap: Vec::new(),
                })],
            }],
        }
    }
}

pub fn parse_sld(xml: &str) -> StyleResult<StyleDef> {
    let root = XmlNode::parse(xml).map_err(StyleError::Parse)?;
    let mut name = "style".to_string();
    let mut title = String::new();
    let mut rules = Vec::new();

    if let Some(nl) = root.child("NamedLayer").or_else(|| root.child("UserLayer")) {
        name = nl.child_text_or("Name", &name);
        if let Some(us) = nl.child("UserStyle") {
            name = us.child_text_or("Name", &name);
            title = us.child_text_or("Title", &name);
            for fts in us.children_named("FeatureTypeStyle") {
                for rnode in fts.children_named("Rule") {
                    rules.push(parse_rule(rnode));
                }
            }
        }
    } else if root.local_name() == "FeatureTypeStyle" {
        for rnode in root.children_named("Rule") {
            rules.push(parse_rule(rnode));
        }
    } else if root.local_name() == "UserStyle" {
        name = root.child_text_or("Name", &name);
        title = root.child_text_or("Title", &name);
        for fts in root.children_named("FeatureTypeStyle") {
            for rnode in fts.children_named("Rule") {
                rules.push(parse_rule(rnode));
            }
        }
    }

    if rules.is_empty() {
        return Err(StyleError::Parse("No <Rule> elements found in SLD".into()));
    }

    Ok(StyleDef { name, title, rules })
}

pub fn validate_style(content: &str, format: rgs_core::StyleFormat) -> Result<StyleDef, String> {
    match format {
        rgs_core::StyleFormat::Sld => parse_sld(content).map_err(|e| e.to_string()),
        rgs_core::StyleFormat::Css => {
            let sld = crate::converters::convert_css_to_sld("validated", content);
            parse_sld(&sld).map_err(|e| e.to_string())
        }
        rgs_core::StyleFormat::MbStyle => {
            let sld = crate::converters::convert_mbstyle_to_sld("validated", content)?;
            parse_sld(&sld).map_err(|e| e.to_string())
        }
    }
}

fn parse_rule(node: &XmlNode) -> RuleDef {
    let name = node.child_text_or("Name", "rule");
    let title = node.child_text_or("Title", &name);
    let filter = node.child("Filter").map(parse_ogc_xml_filter);
    let is_else = node.child("ElseFilter").is_some();
    let min_scale = node.child_text("MinScaleDenominator").and_then(|s| s.parse().ok());
    let max_scale = node.child_text("MaxScaleDenominator").and_then(|s| s.parse().ok());
    let mut symbolizers = Vec::new();
    for c in &node.children {
        match c.local_name() {
            "PolygonSymbolizer" => {
                symbolizers.push(Symbolizer::Polygon(PolygonSymbolizer {
                    fill: c.child("Fill").map(parse_fill),
                    stroke: c.child("Stroke").map(parse_stroke),
                }));
            }
            "LineSymbolizer" => {
                let stroke = c.child("Stroke").map(parse_stroke).unwrap_or_default();
                symbolizers.push(Symbolizer::Line(LineSymbolizer { stroke }));
            }
            "PointSymbolizer" => {
                let graphic = c.child("Graphic").map(parse_graphic).unwrap_or_default();
                symbolizers.push(Symbolizer::Point(PointSymbolizer { graphic }));
            }
            "TextSymbolizer" => {
                symbolizers.push(Symbolizer::Text(parse_text(c)));
            }
            "RasterSymbolizer" => {
                symbolizers.push(Symbolizer::Raster(parse_raster(c)));
            }
            _ => {}
        }
    }
    RuleDef {
        name,
        title,
        filter,
        is_else,
        min_scale,
        max_scale,
        symbolizers,
    }
}

fn params_map(node: &XmlNode) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for p in node.children_named("CssParameter").chain(node.children_named("SvgParameter")) {
        if let Some(name) = p.attr("name") {
            let val = if !p.text.is_empty() {
                p.text.clone()
            } else {
                p.child_text("Literal").unwrap_or("").to_string()
            };
            m.insert(name.to_lowercase(), val.trim().to_string());
        }
    }
    m
}

fn parse_fill(node: &XmlNode) -> FillDef {
    let p = params_map(node);
    let color = p
        .get("fill")
        .map(|s| Rgba::from_hex(s))
        .unwrap_or(Rgba::new(170, 170, 170, 255));
    let opacity = p
        .get("fill-opacity")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    let graphic_fill = node
        .child("GraphicFill")
        .and_then(|gf| gf.child("Graphic"))
        .map(|g| Box::new(parse_graphic(g)));
    FillDef {
        color,
        opacity,
        graphic_fill,
    }
}

fn parse_stroke(node: &XmlNode) -> StrokeDef {
    let p = params_map(node);
    let color = p
        .get("stroke")
        .map(|s| Rgba::from_hex(s))
        .unwrap_or(Rgba::new(0, 0, 0, 255));
    let width = p
        .get("stroke-width")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    let opacity = p
        .get("stroke-opacity")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    let dasharray = p
        .get("stroke-dasharray")
        .map(|s| {
            s.split_whitespace()
                .filter_map(|v| v.parse::<f32>().ok())
                .filter(|v| *v > 0.0)
                .collect()
        })
        .unwrap_or_default();
    let linecap = p.get("stroke-linecap").cloned().unwrap_or_else(|| "round".into());
    let linejoin = p.get("stroke-linejoin").cloned().unwrap_or_else(|| "round".into());
    StrokeDef {
        color,
        width,
        opacity,
        dasharray,
        linecap,
        linejoin,
    }
}

fn parse_graphic(node: &XmlNode) -> GraphicDef {
    let size = node
        .child_text("Size")
        .or_else(|| node.child("Size").and_then(|n| n.child_text("Literal")))
        .and_then(|s| s.parse().ok())
        .unwrap_or(8.0);
    let rotation = node
        .child_text("Rotation")
        .or_else(|| node.child("Rotation").and_then(|n| n.child_text("Literal")))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.0);

    if let Some(ext) = node.child("ExternalGraphic") {
        let href = ext
            .child("OnlineResource")
            .and_then(|o| o.attr("href").or_else(|| o.attr("xlink:href")))
            .map(|s| s.to_string());
        let format = ext.child_text("Format").map(|s| s.to_string());
        return GraphicDef {
            mark: MarkKind::Square,
            fill: None,
            stroke: None,
            size,
            rotation,
            external_href: href,
            external_format: format,
        };
    }

    if let Some(mark_node) = node.child("Mark") {
        let wkn = mark_node.child_text_or("WellKnownName", "circle").to_lowercase();
        let mark = match wkn.as_str() {
            "square" => MarkKind::Square,
            "triangle" => MarkKind::Triangle,
            "star" => MarkKind::Star,
            "cross" => MarkKind::Cross,
            "x" => MarkKind::X,
            "shape://slash" | "slash" => MarkKind::Slash,
            "shape://backslash" | "backslash" => MarkKind::Backslash,
            "shape://vertline" | "vertline" => MarkKind::VertLine,
            "shape://horline" | "horline" => MarkKind::HorLine,
            _ => MarkKind::Circle,
        };
        return GraphicDef {
            mark,
            fill: mark_node.child("Fill").map(parse_fill),
            stroke: mark_node.child("Stroke").map(parse_stroke),
            size,
            rotation,
            external_href: None,
            external_format: None,
        };
    }

    GraphicDef {
        size,
        rotation,
        ..Default::default()
    }
}

fn parse_text(node: &XmlNode) -> TextSymbolizer {
    let mut label_property = None;
    let mut label_literal = None;
    if let Some(lbl) = node.child("Label") {
        if let Some(p) = lbl.child_text("PropertyName") {
            label_property = Some(p.to_string());
        } else if !lbl.text.is_empty() {
            label_literal = Some(lbl.text.clone());
        }
    }
    let fp = node.child("Font").map(params_map).unwrap_or_default();
    let font_family = fp.get("font-family").cloned().unwrap_or_else(|| "DejaVu Sans".into());
    let font_size = fp.get("font-size").and_then(|s| s.parse().ok()).unwrap_or(11.0);
    let font_bold = fp
        .get("font-weight")
        .map(|s| s.eq_ignore_ascii_case("bold"))
        .unwrap_or(false);
    let fill = node.child("Fill").map(parse_fill).unwrap_or(FillDef {
        color: Rgba::new(20, 20, 20, 255),
        opacity: 1.0,
        graphic_fill: None,
    });
    let (halo_radius, halo_color, halo_opacity) = if let Some(h) = node.child("Halo") {
        let r = h
            .child_text("Radius")
            .or_else(|| h.child("Radius").and_then(|n| n.child_text("Literal")))
            .and_then(|s| s.parse().ok())
            .unwrap_or(1.5);
        let hf = h.child("Fill").map(parse_fill).unwrap_or(FillDef {
            color: Rgba::new(255, 255, 255, 255),
            opacity: 0.85,
            graphic_fill: None,
        });
        (r, hf.color, hf.opacity)
    } else {
        (0.0, Rgba::new(255, 255, 255, 255), 0.0)
    };
    let (dx, dy) = node
        .child("LabelPlacement")
        .and_then(|lp| lp.child("PointPlacement"))
        .and_then(|pp| pp.child("Displacement"))
        .map(|d| {
            let x = d.child_text("DisplacementX").and_then(|s| s.parse().ok()).unwrap_or(0.0);
            let y = d.child_text("DisplacementY").and_then(|s| s.parse().ok()).unwrap_or(0.0);
            (x, y)
        })
        .unwrap_or((0.0, 0.0));
    TextSymbolizer {
        label_property,
        label_literal,
        font_family,
        font_size,
        font_bold,
        fill_color: fill.color,
        fill_opacity: fill.opacity,
        halo_radius,
        halo_color,
        halo_opacity,
        displacement_x: dx,
        displacement_y: dy,
    }
}

fn parse_raster(node: &XmlNode) -> RasterSymbolizer {
    let opacity = node
        .child_text("Opacity")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1.0);
    let mut colormap_type = ColorMapType::Ramp;
    let mut colormap = Vec::new();
    if let Some(cm) = node.child("ColorMap") {
        if let Some(t) = cm.attr("type") {
            colormap_type = match t.to_lowercase().as_str() {
                "intervals" => ColorMapType::Intervals,
                "values" => ColorMapType::Values,
                _ => ColorMapType::Ramp,
            };
        }
        for e in cm.children_named("ColorMapEntry") {
            let color = e
                .attr("color")
                .map(Rgba::from_hex)
                .unwrap_or(Rgba::new(0, 0, 0, 255));
            let quantity = e
                .attr("quantity")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.0);
            let entry_op = e
                .attr("opacity")
                .and_then(|s| s.parse().ok())
                .unwrap_or(1.0);
            let label = e.attr("label").map(|s| s.to_string());
            colormap.push(ColorMapEntry {
                color,
                quantity,
                opacity: entry_op,
                label,
            });
        }
        colormap.sort_by(|a, b| a.quantity.partial_cmp(&b.quantity).unwrap_or(std::cmp::Ordering::Equal));
    }
    RasterSymbolizer {
        opacity,
        colormap_type,
        colormap,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;

    #[test]
    fn test_parses_real_geoserver_slds() {
        let dir = Path::new("/home/geo/rustgeoserver/reference/geoserver/data/release/styles");
        if dir.exists() {
            let mut parsed = 0;
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let p = entry.path();
                if p.extension().and_then(|e| e.to_str()) == Some("sld") {
                    let xml = fs::read_to_string(&p).unwrap();
                    let style = parse_sld(&xml).unwrap_or_else(|e| panic!("failed {}: {e}", p.display()));
                    assert!(!style.rules.is_empty());
                    parsed += 1;
                }
            }
            assert!(parsed >= 15, "parsed={parsed}");
        }
    }
}
