use crate::sld::{StyleDef, Symbolizer};
use rgs_core::xml_util::xml_escape;

/// Converts a subset of GeoServer CSS styling syntax into SLD 1.0.0 XML.
pub fn convert_css_to_sld(name: &str, css: &str) -> String {
    let mut fill = None;
    let mut fill_opacity = "1.0".to_string();
    let mut stroke = None;
    let mut stroke_width = "1.0".to_string();
    let mut mark = None;
    let mut mark_size = "8".to_string();
    let mut label = None;

    for raw in css.lines() {
        let line = raw.trim().trim_end_matches(';');
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim().to_lowercase();
            let v = v.trim().trim_matches('"').trim_matches('\'').to_string();
            match k.as_str() {
                "fill" => fill = Some(v),
                "fill-opacity" => fill_opacity = v,
                "stroke" => stroke = Some(v),
                "stroke-width" => stroke_width = v,
                "mark" => mark = Some(v),
                "mark-size" => mark_size = v,
                "label" => label = Some(v.trim_start_matches('[').trim_end_matches(']').to_string()),
                _ => {}
            }
        }
    }

    let mut syms = String::new();
    if let Some(m) = mark {
        let mfill = fill.as_deref().unwrap_or("#e03c3c");
        syms.push_str(&format!(
            "<PointSymbolizer><Graphic><Mark><WellKnownName>{}</WellKnownName><Fill><CssParameter name=\"fill\">{}</CssParameter></Fill></Mark><Size>{}</Size></Graphic></PointSymbolizer>",
            xml_escape(&m.replace("symbol(", "").replace(')', "")),
            xml_escape(mfill),
            xml_escape(&mark_size),
        ));
    } else if fill.is_some() {
        syms.push_str(&format!(
            "<PolygonSymbolizer><Fill><CssParameter name=\"fill\">{}</CssParameter><CssParameter name=\"fill-opacity\">{}</CssParameter></Fill>{}</PolygonSymbolizer>",
            xml_escape(fill.as_deref().unwrap_or("#88aadd")),
            xml_escape(&fill_opacity),
            stroke.as_deref().map(|s| format!("<Stroke><CssParameter name=\"stroke\">{}</CssParameter><CssParameter name=\"stroke-width\">{}</CssParameter></Stroke>", xml_escape(s), xml_escape(&stroke_width))).unwrap_or_default(),
        ));
    } else if let Some(s) = stroke {
        syms.push_str(&format!(
            "<LineSymbolizer><Stroke><CssParameter name=\"stroke\">{}</CssParameter><CssParameter name=\"stroke-width\">{}</CssParameter></Stroke></LineSymbolizer>",
            xml_escape(&s),
            xml_escape(&stroke_width),
        ));
    }
    if let Some(lbl) = label {
        syms.push_str(&format!(
            "<TextSymbolizer><Label><ogc:PropertyName>{}</ogc:PropertyName></Label><Font><CssParameter name=\"font-size\">11</CssParameter></Font><Fill><CssParameter name=\"fill\">#222222</CssParameter></Fill></TextSymbolizer>",
            xml_escape(&lbl),
        ));
    }
    if syms.is_empty() {
        syms.push_str("<PolygonSymbolizer><Fill><CssParameter name=\"fill\">#aaccff</CssParameter></Fill><Stroke><CssParameter name=\"stroke\">#335588</CssParameter></Stroke></PolygonSymbolizer>");
    }

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0" xmlns="http://www.opengis.net/sld" xmlns:ogc="http://www.opengis.net/ogc">
  <NamedLayer>
    <Name>{0}</Name>
    <UserStyle>
      <Title>{0}</Title>
      <FeatureTypeStyle>
        <Rule><Name>default</Name>{1}</Rule>
      </FeatureTypeStyle>
    </UserStyle>
  </NamedLayer>
</StyledLayerDescriptor>"#,
        xml_escape(name),
        syms
    )
}

/// Converts Mapbox GL Style JSON (MBStyle) into SLD 1.0.0 XML.
pub fn convert_mbstyle_to_sld(name: &str, json_str: &str) -> Result<String, String> {
    let v: serde_json::Value = serde_json::from_str(json_str).map_err(|e| format!("Invalid MBStyle JSON: {e}"))?;
    let layers = v
        .get("layers")
        .and_then(|l| l.as_array())
        .ok_or_else(|| "MBStyle JSON must contain a 'layers' array".to_string())?;
    let mut rules = String::new();
    for layer in layers {
        let ltype = layer.get("type").and_then(|t| t.as_str()).unwrap_or("fill");
        let id = layer.get("id").and_then(|t| t.as_str()).unwrap_or("rule");
        let paint = layer.get("paint");
        let sym = match ltype {
            "fill" => {
                let color = paint.and_then(|p| p.get("fill-color")).and_then(|c| c.as_str()).unwrap_or("#6baed6");
                let op = paint.and_then(|p| p.get("fill-opacity")).and_then(|c| c.as_f64()).unwrap_or(0.8);
                let outline = paint.and_then(|p| p.get("fill-outline-color")).and_then(|c| c.as_str()).unwrap_or("#1f4e79");
                format!("<PolygonSymbolizer><Fill><CssParameter name=\"fill\">{}</CssParameter><CssParameter name=\"fill-opacity\">{op}</CssParameter></Fill><Stroke><CssParameter name=\"stroke\">{}</CssParameter></Stroke></PolygonSymbolizer>", xml_escape(color), xml_escape(outline))
            }
            "line" => {
                let color = paint.and_then(|p| p.get("line-color")).and_then(|c| c.as_str()).unwrap_or("#2b6cb0");
                let width = paint.and_then(|p| p.get("line-width")).and_then(|c| c.as_f64()).unwrap_or(1.5);
                format!("<LineSymbolizer><Stroke><CssParameter name=\"stroke\">{}</CssParameter><CssParameter name=\"stroke-width\">{width}</CssParameter></Stroke></LineSymbolizer>", xml_escape(color))
            }
            "circle" => {
                let color = paint.and_then(|p| p.get("circle-color")).and_then(|c| c.as_str()).unwrap_or("#e53e3e");
                let radius = paint.and_then(|p| p.get("circle-radius")).and_then(|c| c.as_f64()).unwrap_or(5.0);
                format!("<PointSymbolizer><Graphic><Mark><WellKnownName>circle</WellKnownName><Fill><CssParameter name=\"fill\">{}</CssParameter></Fill></Mark><Size>{}</Size></Graphic></PointSymbolizer>", xml_escape(color), radius * 2.0)
            }
            "symbol" => {
                let field = layer.get("layout").and_then(|l| l.get("text-field")).and_then(|f| f.as_str()).unwrap_or("name");
                let clean = field.trim_start_matches('{').trim_end_matches('}');
                format!("<TextSymbolizer><Label><ogc:PropertyName>{}</ogc:PropertyName></Label><Font><CssParameter name=\"font-size\">11</CssParameter></Font><Fill><CssParameter name=\"fill\">#222222</CssParameter></Fill></TextSymbolizer>", xml_escape(clean))
            }
            _ => continue,
        };
        rules.push_str(&format!("<Rule><Name>{}</Name>{sym}</Rule>", xml_escape(id)));
    }
    if rules.is_empty() {
        return Err("No supported layers found in MBStyle JSON".into());
    }
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<StyledLayerDescriptor version="1.0.0" xmlns="http://www.opengis.net/sld" xmlns:ogc="http://www.opengis.net/ogc">
  <NamedLayer><Name>{0}</Name><UserStyle><Title>{0}</Title><FeatureTypeStyle>{1}</FeatureTypeStyle></UserStyle></NamedLayer>
</StyledLayerDescriptor>"#,
        xml_escape(name),
        rules
    ))
}

pub fn style_def_to_summary_json(def: &StyleDef) -> serde_json::Value {
    let rules: Vec<serde_json::Value> = def
        .rules
        .iter()
        .map(|r| {
            let syms: Vec<&str> = r
                .symbolizers
                .iter()
                .map(|s| match s {
                    Symbolizer::Point(_) => "PointSymbolizer",
                    Symbolizer::Line(_) => "LineSymbolizer",
                    Symbolizer::Polygon(_) => "PolygonSymbolizer",
                    Symbolizer::Text(_) => "TextSymbolizer",
                    Symbolizer::Raster(_) => "RasterSymbolizer",
                })
                .collect();
            serde_json::json!({
                "name": r.name,
                "title": r.title,
                "minScale": r.min_scale,
                "maxScale": r.max_scale,
                "isElse": r.is_else,
                "symbolizers": syms,
            })
        })
        .collect();
    serde_json::json!({
        "name": def.name,
        "title": def.title,
        "rules": rules,
    })
}
