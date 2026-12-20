use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use dashmap::DashMap;
use rgs_core::xml_util::xml_escape;
use rgs_core::{
    BoundingBox, Catalog, ChangeLog, CoverageInfo, CrsRegistry, FeatureCollection, FeatureTypeInfo,
    LayerInfo, LayerType, LogBuffer, RasterData, RequestStats,
};
use rgs_security::{AuthContext, SecurityManager};
use rgs_store::{QueryOptions, StoreManager};
use rgs_style::{parse_sld, StyleDef};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum OwsError {
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    Internal(String),
}

pub struct StoredQuery {
    pub id: String,
    pub description: String,
    pub query_xml: String,
}

pub struct AppServices {
    pub catalog: Arc<Catalog>,
    pub security: Arc<SecurityManager>,
    pub stores: Arc<StoreManager>,
    pub crs: Arc<CrsRegistry>,
    pub logs: Arc<LogBuffer>,
    pub stats: Arc<RequestStats>,
    pub audit: Arc<ChangeLog>,
    pub cache_dir: PathBuf,
    pub context_path: String,
    pub stored_queries: DashMap<String, StoredQuery>,
    pub style_cache: DashMap<String, (u64, Arc<StyleDef>)>,
    pub wms_caps_cache: DashMap<String, (u64, String)>,
}

impl AppServices {
    pub fn new(
        catalog: Arc<Catalog>,
        security: Arc<SecurityManager>,
        stores: Arc<StoreManager>,
        crs: Arc<CrsRegistry>,
        logs: Arc<LogBuffer>,
        stats: Arc<RequestStats>,
        cache_dir: PathBuf,
        context_path: String,
    ) -> Self {
        let audit_path = catalog.data_dir.join("audit_history.json");
        let audit = Arc::new(ChangeLog::new(250, Some(audit_path)));
        let sq = DashMap::new();
        sq.insert(
            "urn:ogc:def:query:OGC-WFS::GetFeatureById".to_string(),
            StoredQuery {
                id: "urn:ogc:def:query:OGC-WFS::GetFeatureById".to_string(),
                description: "Returns a single feature by its ID".to_string(),
                query_xml: String::new(),
            },
        );
        Self {
            catalog,
            security,
            stores,
            crs,
            logs,
            stats,
            audit,
            cache_dir,
            context_path,
            stored_queries: sq,
            style_cache: DashMap::new(),
            wms_caps_cache: DashMap::new(),
        }
    }

    /// Resolves the active URL path prefix for reverse-proxy deployments (e.g. `""` at root, or `"/mymapservice"`).
    /// Priority: path in `global.proxy_base_url` > `X-Forwarded-Prefix` header > configured `APP_CONTEXT_PATH`.
    pub fn effective_prefix(&self, headers: &axum::http::HeaderMap) -> String {
        if let Some(p) = self.catalog.read(|d| d.global.proxy_base_url.clone()) {
            let trimmed = p.trim();
            if !trimmed.is_empty() {
                if let Some(after_scheme) = trimmed.strip_prefix("http://").or_else(|| trimmed.strip_prefix("https://")) {
                    let path_part = after_scheme.find('/').map(|i| &after_scheme[i..]).unwrap_or("");
                    return normalize_prefix(path_part);
                }
                return normalize_prefix(trimmed);
            }
        }
        if let Some(xfp) = headers.get("x-forwarded-prefix").and_then(|v| v.to_str().ok()) {
            let first = xfp.split(',').next().unwrap_or("").trim();
            if !first.is_empty() {
                return normalize_prefix(first);
            }
        }
        normalize_prefix(&self.context_path)
    }

    pub fn base_url(&self, headers: &axum::http::HeaderMap) -> String {
        if let Some(p) = self.catalog.read(|d| d.global.proxy_base_url.clone()) {
            let trimmed = p.trim().trim_end_matches('/');
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                return trimmed.to_string();
            }
        }
        let proto = headers
            .get("x-forwarded-proto")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("http");
        let host = headers
            .get("x-forwarded-host")
            .or_else(|| headers.get(axum::http::header::HOST))
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(',').next())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("localhost:18080");
        format!("{proto}://{host}{}", self.effective_prefix(headers))
    }

    pub fn authenticate(&self, headers: &axum::http::HeaderMap, params: &BTreeMap<String, String>) -> AuthContext {
        let ak = query_param(params, "authkey");
        self.security.authenticate_request(headers, ak)
    }

    pub fn resolve_layer(&self, ws_hint: Option<&str>, name: &str) -> Option<LayerInfo> {
        if let Some(ws) = ws_hint {
            if !name.contains(':') {
                if let Some(l) = self.catalog.find_layer(&format!("{ws}:{name}")) {
                    return Some(l);
                }
            }
        }
        self.catalog.find_layer(name)
    }

    pub fn resolve_feature_type(&self, layer: &LayerInfo) -> Option<FeatureTypeInfo> {
        self.catalog.read(|d| d.feature_types.get(&layer.prefixed_name()).cloned())
    }

    pub fn resolve_coverage(&self, layer: &LayerInfo) -> Option<CoverageInfo> {
        self.catalog.read(|d| d.coverages.get(&layer.prefixed_name()).cloned())
    }

    pub fn layer_bbox_in_crs(&self, layer: &LayerInfo, target_crs: &str) -> BoundingBox {
        let bb = match layer.layer_type {
            LayerType::Vector => self
                .resolve_feature_type(layer)
                .map(|f| f.lat_lon_bbox)
                .unwrap_or_default(),
            LayerType::Raster => self
                .resolve_coverage(layer)
                .map(|c| c.lat_lon_bbox)
                .unwrap_or_default(),
            _ => BoundingBox::default(),
        };
        self.crs.transform_bbox(&bb, target_crs).unwrap_or(bb)
    }

    pub fn resolve_style_def(&self, style_name: &str, layer_type: LayerType, geom_type: &str) -> StyleDef {
        (*self.resolve_style_def_arc(style_name, layer_type, geom_type)).clone()
    }

    pub fn resolve_style_def_arc(&self, style_name: &str, layer_type: LayerType, geom_type: &str) -> Arc<StyleDef> {
        let rev = self.catalog.revision();
        let trimmed = style_name.trim();
        if !trimmed.is_empty() {
            if let Some(hit) = self.style_cache.get(trimmed) {
                if hit.0 == rev {
                    return hit.1.clone();
                }
            }
            if let Ok((info, content)) = self.catalog.read_style_content(trimmed) {
                let sld_str = match info.format {
                    rgs_core::StyleFormat::Sld => content,
                    rgs_core::StyleFormat::Css => rgs_style::convert_css_to_sld(&info.name, &content),
                    rgs_core::StyleFormat::MbStyle => rgs_style::convert_mbstyle_to_sld(&info.name, &content).unwrap_or_default(),
                };
                if let Ok(def) = parse_sld(&sld_str) {
                    let arc = Arc::new(def);
                    self.style_cache.insert(trimmed.to_string(), (rev, arc.clone()));
                    return arc;
                }
            }
        }
        Arc::new(match layer_type {
            LayerType::Raster => StyleDef::default_raster(),
            _ => {
                let gt = geom_type.to_lowercase();
                if gt.contains("point") {
                    StyleDef::default_point()
                } else if gt.contains("line") {
                    StyleDef::default_line()
                } else {
                    StyleDef::default_polygon()
                }
            }
        })
    }

    pub async fn query_vector_layer(
        &self,
        layer: &LayerInfo,
        opts: &QueryOptions,
    ) -> Result<FeatureCollection, OwsError> {
        let ft = self
            .resolve_feature_type(layer)
            .ok_or_else(|| OwsError::NotFound(format!("FeatureType for '{}'", layer.prefixed_name())))?;
        let ds = self
            .catalog
            .read(|d| d.data_stores.get(&format!("{}:{}", ft.workspace, ft.store)).cloned())
            .ok_or_else(|| OwsError::NotFound(format!("DataStore '{}' not found", ft.store)))?;
        let store = self
            .stores
            .get_vector_store(&ds)
            .await
            .map_err(|e| OwsError::Internal(e.to_string()))?;

        // Merge layer-level CQL filter if configured
        let mut merged = opts.clone();
        if let Some(layer_cql) = &ft.cql_filter {
            if let Ok(lf) = rgs_core::parse_cql(layer_cql) {
                merged.filter = Some(match merged.filter {
                    Some(f) => rgs_core::Filter::And(Box::new(lf), Box::new(f)),
                    None => lf,
                });
            }
        }
        if merged.max_features.is_none() && ft.max_features > 0 {
            merged.max_features = Some(ft.max_features as usize);
        }
        store
            .query(&ft.native_name, &merged)
            .await
            .map_err(|e| OwsError::Internal(e.to_string()))
    }

    pub async fn query_vector_layer_arc(
        &self,
        layer: &LayerInfo,
        opts: &QueryOptions,
    ) -> Result<(rgs_core::FeatureSchema, Vec<Arc<rgs_core::Feature>>), OwsError> {
        let ft = self
            .resolve_feature_type(layer)
            .ok_or_else(|| OwsError::NotFound(format!("FeatureType for '{}'", layer.prefixed_name())))?;
        let ds = self
            .catalog
            .read(|d| d.data_stores.get(&format!("{}:{}", ft.workspace, ft.store)).cloned())
            .ok_or_else(|| OwsError::NotFound(format!("DataStore '{}' not found", ft.store)))?;
        let store = self
            .stores
            .get_vector_store(&ds)
            .await
            .map_err(|e| OwsError::Internal(e.to_string()))?;

        let mut merged = opts.clone();
        if let Some(layer_cql) = &ft.cql_filter {
            if let Ok(lf) = rgs_core::parse_cql(layer_cql) {
                merged.filter = Some(match merged.filter {
                    Some(f) => rgs_core::Filter::And(Box::new(lf), Box::new(f)),
                    None => lf,
                });
            }
        }
        if merged.max_features.is_none() && ft.max_features > 0 {
            merged.max_features = Some(ft.max_features as usize);
        }
        store
            .query_arc(&ft.native_name, &merged)
            .await
            .map_err(|e| OwsError::Internal(e.to_string()))
    }

    pub async fn read_raster_layer(
        &self,
        layer: &LayerInfo,
        target_bbox: Option<&BoundingBox>,
    ) -> Result<RasterData, OwsError> {
        Ok((*self.read_raster_layer_arc(layer, target_bbox).await?).clone())
    }

    pub async fn read_raster_layer_arc(
        &self,
        layer: &LayerInfo,
        target_bbox: Option<&BoundingBox>,
    ) -> Result<Arc<RasterData>, OwsError> {
        let cov = self
            .resolve_coverage(layer)
            .ok_or_else(|| OwsError::NotFound(format!("Coverage for '{}'", layer.prefixed_name())))?;
        let cs = self
            .catalog
            .read(|d| d.coverage_stores.get(&format!("{}:{}", cov.workspace, cov.store)).cloned())
            .ok_or_else(|| OwsError::NotFound(format!("CoverageStore '{}' not found", cov.store)))?;
        let store = self
            .stores
            .get_raster_store(&cs)
            .await
            .map_err(|e| OwsError::Internal(e.to_string()))?;
        let native_bb = if let Some(bb) = target_bbox {
            let store_crs = store
                .metadata()
                .await
                .map(|(_, c, _, _, _)| c)
                .unwrap_or_else(|_| cov.srs.clone());
            let norm_dst = CrsRegistry::normalize_code(&store_crs);
            let norm_src = CrsRegistry::normalize_code(&bb.crs);
            if norm_src != norm_dst {
                self.crs.transform_bbox(bb, &norm_dst).ok()
            } else {
                Some(bb.clone())
            }
        } else {
            None
        };
        store
            .read_raster_arc(native_bb.as_ref())
            .await
            .map_err(|e| OwsError::Internal(e.to_string()))
    }
}

pub fn normalize_prefix(raw: &str) -> String {
    let s = raw.trim().trim_end_matches('/');
    if s.is_empty() || s == "/" || s.contains("..") {
        return String::new();
    }
    let clean = s.trim_start_matches('/');
    if clean.is_empty() {
        String::new()
    } else {
        format!("/{clean}")
    }
}

/// Rewrites internal root-relative app URLs in HTML/inline JS to include a reverse-proxy prefix.
/// Zero allocation when `prefix` is empty.
pub fn rewrite_html_prefix(html: &str, prefix: &str) -> String {
    let p = normalize_prefix(prefix);
    if p.is_empty() {
        return html.to_string();
    }
    const ROOTS: &[&str] = &[
        "/web/",
        "/web\"",
        "/web'",
        "/wms",
        "/wfs",
        "/wcs",
        "/ows",
        "/csw",
        "/wps",
        "/gwc/",
        "/ogc",
        "/rest/",
        "/rest\"",
        "/j_spring_security_",
        "/healthz",
        "/readyz",
        "/metrics",
        "/favicon.ico",
    ];
    let mut out = html.to_string();
    for lead in ["href=\"", "src=\"", "action=\"", "url: '", "fetch('", "fetch(`", "`", "value=\""] {
        for root in ROOTS {
            let needle = format!("{lead}{root}");
            if out.contains(&needle) {
                let already = format!("{lead}{p}{root}");
                let repl = format!("{lead}{p}{root}");
                if !out.contains(&already) {
                    out = out.replace(&needle, &repl);
                } else {
                    // Replace only unprefixed occurrences
                    let sentinel = "\u{0000}__RGS_PFX__\u{0000}";
                    let tmp = out.replace(&already, sentinel);
                    out = tmp.replace(&needle, &repl).replace(sentinel, &already);
                }
            }
        }
    }
    out
}

pub fn query_param<'a>(params: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    let kl = key.to_lowercase();
    params
        .iter()
        .find(|(k, _)| k.to_lowercase() == kl)
        .map(|(_, v)| v.as_str())
}

pub fn parse_bbox_kvp(raw: &str, crs: &str, swap_lat_lon: bool) -> Option<BoundingBox> {
    let parts: Vec<&str> = raw.split(',').map(|s| s.trim()).collect();
    if parts.len() < 4 {
        return None;
    }
    let a: f64 = parts[0].parse().ok()?;
    let b: f64 = parts[1].parse().ok()?;
    let c: f64 = parts[2].parse().ok()?;
    let d: f64 = parts[3].parse().ok()?;
    let effective_crs = parts.get(4).copied().filter(|s| !s.is_empty()).unwrap_or(crs);
    if swap_lat_lon {
        Some(BoundingBox::new(b, a, d, c, effective_crs))
    } else {
        Some(BoundingBox::new(a, b, c, d, effective_crs))
    }
}

pub fn ows_exception_xml(version: &str, code: &str, locator: &str, message: &str) -> String {
    if version == "1.1.1" {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<ServiceExceptionReport version="1.1.1">
  <ServiceException code="{}" locator="{}">{}</ServiceException>
</ServiceExceptionReport>"#,
            xml_escape(code),
            xml_escape(locator),
            xml_escape(message)
        )
    } else {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<ows:ExceptionReport xmlns:ows="http://www.opengis.net/ows/1.1" version="{}" xml:lang="en">
  <ows:Exception exceptionCode="{}" locator="{}">
    <ows:ExceptionText>{}</ows:ExceptionText>
  </ows:Exception>
</ows:ExceptionReport>"#,
            xml_escape(version),
            xml_escape(code),
            xml_escape(locator),
            xml_escape(message)
        )
    }
}

pub fn xml_error(status: StatusCode, version: &str, code: &str, locator: &str, msg: &str) -> Response {
    (
        status,
        [(axum::http::header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        ows_exception_xml(version, code, locator, msg),
    )
        .into_response()
}
