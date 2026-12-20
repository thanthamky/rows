pub mod catalog;
pub mod crs;
pub mod feature;
pub mod filter;
pub mod logging;
pub mod model;
pub mod xml_util;

pub use catalog::{Catalog, CatalogData};
pub use crs::{CoordTransform, CrsInfo, CrsRegistry};
pub use feature::{
    feature_to_geojson, geometry_bbox, geometry_to_wkt, wkt_to_geometry, AttributeDef,
    AttributeKind, AttributeValue, Feature, FeatureCollection, FeatureSchema, RasterBand,
    RasterData, ResampleMethod, SampleType,
};
pub use filter::{
    evaluate_filter, parse_cql, parse_ogc_xml_filter, to_postgis_where, BinaryOp, Filter,
};
pub use logging::{ChangeEvent, ChangeLog, LogBuffer, LogEntry, RequestStats};
pub use model::*;

use thiserror::Error;

#[derive(Error, Debug)]
pub enum CoreError {
    #[error("Not found: {0}")]
    NotFound(String),
    #[error("Already exists: {0}")]
    AlreadyExists(String),
    #[error("Invalid input: {0}")]
    InvalidInput(String),
    #[error("CRS error: {0}")]
    Crs(String),
    #[error("Filter parse error: {0}")]
    Filter(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("XML error: {0}")]
    Xml(String),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Internal error: {0}")]
    Internal(String),
}

pub type CoreResult<T> = Result<T, CoreError>;
