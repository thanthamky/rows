use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

pub fn new_id(prefix: &str) -> String {
    format!("{}-{}", prefix, Uuid::new_v4().simple())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoundingBox {
    pub minx: f64,
    pub miny: f64,
    pub maxx: f64,
    pub maxy: f64,
    #[serde(default = "default_crs")]
    pub crs: String,
}

fn default_crs() -> String {
    "EPSG:4326".to_string()
}

impl Default for BoundingBox {
    fn default() -> Self {
        Self {
            minx: -180.0,
            miny: -90.0,
            maxx: 180.0,
            maxy: 90.0,
            crs: "EPSG:4326".to_string(),
        }
    }
}

impl BoundingBox {
    pub fn new(minx: f64, miny: f64, maxx: f64, maxy: f64, crs: impl Into<String>) -> Self {
        Self {
            minx,
            miny,
            maxx,
            maxy,
            crs: crs.into(),
        }
    }

    pub fn width(&self) -> f64 {
        (self.maxx - self.minx).max(0.0)
    }

    pub fn height(&self) -> f64 {
        (self.maxy - self.miny).max(0.0)
    }

    pub fn intersects(&self, other: &BoundingBox) -> bool {
        self.minx <= other.maxx
            && self.maxx >= other.minx
            && self.miny <= other.maxy
            && self.maxy >= other.miny
    }

    pub fn union(&self, other: &BoundingBox) -> BoundingBox {
        BoundingBox {
            minx: self.minx.min(other.minx),
            miny: self.miny.min(other.miny),
            maxx: self.maxx.max(other.maxx),
            maxy: self.maxy.max(other.maxy),
            crs: self.crs.clone(),
        }
    }

    pub fn is_valid(&self) -> bool {
        self.minx.is_finite()
            && self.miny.is_finite()
            && self.maxx.is_finite()
            && self.maxy.is_finite()
            && self.maxx >= self.minx
            && self.maxy >= self.miny
    }

    pub fn to_geo_rect(&self) -> geo_types::Rect<f64> {
        geo_types::Rect::new(
            geo_types::Coord {
                x: self.minx,
                y: self.miny,
            },
            geo_types::Coord {
                x: self.maxx,
                y: self.maxy,
            },
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub isolated: bool,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub date_created: Option<String>,
    #[serde(default)]
    pub date_modified: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NamespaceInfo {
    pub id: String,
    pub prefix: String,
    pub uri: String,
    #[serde(default)]
    pub isolated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StoreKind {
    DataStore,
    CoverageStore,
    WmsStore,
    WmtsStore,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataStoreInfo {
    pub id: String,
    pub name: String,
    pub workspace: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "type")]
    pub store_type: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub connection_parameters: BTreeMap<String, String>,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoverageStoreInfo {
    pub id: String,
    pub name: String,
    pub workspace: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "type")]
    pub store_type: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub url: String,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WmsStoreInfo {
    pub id: String,
    pub name: String,
    pub workspace: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub capabilities_url: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default = "default_max_conns")]
    pub max_connections: u32,
    #[serde(default = "default_timeout")]
    pub read_timeout: u32,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

fn default_max_conns() -> u32 {
    6
}
fn default_timeout() -> u32 {
    60
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProjectionPolicy {
    #[default]
    ForceDeclared,
    ReprojectToDeclared,
    None,
}

impl ProjectionPolicy {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProjectionPolicy::ForceDeclared => "FORCE_DECLARED",
            ProjectionPolicy::ReprojectToDeclared => "REPROJECT_TO_DECLARED",
            ProjectionPolicy::None => "NONE",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_uppercase().as_str() {
            "REPROJECT_TO_DECLARED" => ProjectionPolicy::ReprojectToDeclared,
            "NONE" => ProjectionPolicy::None,
            _ => ProjectionPolicy::ForceDeclared,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttributeTypeInfo {
    pub name: String,
    #[serde(default)]
    pub min_occurs: u32,
    #[serde(default = "default_one")]
    pub max_occurs: u32,
    #[serde(default = "default_true")]
    pub nillable: bool,
    #[serde(default)]
    pub binding: Option<String>,
}

fn default_one() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureTypeInfo {
    pub id: String,
    pub name: String,
    pub native_name: String,
    pub workspace: String,
    pub store: String,
    #[serde(default)]
    pub namespace_id: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub abstract_text: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub native_crs: Option<String>,
    #[serde(default = "default_crs")]
    pub srs: String,
    #[serde(default)]
    pub native_bbox: BoundingBox,
    #[serde(default)]
    pub lat_lon_bbox: BoundingBox,
    #[serde(default)]
    pub projection_policy: ProjectionPolicy,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub advertised: bool,
    #[serde(default)]
    pub max_features: u64,
    #[serde(default)]
    pub num_decimals: u32,
    #[serde(default)]
    pub cql_filter: Option<String>,
    #[serde(default)]
    pub attributes: Vec<AttributeTypeInfo>,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
    #[serde(default)]
    pub sql_view: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoverageInfo {
    pub id: String,
    pub name: String,
    pub native_name: String,
    pub workspace: String,
    pub store: String,
    #[serde(default)]
    pub namespace_id: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub abstract_text: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub native_crs: Option<String>,
    #[serde(default = "default_crs")]
    pub srs: String,
    #[serde(default)]
    pub native_bbox: BoundingBox,
    #[serde(default)]
    pub lat_lon_bbox: BoundingBox,
    #[serde(default)]
    pub native_format: String,
    #[serde(default)]
    pub supported_formats: Vec<String>,
    #[serde(default)]
    pub default_interpolation: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub advertised: bool,
    #[serde(default)]
    pub grid_width: u32,
    #[serde(default)]
    pub grid_height: u32,
    #[serde(default)]
    pub bands: u32,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WmsLayerInfo {
    pub id: String,
    pub name: String,
    pub native_name: String,
    pub workspace: String,
    pub store: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub abstract_text: String,
    #[serde(default = "default_crs")]
    pub srs: String,
    #[serde(default)]
    pub native_bbox: BoundingBox,
    #[serde(default)]
    pub lat_lon_bbox: BoundingBox,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub advertised: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum LayerType {
    #[default]
    Vector,
    Raster,
    Wms,
    Wmts,
}

impl LayerType {
    pub fn as_str(&self) -> &'static str {
        match self {
            LayerType::Vector => "VECTOR",
            LayerType::Raster => "RASTER",
            LayerType::Wms => "WMS",
            LayerType::Wmts => "WMTS",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_uppercase().as_str() {
            "RASTER" => LayerType::Raster,
            "WMS" => LayerType::Wms,
            "WMTS" => LayerType::Wmts,
            _ => LayerType::Vector,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerInfo {
    pub id: String,
    pub name: String,
    pub workspace: String,
    pub layer_type: LayerType,
    pub resource_id: String,
    pub resource_name: String,
    pub default_style: String,
    #[serde(default)]
    pub styles: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub advertised: bool,
    #[serde(default = "default_true")]
    pub queryable: bool,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub attribution_title: Option<String>,
    #[serde(default)]
    pub attribution_href: Option<String>,
    #[serde(default)]
    pub gwc_enabled: bool,
    #[serde(default = "default_gridsets")]
    pub gwc_gridsets: Vec<String>,
    #[serde(default = "default_tile_formats")]
    pub gwc_formats: Vec<String>,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

fn default_gridsets() -> Vec<String> {
    vec!["EPSG:4326".to_string(), "EPSG:900913".to_string()]
}

fn default_tile_formats() -> Vec<String> {
    vec![
        "image/png".to_string(),
        "image/jpeg".to_string(),
        "application/vnd.mapbox-vector-tile".to_string(),
    ]
}

impl LayerInfo {
    pub fn prefixed_name(&self) -> String {
        format!("{}:{}", self.workspace, self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LayerGroupMode {
    #[default]
    Single,
    OpaqueContainer,
    Named,
    Container,
    Eo,
}

impl LayerGroupMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            LayerGroupMode::Single => "SINGLE",
            LayerGroupMode::OpaqueContainer => "OPAQUE_CONTAINER",
            LayerGroupMode::Named => "NAMED",
            LayerGroupMode::Container => "CONTAINER",
            LayerGroupMode::Eo => "EO",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_uppercase().as_str() {
            "OPAQUE_CONTAINER" => LayerGroupMode::OpaqueContainer,
            "NAMED" => LayerGroupMode::Named,
            "CONTAINER" => LayerGroupMode::Container,
            "EO" => LayerGroupMode::Eo,
            _ => LayerGroupMode::Single,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerGroupEntry {
    pub layer_name: String, // e.g. "topp:states"
    #[serde(default)]
    pub style_name: Option<String>,
    #[serde(default)]
    pub is_group: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerGroupInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub workspace: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub abstract_text: String,
    #[serde(default)]
    pub mode: LayerGroupMode,
    #[serde(default = "default_true")]
    pub query_disabled: bool,
    #[serde(default)]
    pub publishables: Vec<LayerGroupEntry>,
    #[serde(default)]
    pub bounds: BoundingBox,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub advertised: bool,
}

impl LayerGroupInfo {
    pub fn prefixed_name(&self) -> String {
        match &self.workspace {
            Some(ws) if !ws.is_empty() => format!("{}:{}", ws, self.name),
            _ => self.name.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum StyleFormat {
    #[default]
    Sld,
    Css,
    MbStyle,
}

impl StyleFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            StyleFormat::Sld => "sld",
            StyleFormat::Css => "css",
            StyleFormat::MbStyle => "mbstyle",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "css" => StyleFormat::Css,
            "mbstyle" | "mapbox" => StyleFormat::MbStyle,
            _ => StyleFormat::Sld,
        }
    }

    pub fn extension(&self) -> &'static str {
        match self {
            StyleFormat::Sld => "sld",
            StyleFormat::Css => "css",
            StyleFormat::MbStyle => "json",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StyleInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub workspace: Option<String>,
    pub filename: String,
    #[serde(default)]
    pub format: StyleFormat,
    #[serde(default = "default_sld_version")]
    pub language_version: String,
    #[serde(default)]
    pub legend_url: Option<String>,
}

fn default_sld_version() -> String {
    "1.0.0".to_string()
}

impl StyleInfo {
    pub fn prefixed_name(&self) -> String {
        match &self.workspace {
            Some(ws) if !ws.is_empty() => format!("{}:{}", ws, self.name),
            _ => self.name.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContactInfo {
    pub contact_person: String,
    pub contact_organization: String,
    pub contact_position: String,
    pub address_type: String,
    pub address_city: String,
    pub address_state: String,
    pub address_country: String,
    pub contact_email: String,
    pub online_resource: String,
    pub welcome: String,
}

impl Default for ContactInfo {
    fn default() -> Self {
        Self {
            contact_person: "Claudius Ptolomaeus".to_string(),
            contact_organization: "OSGeo".to_string(),
            contact_position: "Chief Geographer".to_string(),
            address_type: "Work".to_string(),
            address_city: "Alexandria".to_string(),
            address_state: "Egypt".to_string(),
            address_country: "Roman Empire".to_string(),
            contact_email: "admin@rustgeoserver.local".to_string(),
            online_resource: "https://geoserver.org".to_string(),
            welcome: "Designed for interoperability, ROWS (Rust OGC Web Service) publishes data from any major spatial data source using open standards.".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GlobalSettings {
    pub contact: ContactInfo,
    pub charset: String,
    pub num_decimals: u32,
    pub online_resource: String,
    pub proxy_base_url: Option<String>,
    pub verbose: bool,
    pub verbose_exceptions: bool,
    pub update_sequence: u64,
    pub global_services: bool,
    pub local_workspace_includes_prefix: bool,
    pub feature_type_cache_size: usize,
    pub log_requests_enabled: bool,
    pub logging_profile: String,
    pub tile_threads: usize,
    pub memory_capacity_pct: f64,
    pub max_rendering_time_sec: u64,
    pub max_request_memory_kb: u64,
    pub web_ui_mode: String,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            contact: ContactInfo::default(),
            charset: "UTF-8".to_string(),
            num_decimals: 8,
            online_resource: "https://geoserver.org".to_string(),
            proxy_base_url: None,
            verbose: false,
            verbose_exceptions: false,
            update_sequence: 1,
            global_services: true,
            local_workspace_includes_prefix: false,
            feature_type_cache_size: 1000,
            log_requests_enabled: true,
            logging_profile: "DEFAULT_LOGGING".to_string(),
            tile_threads: 8,
            memory_capacity_pct: 0.5,
            max_rendering_time_sec: 60,
            max_request_memory_kb: 65536,
            web_ui_mode: "DEFAULT".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceInfo {
    pub id: String,
    pub name: String,
    pub title: String,
    pub abstract_text: String,
    pub maintainer: String,
    pub online_resource: String,
    pub access_constraints: String,
    pub fees: String,
    pub keywords: Vec<String>,
    pub versions: Vec<String>,
    pub enabled: bool,
    pub cite_compliant: bool,
    pub verbose: bool,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

impl ServiceInfo {
    pub fn default_wms() -> Self {
        Self {
            id: "wms".to_string(),
            name: "WMS".to_string(),
            title: "ROWS Web Map Service".to_string(),
            abstract_text: "Georeferenced map images generated from vector data, raster data, and imagery.".to_string(),
            maintainer: "https://geoserver.org/comm".to_string(),
            online_resource: "https://geoserver.org".to_string(),
            access_constraints: "NONE".to_string(),
            fees: "NONE".to_string(),
            keywords: vec!["MAP".into(), "WMS".into(), "GEOSERVER".into(), "RUST".into()],
            versions: vec!["1.1.1".into(), "1.3.0".into()],
            enabled: true,
            cite_compliant: false,
            verbose: false,
            metadata: BTreeMap::from([
                ("maxBuffer".into(), "25".into()),
                ("maxRequestMemory".into(), "65536".into()),
                ("maxRenderingTime".into(), "60".into()),
                ("maxRenderingErrors".into(), "1000".into()),
                ("interpolation".into(), "Nearest".into()),
                ("svgAntiAlias".into(), "true".into()),
                ("rootLayerInCapabilities".into(), "true".into()),
            ]),
        }
    }

    pub fn default_wfs() -> Self {
        Self {
            id: "wfs".to_string(),
            name: "WFS".to_string(),
            title: "ROWS Web Feature Service".to_string(),
            abstract_text: "Vector data published as geospatial features with full transactional support.".to_string(),
            maintainer: "https://geoserver.org/comm".to_string(),
            online_resource: "https://geoserver.org".to_string(),
            access_constraints: "NONE".to_string(),
            fees: "NONE".to_string(),
            keywords: vec!["VECTOR".into(), "WFS".into(), "GEOSERVER".into(), "RUST".into()],
            versions: vec!["1.0.0".into(), "1.1.0".into(), "2.0.0".into()],
            enabled: true,
            cite_compliant: false,
            verbose: false,
            metadata: BTreeMap::from([
                ("serviceLevel".into(), "COMPLETE".into()),
                ("maxFeatures".into(), "100000".into()),
                ("featureBounding".into(), "false".into()),
            ]),
        }
    }

    pub fn default_wcs() -> Self {
        Self {
            id: "wcs".to_string(),
            name: "WCS".to_string(),
            title: "ROWS Web Coverage Service".to_string(),
            abstract_text: "Direct access to referenced raster data and imagery.".to_string(),
            maintainer: "https://geoserver.org/comm".to_string(),
            online_resource: "https://geoserver.org".to_string(),
            access_constraints: "NONE".to_string(),
            fees: "NONE".to_string(),
            keywords: vec!["RASTER".into(), "IMAGERY".into(), "WCS".into(), "GEOSERVER".into()],
            versions: vec!["1.0.0".into(), "1.1.1".into(), "2.0.1".into()],
            enabled: true,
            cite_compliant: false,
            verbose: false,
            metadata: BTreeMap::new(),
        }
    }

    pub fn default_wmts() -> Self {
        Self {
            id: "wmts".to_string(),
            name: "WMTS".to_string(),
            title: "ROWS Web Map Tile Service".to_string(),
            abstract_text: "Pre-rendered and dynamic map tile sets generated from vector and raster data.".to_string(),
            maintainer: "https://geoserver.org/comm".to_string(),
            online_resource: "https://geoserver.org".to_string(),
            access_constraints: "NONE".to_string(),
            fees: "NONE".to_string(),
            keywords: vec!["TILESET".into(), "WMTS".into(), "GWC".into(), "GEOSERVER".into()],
            versions: vec!["1.0.0".into()],
            enabled: true,
            cite_compliant: false,
            verbose: false,
            metadata: BTreeMap::new(),
        }
    }

    pub fn default_csw() -> Self {
        Self {
            id: "csw".to_string(),
            name: "CSW".to_string(),
            title: "ROWS Catalog Service for the Web".to_string(),
            abstract_text: "ISO/Dublin Core metadata discovery service for published layers.".to_string(),
            maintainer: "https://geoserver.org/comm".to_string(),
            online_resource: "https://geoserver.org".to_string(),
            access_constraints: "NONE".to_string(),
            fees: "NONE".to_string(),
            keywords: vec!["CSW".into(), "CATALOG".into(), "METADATA".into()],
            versions: vec!["2.0.2".into()],
            enabled: true,
            cite_compliant: false,
            verbose: false,
            metadata: BTreeMap::new(),
        }
    }

    pub fn default_wps() -> Self {
        Self {
            id: "wps".to_string(),
            name: "WPS".to_string(),
            title: "ROWS Web Processing Service".to_string(),
            abstract_text: "Geospatial processing service powered by GeoRust.".to_string(),
            maintainer: "https://geoserver.org/comm".to_string(),
            online_resource: "https://geoserver.org".to_string(),
            access_constraints: "NONE".to_string(),
            fees: "NONE".to_string(),
            keywords: vec!["WPS".into(), "PROCESSING".into(), "GEORUST".into()],
            versions: vec!["1.0.0".into()],
            enabled: true,
            cite_compliant: false,
            verbose: false,
            metadata: BTreeMap::new(),
        }
    }

    pub fn default_ogcapi() -> Self {
        Self {
            id: "ogcapi".to_string(),
            name: "OGCAPI".to_string(),
            title: "ROWS OGC APIs".to_string(),
            abstract_text: "Modern RESTful OpenAPI geospatial endpoints: Features, Tiles, Coverages, Maps, and Styles.".to_string(),
            maintainer: "https://geoserver.org/comm".to_string(),
            online_resource: "https://geoserver.org".to_string(),
            access_constraints: "NONE".to_string(),
            fees: "NONE".to_string(),
            keywords: vec!["OGC API".into(), "FEATURES".into(), "TILES".into(), "MAPS".into()],
            versions: vec!["1.0".into()],
            enabled: true,
            cite_compliant: false,
            verbose: false,
            metadata: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServicesConfig {
    pub wms: ServiceInfo,
    pub wfs: ServiceInfo,
    pub wcs: ServiceInfo,
    pub wmts: ServiceInfo,
    pub csw: ServiceInfo,
    pub wps: ServiceInfo,
    pub ogcapi: ServiceInfo,
}

impl Default for ServicesConfig {
    fn default() -> Self {
        Self {
            wms: ServiceInfo::default_wms(),
            wfs: ServiceInfo::default_wfs(),
            wcs: ServiceInfo::default_wcs(),
            wmts: ServiceInfo::default_wmts(),
            csw: ServiceInfo::default_csw(),
            wps: ServiceInfo::default_wps(),
            ogcapi: ServiceInfo::default_ogcapi(),
        }
    }
}
