pub mod converters;
pub mod renderer;
pub mod sld;

pub use converters::{convert_css_to_sld, convert_mbstyle_to_sld, style_def_to_summary_json};
pub use renderer::{
    encode_image, render_features_svg, render_legend_graphic, MapCanvas, OutputImageFormat,
};
pub use sld::{
    parse_sld, validate_style, ColorMapEntry, ColorMapType, FillDef, GraphicDef, LineSymbolizer,
    MarkKind, PointSymbolizer, PolygonSymbolizer, RasterSymbolizer, Rgba, RuleDef, StrokeDef,
    StyleDef, Symbolizer, TextSymbolizer,
};

use thiserror::Error;

#[derive(Error, Debug)]
pub enum StyleError {
    #[error("Style parse error: {0}")]
    Parse(String),
    #[error("Render error: {0}")]
    Render(String),
}

pub type StyleResult<T> = Result<T, StyleError>;
