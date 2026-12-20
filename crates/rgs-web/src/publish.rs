use crate::i18n;
use crate::layout::{admin_required_box, esc, render_layout};
use axum::{
    extract::{Multipart, State},
    http::{header, HeaderMap, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
    Json,
};
use rgs_core::feature::geometry_type_name;
use rgs_core::{
    new_id, AttributeTypeInfo, CoverageInfo, CoverageStoreInfo, CrsRegistry, DataStoreInfo,
    FeatureTypeInfo, LayerInfo, LayerType, ProjectionPolicy, StyleFormat, StyleInfo,
    WorkspaceInfo,
};
use rgs_gwc::GwcManager;
use rgs_ows::AppServices;
use rgs_security::AuthContext;
use rgs_store::QueryOptions;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct PublishOptions {
    pub workspace: String,
    pub new_workspace: String,
    pub name: String,
    pub title: String,
    pub abstract_text: String,
    pub keywords: Vec<String>,
    pub srs_override: Option<String>,
    pub conflict: ConflictPolicy,
    pub publish_wms: bool,
    pub publish_wfs: bool,
    pub publish_ogcapi: bool,
    pub publish_gwc: bool,
    pub style_mode: String, // "auto" | "existing" | "custom"
    pub style_name: String,
    pub custom_fill: String,
    pub custom_stroke: String,
    pub custom_opacity: String,
    pub custom_stroke_width: String,
    pub custom_mark: String,
    pub custom_mark_size: String,
    pub custom_label: String,
    pub auto_preview: bool,
}

impl Default for PublishOptions {
    fn default() -> Self {
        Self {
            workspace: String::new(),
            new_workspace: String::new(),
            name: String::new(),
            title: String::new(),
            abstract_text: String::new(),
            keywords: Vec::new(),
            srs_override: None,
            conflict: ConflictPolicy::Overwrite,
            publish_wms: true,
            publish_wfs: true,
            publish_ogcapi: true,
            publish_gwc: true,
            style_mode: "auto".into(),
            style_name: String::new(),
            custom_fill: "#3b82f6".into(),
            custom_stroke: "#1e3a8a".into(),
            custom_opacity: "0.75".into(),
            custom_stroke_width: "1.5".into(),
            custom_mark: String::new(),
            custom_mark_size: "10".into(),
            custom_label: String::new(),
            auto_preview: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    Overwrite,
    Rename,
    Fail,
}

impl ConflictPolicy {
    fn parse(raw: &str) -> Self {
        match raw.trim().to_lowercase().as_str() {
            "rename" | "auto" => Self::Rename,
            "fail" | "error" => Self::Fail,
            _ => Self::Overwrite,
        }
    }
}

#[derive(Debug, Clone)]
pub struct UploadedFile {
    pub filename: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PublishedLayerSummary {
    pub name: String,
    pub title: String,
    pub layer_type: String,
    pub srs: String,
    pub style: String,
    pub store: String,
    pub store_type: String,
    pub bbox_wgs84: [f64; 4],
    pub native_bbox: [f64; 4],
    pub preview_url: String,
    pub wms_url: String,
    pub wfs_or_wcs_url: String,
    pub ogcapi_url: String,
    pub xyz_url: String,
    pub mvt_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PublishReport {
    pub ok: bool,
    pub workspace: String,
    pub store: String,
    pub store_type: String,
    pub created_workspace: bool,
    pub created_style: Option<String>,
    pub layers: Vec<PublishedLayerSummary>,
    pub warnings: Vec<String>,
    pub redirect_url: Option<String>,
}

#[derive(Debug)]
pub struct PublishError {
    pub status: StatusCode,
    pub message: String,
}

impl PublishError {
    fn bad(msg: impl Into<String>) -> Self {
        Self { status: StatusCode::BAD_REQUEST, message: msg.into() }
    }
    fn conflict(msg: impl Into<String>) -> Self {
        Self { status: StatusCode::CONFLICT, message: msg.into() }
    }
    fn internal(msg: impl Into<String>) -> Self {
        Self { status: StatusCode::INTERNAL_SERVER_ERROR, message: msg.into() }
    }
}

pub fn sanitize_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_us = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_us = false;
        } else if ch == '-' || ch == '_' || ch == ' ' || ch == '.' {
            if !prev_us && !out.is_empty() {
                out.push('_');
                prev_us = true;
            }
        }
    }
    out.trim_matches(|c| c == '_' || c == '-').to_string()
}

pub fn safe_basename(raw: &str) -> Option<String> {
    let normalized = raw.replace('\\', "/");
    let leaf = normalized.rsplit('/').next()?.trim();
    if leaf.is_empty() || leaf == "." || leaf == ".." || leaf.contains('\0') {
        return None;
    }
    if leaf.starts_with("._") || leaf.eq_ignore_ascii_case(".ds_store") || leaf.eq_ignore_ascii_case("thumbs.db") {
        return None;
    }
    let clean: String = leaf
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' '))
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn humanize_stem(stem: &str) -> String {
    stem.replace(['_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn file_ext(p: &Path) -> String {
    p.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase()
}

fn file_stem(p: &Path) -> String {
    p.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("layer")
        .to_string()
}

fn is_tif_ext(ext: &str) -> bool {
    matches!(ext, "tif" | "tiff")
}

fn is_worldimage_ext(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "gif")
}

fn is_sidecar_ext(ext: &str) -> bool {
    matches!(
        ext,
        "dbf" | "shx" | "prj" | "cpg" | "qix" | "sbn" | "sbx" | "tfw" | "tifw" | "tiffw" | "pgw" | "jgw" | "gfw" | "wld" | "aux" | "xml"
    )
}

fn is_vector_ext(ext: &str) -> bool {
    matches!(
        ext,
        "shp" | "geojson" | "json" | "gpkg" | "kml" | "kmz" | "gpx" | "dxf" | "fgb" | "tab" | "csv"
    )
}

fn parse_bool(val: &str) -> bool {
    matches!(val.trim().to_lowercase().as_str(), "1" | "true" | "on" | "yes")
}

async fn parse_multipart(mp: &mut Multipart) -> Result<(PublishOptions, Vec<UploadedFile>), PublishError> {
    let mut raw: BTreeMap<String, String> = BTreeMap::new();
    let mut files: Vec<UploadedFile> = Vec::new();
    while let Some(field) = mp
        .next_field()
        .await
        .map_err(|e| PublishError::bad(format!("Invalid multipart upload: {e}")))?
    {
        let fname = field.file_name().map(|s| s.to_string());
        let name = field.name().unwrap_or("").to_string();
        if name == "files" || name == "file" || fname.is_some() {
            if let Some(orig) = fname {
                if orig.trim().is_empty() {
                    continue;
                }
                let data = field
                    .bytes()
                    .await
                    .map_err(|e| PublishError::bad(format!("Failed reading '{orig}': {e}")))?;
                if data.is_empty() {
                    continue;
                }
                files.push(UploadedFile {
                    filename: orig,
                    bytes: data.to_vec(),
                });
                continue;
            }
        }
        if let Ok(txt) = field.text().await {
            raw.insert(name, txt);
        }
    }

    let opts_present = raw.contains_key("opts_present");
    let flag = |k: &str| -> bool {
        if opts_present {
            raw.get(k).map(|v| parse_bool(v)).unwrap_or(false)
        } else {
            raw.get(k).map(|v| parse_bool(v)).unwrap_or(true)
        }
    };

    let srs_override = raw
        .get("srs")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
        .map(|s| CrsRegistry::normalize_code(&s));

    let keywords = raw
        .get("keywords")
        .map(|s| {
            s.split(',')
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let mut opts = PublishOptions::default();
    opts.workspace = raw.get("workspace").cloned().unwrap_or_default().trim().to_string();
    opts.new_workspace = raw.get("new_workspace").cloned().unwrap_or_default().trim().to_string();
    opts.name = raw.get("name").cloned().unwrap_or_default().trim().to_string();
    opts.title = raw.get("title").cloned().unwrap_or_default().trim().to_string();
    opts.abstract_text = raw.get("abstract_text").cloned().unwrap_or_default().trim().to_string();
    opts.keywords = keywords;
    opts.srs_override = srs_override;
    opts.conflict = ConflictPolicy::parse(raw.get("conflict").map(|s| s.as_str()).unwrap_or("overwrite"));
    opts.publish_wms = flag("publish_wms");
    opts.publish_wfs = flag("publish_wfs");
    opts.publish_ogcapi = flag("publish_ogcapi");
    opts.publish_gwc = flag("publish_gwc");
    opts.style_mode = raw
        .get("style_mode")
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "auto".into());
    opts.style_name = raw.get("style_name").cloned().unwrap_or_default().trim().to_string();
    if let Some(v) = raw.get("custom_fill").filter(|v| !v.trim().is_empty()) {
        opts.custom_fill = v.trim().to_string();
    }
    if let Some(v) = raw.get("custom_stroke").filter(|v| !v.trim().is_empty()) {
        opts.custom_stroke = v.trim().to_string();
    }
    if let Some(v) = raw.get("custom_opacity").filter(|v| !v.trim().is_empty()) {
        opts.custom_opacity = v.trim().to_string();
    }
    if let Some(v) = raw.get("custom_stroke_width").filter(|v| !v.trim().is_empty()) {
        opts.custom_stroke_width = v.trim().to_string();
    }
    opts.custom_mark = raw.get("custom_mark").cloned().unwrap_or_default().trim().to_string();
    if let Some(v) = raw.get("custom_mark_size").filter(|v| !v.trim().is_empty()) {
        opts.custom_mark_size = v.trim().to_string();
    }
    opts.custom_label = raw.get("custom_label").cloned().unwrap_or_default().trim().to_string();
    opts.auto_preview = raw.get("auto_preview").map(|v| parse_bool(v)).unwrap_or(false);

    Ok((opts, files))
}

#[derive(Debug)]
enum StagedKind {
    Vector { store_type: &'static str, target: PathBuf, missing_prj: bool },
    Raster { store_type: &'static str, target: PathBuf },
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                collect_files_recursive(&p, out);
            } else {
                out.push(p);
            }
        }
    }
}

fn stage_files(staging_dir: &Path, files: &[UploadedFile]) -> Result<StagedKind, PublishError> {
    if files.is_empty() {
        return Err(PublishError::bad("Please select at least one spatial file to upload."));
    }
    fs::create_dir_all(staging_dir)
        .map_err(|e| PublishError::internal(format!("Failed creating staging dir: {e}")))?;

    for f in files {
        let Some(base) = safe_basename(&f.filename) else {
            continue;
        };
        let ext = base.rsplit('.').next().unwrap_or("").to_lowercase();
        if ext == "zip" {
            let mut archive = zip::ZipArchive::new(Cursor::new(&f.bytes))
                .map_err(|e| PublishError::bad(format!("Invalid ZIP archive '{base}': {e}")))?;
            for i in 0..archive.len() {
                let mut entry = archive
                    .by_index(i)
                    .map_err(|e| PublishError::bad(format!("Corrupt ZIP entry in '{base}': {e}")))?;
                if entry.is_dir() {
                    continue;
                }
                let Some(enclosed) = entry.enclosed_name().map(|p| p.to_owned()) else {
                    continue;
                };
                if enclosed
                    .components()
                    .any(|c| c.as_os_str().to_string_lossy().eq_ignore_ascii_case("__MACOSX"))
                {
                    continue;
                }
                let Some(name_str) = enclosed.file_name().and_then(|s| s.to_str()).and_then(safe_basename) else {
                    continue;
                };
                let dst = staging_dir.join(name_str);
                let mut buf = Vec::new();
                entry
                    .read_to_end(&mut buf)
                    .map_err(|e| PublishError::bad(format!("Failed extracting ZIP entry: {e}")))?;
                fs::write(&dst, &buf)
                    .map_err(|e| PublishError::internal(format!("Failed writing staged file: {e}")))?;
            }
        } else {
            let dst = staging_dir.join(&base);
            fs::write(&dst, &f.bytes)
                .map_err(|e| PublishError::internal(format!("Failed writing '{base}': {e}")))?;
        }
    }

    let mut staged = Vec::new();
    collect_files_recursive(staging_dir, &mut staged);
    if staged.is_empty() {
        return Err(PublishError::bad("No usable spatial files found in upload."));
    }

    let mut shps = Vec::new();
    let mut tifs = Vec::new();
    let mut gpkgs = Vec::new();
    let mut gjs = Vec::new();
    let mut ascs = Vec::new();
    let mut imgs = Vec::new();
    let mut other_vecs = Vec::new();

    for p in &staged {
        let ext = file_ext(p);
        if ext == "shp" {
            shps.push(p.clone());
        } else if is_tif_ext(&ext) {
            tifs.push(p.clone());
        } else if ext == "gpkg" {
            gpkgs.push(p.clone());
        } else if ext == "geojson" || ext == "json" {
            gjs.push(p.clone());
        } else if ext == "asc" {
            ascs.push(p.clone());
        } else if is_worldimage_ext(&ext) {
            imgs.push(p.clone());
        } else if is_vector_ext(&ext) {
            other_vecs.push(p.clone());
        }
    }

    // Build case-insensitive stem->set(ext) map for sidecar verification.
    let mut sidecars: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for p in &staged {
        let stem_lc = file_stem(p).to_lowercase();
        let ext = file_ext(p);
        sidecars.entry(stem_lc).or_default().insert(ext);
    }

    if !shps.is_empty() {
        // Validate every uploaded .shp has required .dbf and .shx sidecars.
        let mut missing_all = Vec::new();
        let mut any_missing_prj = false;
        for shp in &shps {
            let stem = file_stem(shp);
            let exts = sidecars.get(&stem.to_lowercase());
            let has = |e: &str| exts.map(|s| s.contains(e)).unwrap_or(false);
            let mut missing = Vec::new();
            if !has("dbf") { missing.push(".dbf"); }
            if !has("shx") { missing.push(".shx"); }
            if !has("prj") { any_missing_prj = true; }
            if !missing.is_empty() {
                missing_all.push(format!("'{stem}.shp' is missing {}", missing.join(" and ")));
            }
        }
        if !missing_all.is_empty() {
            return Err(PublishError::bad(format!(
                "Incomplete Shapefile upload: {}. Select .shp, .dbf, .shx (and optionally .prj/.cpg) together or upload a .zip.",
                missing_all.join("; ")
            )));
        }
        let target = if shps.len() == 1 { shps[0].clone() } else { staging_dir.to_path_buf() };
        return Ok(StagedKind::Vector { store_type: "Shapefile", target, missing_prj: any_missing_prj });
    }

    if tifs.len() >= 2 {
        return Ok(StagedKind::Raster { store_type: "ImageMosaic", target: staging_dir.to_path_buf() });
    }
    if tifs.len() == 1 {
        return Ok(StagedKind::Raster { store_type: "GeoTIFF", target: tifs[0].clone() });
    }
    if !gpkgs.is_empty() {
        return Ok(StagedKind::Vector { store_type: "GeoPackage", target: gpkgs[0].clone(), missing_prj: false });
    }
    if !gjs.is_empty() {
        return Ok(StagedKind::Vector { store_type: "GeoJSON", target: gjs[0].clone(), missing_prj: false });
    }
    if !ascs.is_empty() {
        return Ok(StagedKind::Raster { store_type: "ArcGrid", target: ascs[0].clone() });
    }
    if !imgs.is_empty() {
        return Ok(StagedKind::Raster { store_type: "WorldImage", target: imgs[0].clone() });
    }
    if !other_vecs.is_empty() {
        return Ok(StagedKind::Vector { store_type: "GDAL/OGR", target: other_vecs[0].clone(), missing_prj: false });
    }

    let seen: Vec<String> = staged
        .iter()
        .map(|p| file_ext(p))
        .filter(|e| !is_sidecar_ext(e))
        .collect();
    Err(PublishError::bad(format!(
        "Unsupported file type(s): {}. Supported: Shapefile (.shp+.dbf+.shx), GeoZIP (.zip), GeoJSON, GeoPackage (.gpkg), GeoTIFF (.tif/.tiff), ImageMosaic (multiple .tif), WorldImage (.png/.jpg + worldfile), ArcGrid (.asc), KML/GPX/DXF/FGB/TAB/CSV.",
        if seen.is_empty() { "sidecar-only upload".into() } else { seen.join(", ") }
    )))
}

fn auto_style_from_geom(geom_name: Option<&str>) -> &'static str {
    match geom_name.unwrap_or("") {
        "Point" | "MultiPoint" => "point",
        "Line" | "LineString" | "MultiLineString" => "line",
        _ => "polygon",
    }
}

fn build_custom_css(opts: &PublishOptions, geom_name: Option<&str>) -> String {
    let is_point = !opts.custom_mark.is_empty()
        || matches!(geom_name, Some("Point" | "MultiPoint"));
    let is_line = matches!(geom_name, Some("Line" | "LineString" | "MultiLineString"))
        && opts.custom_mark.is_empty();
    let mut css = String::new();
    if is_point {
        let mk = if opts.custom_mark.is_empty() { "circle" } else { opts.custom_mark.as_str() };
        css.push_str(&format!("mark: {mk};\nfill: {};\nmark-size: {};\n", opts.custom_fill, opts.custom_mark_size));
    } else if is_line {
        css.push_str(&format!("stroke: {};\nstroke-width: {};\n", opts.custom_stroke, opts.custom_stroke_width));
    } else {
        css.push_str(&format!(
            "fill: {};\nfill-opacity: {};\nstroke: {};\nstroke-width: {};\n",
            opts.custom_fill, opts.custom_opacity, opts.custom_stroke, opts.custom_stroke_width
        ));
    }
    if !opts.custom_label.is_empty() {
        css.push_str(&format!("label: [{}];\n", opts.custom_label));
    }
    css
}

fn resolve_conflict_name(
    svc: &AppServices,
    ws: &str,
    base: &str,
    policy: ConflictPolicy,
) -> Result<(String, bool), PublishError> {
    let exists = svc.catalog.find_layer(&format!("{ws}:{base}")).is_some();
    if !exists {
        return Ok((base.to_string(), false));
    }
    match policy {
        ConflictPolicy::Overwrite => Ok((base.to_string(), true)),
        ConflictPolicy::Fail => Err(PublishError::conflict(format!(
            "Layer '{ws}:{base}' already exists. Choose a different name or switch Conflict Policy to Overwrite / Auto-Rename."
        ))),
        ConflictPolicy::Rename => {
            for i in 2..=999 {
                let cand = format!("{base}_{i}");
                if svc.catalog.find_layer(&format!("{ws}:{cand}")).is_none() {
                    return Ok((cand, false));
                }
            }
            Err(PublishError::conflict("Could not find a unique layer name."))
        }
    }
}

fn swap_dir_atomic(staging: &Path, final_dir: &Path) -> Result<(), PublishError> {
    if let Some(parent) = final_dir.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| PublishError::internal(format!("Failed creating upload dir: {e}")))?;
    }
    let backup = final_dir.with_file_name(format!(
        ".old-{}",
        uuid::Uuid::new_v4().simple()
    ));
    let had_old = final_dir.exists();
    if had_old {
        fs::rename(final_dir, &backup)
            .map_err(|e| PublishError::internal(format!("Failed rotating existing upload dir: {e}")))?;
    }
    if let Err(e) = fs::rename(staging, final_dir) {
        if had_old {
            let _ = fs::rename(&backup, final_dir);
        }
        return Err(PublishError::internal(format!("Failed committing upload dir: {e}")));
    }
    if had_old {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(())
}

fn make_layer_summary(
    prefix: &str,
    ws: &str,
    layer_name: &str,
    title: &str,
    layer_type: LayerType,
    srs: &str,
    style: &str,
    store: &str,
    store_type: &str,
    native_bbox: &rgs_core::BoundingBox,
    lat_lon_bbox: &rgs_core::BoundingBox,
) -> PublishedLayerSummary {
    let full = format!("{ws}:{layer_name}");
    let enc = percent_encoding::utf8_percent_encode(&full, percent_encoding::NON_ALPHANUMERIC).to_string();
    let enc_s = percent_encoding::utf8_percent_encode(style, percent_encoding::NON_ALPHANUMERIC).to_string();
    let is_ras = layer_type == LayerType::Raster;
    PublishedLayerSummary {
        name: full.clone(),
        title: title.to_string(),
        layer_type: if is_ras { "RASTER".into() } else { "VECTOR".into() },
        srs: srs.to_string(),
        style: style.to_string(),
        store: format!("{ws}:{store}"),
        store_type: store_type.to_string(),
        bbox_wgs84: [lat_lon_bbox.minx, lat_lon_bbox.miny, lat_lon_bbox.maxx, lat_lon_bbox.maxy],
        native_bbox: [native_bbox.minx, native_bbox.miny, native_bbox.maxx, native_bbox.maxy],
        preview_url: format!("{prefix}/web/preview?layer={enc}"),
        wms_url: format!(
            "{prefix}/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS={enc}&STYLES={enc_s}&SRS=EPSG:4326&BBOX={:.6},{:.6},{:.6},{:.6}&WIDTH=768&HEIGHT=512&FORMAT=image/png",
            lat_lon_bbox.minx, lat_lon_bbox.miny, lat_lon_bbox.maxx, lat_lon_bbox.maxy
        ),
        wfs_or_wcs_url: if is_ras {
            format!("{prefix}/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCoverage&coverageId={enc}&format=image/tiff")
        } else {
            format!("{prefix}/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames={enc}&outputFormat=application/json&count=100")
        },
        ogcapi_url: if is_ras {
            format!("{prefix}/ogc/coverages/v1/collections/{enc}")
        } else {
            format!("{prefix}/ogc/features/v1/collections/{enc}/items?f=html")
        },
        xyz_url: format!("{prefix}/gwc/service/xyz/{enc}/{{z}}/{{x}}/{{y}}.png"),
        mvt_url: if is_ras { None } else { Some(format!("{prefix}/gwc/service/xyz/{enc}/{{z}}/{{x}}/{{y}}.pbf")) },
    }
}

pub async fn execute_publish(
    svc: &Arc<AppServices>,
    gwc: &Arc<GwcManager>,
    auth: &AuthContext,
    prefix: &str,
    opts: PublishOptions,
    files: Vec<UploadedFile>,
) -> Result<PublishReport, PublishError> {
    if !opts.publish_wms && !opts.publish_wfs && !opts.publish_ogcapi && !opts.publish_gwc {
        return Err(PublishError::bad("Enable at least one service output (WMS, WFS/WCS, OGC API, or Tile Cache)."));
    }

    // Resolve or create workspace cleanly after staging validation succeeds.
    let (ws_name, creating_ws) = if !opts.new_workspace.is_empty() {
        let slug = sanitize_slug(&opts.new_workspace);
        if slug.is_empty() {
            return Err(PublishError::bad("Invalid new workspace name."));
        }
        let exists = svc.catalog.read(|d| d.workspaces.contains_key(&slug));
        (slug, !exists)
    } else if !opts.workspace.is_empty() {
        let slug = sanitize_slug(&opts.workspace);
        if !svc.catalog.read(|d| d.workspaces.contains_key(&slug)) {
            return Err(PublishError::bad(format!("Workspace '{slug}' does not exist.")));
        }
        (slug, false)
    } else {
        let def = svc
            .catalog
            .default_workspace()
            .map(|w| w.name)
            .ok_or_else(|| PublishError::bad("No workspace configured."))?;
        (def, false)
    };

    let uploads_root = svc.catalog.data_dir.join("data").join("uploads");
    let staging_dir = uploads_root.join(format!(".staging-{}", uuid::Uuid::new_v4().simple()));
    let result = execute_publish_staged(svc, gwc, auth, prefix, &ws_name, creating_ws, opts, &files, &staging_dir).await;
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    result
}

#[allow(clippy::too_many_arguments)]
async fn execute_publish_staged(
    svc: &Arc<AppServices>,
    gwc: &Arc<GwcManager>,
    auth: &AuthContext,
    prefix: &str,
    ws_name: &str,
    creating_ws: bool,
    opts: PublishOptions,
    files: &[UploadedFile],
    staging_dir: &Path,
) -> Result<PublishReport, PublishError> {
    let mut kind = stage_files(staging_dir, files)?;
    let mut warnings: Vec<String> = Vec::new();

    // Determine base store/layer name from user input or primary file stem.
    let primary_stem = match &kind {
        StagedKind::Vector { target, .. } | StagedKind::Raster { target, .. } => {
            if target.is_dir() {
                files
                    .first()
                    .map(|f| file_stem(Path::new(&f.filename)))
                    .unwrap_or_else(|| "mosaic".into())
            } else {
                file_stem(target)
            }
        }
    };
    let raw_slug = if opts.name.is_empty() {
        sanitize_slug(&primary_stem)
    } else {
        sanitize_slug(&opts.name)
    };
    let base_name = if raw_slug.is_empty() {
        return Err(PublishError::bad("Invalid layer name; use letters, digits, '-' or '_'."));
    } else {
        raw_slug
    };

    let (store_name, store_overwrite) = resolve_conflict_name(svc, ws_name, &base_name, opts.conflict)?;
    let final_dir = svc.catalog.data_dir.join("data").join("uploads").join(ws_name).join(&store_name);
    let temp_key = format!("__staging_{}", uuid::Uuid::new_v4().simple());

    let mut svc_meta = BTreeMap::new();
    svc_meta.insert("rgs.publish.wms".into(), opts.publish_wms.to_string());
    svc_meta.insert("rgs.publish.wfs".into(), opts.publish_wfs.to_string());
    svc_meta.insert("rgs.publish.ogcapi".into(), opts.publish_ogcapi.to_string());
    let advertised = opts.publish_wms || opts.publish_wfs || opts.publish_ogcapi;

    let mut created_style: Option<String> = None;
    let mut layers_out: Vec<PublishedLayerSummary> = Vec::new();

    match &mut kind {
        StagedKind::Raster { store_type, target } => {
            // Probe raster in staging; if GeoTIFF fails in pure-Rust reader, try GDAL normalization.
            let mut cs_probe = CoverageStoreInfo {
                id: new_id("CoverageStoreInfoImpl"),
                name: temp_key.clone(),
                workspace: ws_name.to_string(),
                description: "Quick Publish probe".into(),
                store_type: (*store_type).to_string(),
                enabled: true,
                url: target.to_string_lossy().to_string(),
                metadata: BTreeMap::new(),
            };
            let probe_key = format!("{ws_name}:{temp_key}");
            let mut rs = svc.stores.get_raster_store(&cs_probe).await;
            if rs.is_err() && *store_type == "GeoTIFF" {
                let norm = staging_dir.join(format!("{store_name}_normalized.tif"));
                if rgs_store::gdal_fallback::gdal_normalize_geotiff(target.as_path(), &norm).is_ok() {
                    *target = norm;
                    cs_probe.url = target.to_string_lossy().to_string();
                    svc.stores.invalidate(&probe_key);
                    warnings.push("Normalized compressed/exotic GeoTIFF via gdal_translate for fast serving.".into());
                    rs = svc.stores.get_raster_store(&cs_probe).await;
                }
            }
            let rs = rs.map_err(|e| {
                svc.stores.invalidate(&probe_key);
                PublishError::bad(format!("Failed reading raster dataset: {e}"))
            })?;
            let (mut bb, mut srs, w, h, bands) = rs.metadata().await.map_err(|e| {
                svc.stores.invalidate(&probe_key);
                PublishError::bad(format!("Failed inspecting raster metadata: {e}"))
            })?;
            svc.stores.invalidate(&probe_key);

            if let Some(ov) = &opts.srs_override {
                srs = ov.clone();
                bb.crs = ov.clone();
            } else {
                srs = CrsRegistry::normalize_code(&srs);
                bb.crs = srs.clone();
            }
            let ll = svc.crs.transform_bbox(&bb, "EPSG:4326").unwrap_or_else(|_| {
                warnings.push(format!("Could not transform raster bounds from {srs} to EPSG:4326; using raw bounds."));
                bb.clone()
            });

            // Recompute final target path after atomic directory move.
            let rel = target.strip_prefix(staging_dir).unwrap_or(target.as_path()).to_path_buf();
            swap_dir_atomic(staging_dir, &final_dir)?;
            let final_target = if target.is_dir() { final_dir.clone() } else { final_dir.join(rel) };

            if creating_ws {
                let now = chrono::Utc::now().to_rfc3339();
                let ws_info = WorkspaceInfo { id: new_id("WorkspaceInfoImpl"), name: ws_name.to_string(), is_default: false, isolated: false, date_created: Some(now.clone()), date_modified: Some(now) };
                svc.catalog.upsert_workspace(ws_info, Some(format!("http://rustgeoserver.local/{ws_name}")))
                    .map_err(|e| PublishError::internal(e.to_string()))?;
                svc.audit.record(&auth.username, "Workspace", "Created", ws_name, "Created inline via Quick Publish");
            }

            let style_name = match opts.style_mode.as_str() {
                "existing" if !opts.style_name.is_empty() => opts.style_name.clone(),
                _ => "raster".to_string(),
            };

            let cs = CoverageStoreInfo {
                id: new_id("CoverageStoreInfoImpl"),
                name: store_name.clone(),
                workspace: ws_name.to_string(),
                description: opts.abstract_text.clone(),
                store_type: (*store_type).to_string(),
                enabled: true,
                url: final_target.to_string_lossy().to_string(),
                metadata: BTreeMap::new(),
            };
            svc.catalog.upsert_coveragestore(cs).map_err(|e| PublishError::internal(e.to_string()))?;

            let title = if opts.title.is_empty() { humanize_stem(&store_name) } else { opts.title.clone() };
            let cid = new_id("CoverageInfoImpl");
            let cov = CoverageInfo {
                id: cid.clone(),
                name: store_name.clone(),
                native_name: store_name.clone(),
                workspace: ws_name.to_string(),
                store: store_name.clone(),
                namespace_id: None,
                title: title.clone(),
                abstract_text: opts.abstract_text.clone(),
                keywords: opts.keywords.clone(),
                native_crs: None,
                srs: srs.clone(),
                native_bbox: bb.clone(),
                lat_lon_bbox: ll.clone(),
                native_format: (*store_type).to_string(),
                supported_formats: vec!["GeoTIFF".into(), "ArcGrid".into()],
                default_interpolation: "bilinear".into(),
                enabled: true,
                advertised,
                grid_width: w as u32,
                grid_height: h as u32,
                bands: bands as u32,
                metadata: svc_meta.clone(),
            };
            let l = LayerInfo {
                id: new_id("LayerInfoImpl"),
                name: store_name.clone(),
                workspace: ws_name.to_string(),
                layer_type: LayerType::Raster,
                resource_id: cid,
                resource_name: store_name.clone(),
                default_style: style_name.clone(),
                styles: vec![],
                enabled: true,
                advertised,
                queryable: true,
                path: "/".into(),
                attribution_title: None,
                attribution_href: None,
                gwc_enabled: opts.publish_gwc,
                gwc_gridsets: vec!["EPSG:4326".into(), "EPSG:900913".into()],
                gwc_formats: vec!["image/png".into(), "image/jpeg".into()],
                metadata: svc_meta.clone(),
            };
            svc.catalog.upsert_coverage_and_layer(cov, l).map_err(|e| PublishError::internal(e.to_string()))?;

            let store_key = format!("{ws_name}:{store_name}");
            svc.stores.invalidate(&store_key);
            if store_overwrite {
                gwc.truncate_layer(&store_key);
            }
            svc.audit.record(
                &auth.username,
                "Layer",
                if store_overwrite { "Updated" } else { "Published" },
                &store_key,
                format!("Quick Publish {store_type} ({w}x{h}, {bands} band(s), {srs})"),
            );
            layers_out.push(make_layer_summary(
                prefix, ws_name, &store_name, &title, LayerType::Raster, &srs, &style_name,
                &store_name, store_type, &bb, &ll,
            ));
        }
        StagedKind::Vector { store_type, target, missing_prj } => {
            if *missing_prj && opts.srs_override.is_none() {
                warnings.push("No .prj file detected; defaulting CRS to EPSG:4326. You can override Source CRS and re-publish if needed.".into());
            }
            let mut probe_params = BTreeMap::new();
            probe_params.insert("url".into(), target.to_string_lossy().to_string());
            let ds_probe = DataStoreInfo {
                id: new_id("DataStoreInfoImpl"),
                name: temp_key.clone(),
                workspace: ws_name.to_string(),
                description: "Quick Publish probe".into(),
                store_type: (*store_type).to_string(),
                enabled: true,
                connection_parameters: probe_params,
                metadata: BTreeMap::new(),
            };
            let probe_key = format!("{ws_name}:{temp_key}");
            let store = svc.stores.get_vector_store(&ds_probe).await.map_err(|e| {
                svc.stores.invalidate(&probe_key);
                PublishError::bad(format!("Failed reading vector dataset: {e}"))
            })?;
            let native_layers = store.list_layers().await.map_err(|e| {
                svc.stores.invalidate(&probe_key);
                PublishError::bad(format!("Failed listing vector layers: {e}"))
            })?;
            if native_layers.is_empty() {
                svc.stores.invalidate(&probe_key);
                return Err(PublishError::bad("Dataset contains no vector layers."));
            }

            // Inspect each layer while staged.
            struct LayerMeta {
                native_name: String,
                bb: rgs_core::BoundingBox,
                srs: String,
                ll: rgs_core::BoundingBox,
                attrs: Vec<AttributeTypeInfo>,
                geom_name: Option<String>,
            }
            let mut probed = Vec::new();
            for nl in &native_layers {
                let mut bb = store.bounds(nl).await.unwrap_or_default();
                let schema = store.describe(nl).await.ok();
                let mut srs = opts
                    .srs_override
                    .clone()
                    .unwrap_or_else(|| CrsRegistry::normalize_code(&bb.crs));
                if srs.is_empty() {
                    srs = "EPSG:4326".into();
                }
                bb.crs = srs.clone();
                let ll = svc.crs.transform_bbox(&bb, "EPSG:4326").unwrap_or_else(|_| {
                    warnings.push(format!("Could not transform bounds of '{nl}' from {srs} to EPSG:4326; using raw bounds."));
                    bb.clone()
                });
                let sample_geom = store
                    .query(nl, &QueryOptions { max_features: Some(5), ..Default::default() })
                    .await
                    .ok()
                    .and_then(|fc| {
                        fc.features
                            .into_iter()
                            .find_map(|f| f.geometry.as_ref().map(|g| geometry_type_name(g).to_string()))
                    });
                probed.push(LayerMeta {
                    native_name: nl.clone(),
                    bb,
                    srs,
                    ll,
                    attrs: schema
                        .map(|s| {
                            s.attributes
                                .into_iter()
                                .map(|a| AttributeTypeInfo {
                                    name: a.name,
                                    min_occurs: if a.nullable { 0 } else { 1 },
                                    max_occurs: 1,
                                    nillable: a.nullable,
                                    binding: Some(a.kind.java_binding().to_string()),
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                    geom_name: sample_geom,
                });
            }
            svc.stores.invalidate(&probe_key);

            let rel = target.strip_prefix(staging_dir).unwrap_or(target.as_path()).to_path_buf();
            swap_dir_atomic(staging_dir, &final_dir)?;
            let final_target = if target.is_dir() { final_dir.clone() } else { final_dir.join(rel) };

            if creating_ws {
                let now = chrono::Utc::now().to_rfc3339();
                let ws_info = WorkspaceInfo { id: new_id("WorkspaceInfoImpl"), name: ws_name.to_string(), is_default: false, isolated: false, date_created: Some(now.clone()), date_modified: Some(now) };
                svc.catalog.upsert_workspace(ws_info, Some(format!("http://rustgeoserver.local/{ws_name}")))
                    .map_err(|e| PublishError::internal(e.to_string()))?;
                svc.audit.record(&auth.username, "Workspace", "Created", ws_name, "Created inline via Quick Publish");
            }

            let mut params = BTreeMap::new();
            params.insert("url".into(), final_target.to_string_lossy().to_string());
            let ds = DataStoreInfo {
                id: new_id("DataStoreInfoImpl"),
                name: store_name.clone(),
                workspace: ws_name.to_string(),
                description: opts.abstract_text.clone(),
                store_type: (*store_type).to_string(),
                enabled: true,
                connection_parameters: params,
                metadata: BTreeMap::new(),
            };
            svc.catalog.upsert_datastore(ds).map_err(|e| PublishError::internal(e.to_string()))?;

            let single_layer = probed.len() == 1;
            let store_key = format!("{ws_name}:{store_name}");
            svc.stores.invalidate(&store_key);

            for pm in probed {
                let base_lname = if single_layer {
                    store_name.clone()
                } else {
                    let s = sanitize_slug(&pm.native_name);
                    if s.is_empty() { store_name.clone() } else { s }
                };
                let (lname, overwritten) = if single_layer {
                    (base_lname, store_overwrite)
                } else {
                    resolve_conflict_name(svc, ws_name, &base_lname, opts.conflict)?
                };

                let chosen_style = match opts.style_mode.as_str() {
                    "existing" if !opts.style_name.is_empty() => opts.style_name.clone(),
                    "custom" => {
                        let sname = format!("{lname}_style");
                        let prefixed_s = format!("{ws_name}:{sname}");
                        let css = build_custom_css(&opts, pm.geom_name.as_deref());
                        let sld = rgs_style::convert_css_to_sld(&sname, &css);
                        rgs_style::validate_style(&sld, StyleFormat::Sld)
                            .map_err(|e| PublishError::bad(format!("Generated style invalid: {e}")))?;
                        let si = StyleInfo {
                            id: new_id("StyleInfoImpl"),
                            name: sname.clone(),
                            workspace: Some(ws_name.to_string()),
                            filename: format!("{sname}.sld"),
                            format: StyleFormat::Sld,
                            language_version: "1.0.0".into(),
                            legend_url: None,
                        };
                        svc.catalog.upsert_style(si, &sld).map_err(|e| PublishError::internal(e.to_string()))?;
                        svc.audit.record(&auth.username, "Style", "Created", &prefixed_s, "Created via Quick Publish custom style");
                        created_style = Some(prefixed_s.clone());
                        prefixed_s
                    }
                    _ => auto_style_from_geom(pm.geom_name.as_deref()).to_string(),
                };

                let title = if single_layer && !opts.title.is_empty() {
                    opts.title.clone()
                } else {
                    humanize_stem(&lname)
                };
                let fid = new_id("FeatureTypeInfoImpl");
                let ft = FeatureTypeInfo {
                    id: fid.clone(),
                    name: lname.clone(),
                    native_name: pm.native_name.clone(),
                    workspace: ws_name.to_string(),
                    store: store_name.clone(),
                    namespace_id: None,
                    title: title.clone(),
                    abstract_text: opts.abstract_text.clone(),
                    keywords: opts.keywords.clone(),
                    native_crs: None,
                    srs: pm.srs.clone(),
                    native_bbox: pm.bb.clone(),
                    lat_lon_bbox: pm.ll.clone(),
                    projection_policy: ProjectionPolicy::ForceDeclared,
                    enabled: true,
                    advertised,
                    max_features: 0,
                    num_decimals: 0,
                    cql_filter: None,
                    attributes: pm.attrs,
                    metadata: svc_meta.clone(),
                    sql_view: None,
                };
                let l = LayerInfo {
                    id: new_id("LayerInfoImpl"),
                    name: lname.clone(),
                    workspace: ws_name.to_string(),
                    layer_type: LayerType::Vector,
                    resource_id: fid,
                    resource_name: lname.clone(),
                    default_style: chosen_style.clone(),
                    styles: vec![],
                    enabled: true,
                    advertised,
                    queryable: true,
                    path: "/".into(),
                    attribution_title: None,
                    attribution_href: None,
                    gwc_enabled: opts.publish_gwc,
                    gwc_gridsets: vec!["EPSG:4326".into(), "EPSG:900913".into()],
                    gwc_formats: vec!["image/png".into(), "application/vnd.mapbox-vector-tile".into()],
                    metadata: svc_meta.clone(),
                };
                svc.catalog.upsert_featuretype_and_layer(ft, l).map_err(|e| PublishError::internal(e.to_string()))?;
                let lkey = format!("{ws_name}:{lname}");
                if overwritten {
                    gwc.truncate_layer(&lkey);
                }
                svc.audit.record(
                    &auth.username,
                    "Layer",
                    if overwritten { "Updated" } else { "Published" },
                    &lkey,
                    format!("Quick Publish {store_type} (style={chosen_style}, {})", pm.srs),
                );
                layers_out.push(make_layer_summary(
                    prefix, ws_name, &lname, &title, LayerType::Vector, &pm.srs, &chosen_style,
                    &store_name, store_type, &pm.bb, &pm.ll,
                ));
            }
        }
    }

    let store_type_out = layers_out.first().map(|l| l.store_type.clone()).unwrap_or_default();
    let redirect_url = if opts.auto_preview && !layers_out.is_empty() {
        Some(layers_out[0].preview_url.clone())
    } else {
        None
    };
    Ok(PublishReport {
        ok: true,
        workspace: ws_name.to_string(),
        store: format!("{ws_name}:{store_name}"),
        store_type: store_type_out,
        created_workspace: creating_ws,
        created_style,
        layers: layers_out,
        warnings,
        redirect_url,
    })
}

pub async fn web_publish_submit(
    svc: &Arc<AppServices>,
    gwc: &Arc<GwcManager>,
    auth: &AuthContext,
    headers: &HeaderMap,
    mut mp: Multipart,
) -> Response {
    let wants_json = headers
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.contains("application/json"))
        .unwrap_or(false);
    let prefix = svc.effective_prefix(headers);

    if !auth.is_admin() {
        return if wants_json {
            (StatusCode::FORBIDDEN, Json(serde_json::json!({ "ok": false, "error": "Admin privileges required." }))).into_response()
        } else {
            Html(page_quick_publish(svc, auth, Some(("Admin privileges required.", false)), None)).into_response()
        };
    }

    let (opts, files) = match parse_multipart(&mut mp).await {
        Ok(v) => v,
        Err(e) => {
            return if wants_json {
                (e.status, Json(serde_json::json!({ "ok": false, "error": e.message }))).into_response()
            } else {
                Html(page_quick_publish(svc, auth, Some((&e.message, false)), None)).into_response()
            };
        }
    };

    match execute_publish(svc, gwc, auth, &prefix, opts, files).await {
        Ok(report) => {
            if wants_json {
                (StatusCode::OK, Json(report)).into_response()
            } else if let Some(redir) = &report.redirect_url {
                Redirect::to(redir).into_response()
            } else {
                let msg = format!(
                    "Published {} layer(s) to workspace '{}' ({}).",
                    report.layers.len(),
                    report.workspace,
                    report.store_type
                );
                Html(page_quick_publish(svc, auth, Some((&msg, true)), Some(&report))).into_response()
            }
        }
        Err(e) => {
            if wants_json {
                (e.status, Json(serde_json::json!({ "ok": false, "error": e.message }))).into_response()
            } else {
                Html(page_quick_publish(svc, auth, Some((&e.message, false)), None)).into_response()
            }
        }
    }
}

/// Shared REST endpoint handler mounted at `POST /rest/publish`.
pub async fn rest_publish_handler(
    State((svc, gwc)): State<(Arc<AppServices>, Arc<GwcManager>)>,
    headers: HeaderMap,
    mut mp: Multipart,
) -> Response {
    let auth = svc.authenticate(&headers, &BTreeMap::new());
    if !svc.security.can_access_rest(&auth, "/rest/publish", "POST") {
        if !auth.authenticated {
            return (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, "Basic realm=\"ROWS\"")],
                Json(serde_json::json!({ "ok": false, "error": "Authentication required" })),
            )
                .into_response();
        }
        return (
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "ok": false, "error": "Forbidden" })),
        )
            .into_response();
    }
    let prefix = svc.effective_prefix(&headers);
    let (opts, files) = match parse_multipart(&mut mp).await {
        Ok(v) => v,
        Err(e) => return (e.status, Json(serde_json::json!({ "ok": false, "error": e.message }))).into_response(),
    };
    match execute_publish(&svc, &gwc, &auth, &prefix, opts, files).await {
        Ok(report) => (StatusCode::CREATED, Json(report)).into_response(),
        Err(e) => (e.status, Json(serde_json::json!({ "ok": false, "error": e.message }))).into_response(),
    }
}

pub fn page_quick_publish(
    svc: &AppServices,
    auth: &AuthContext,
    flash: Option<(&str, bool)>,
    report: Option<&PublishReport>,
) -> String {
    if !auth.is_admin() {
        return render_layout(
            "Quick Publish",
            "Upload one or multiple spatial files and publish immediately to WMS, WFS/WCS, WMTS/MVT, and OGC API.",
            "upload",
            auth,
            flash,
            &admin_required_box(),
        );
    }

    let ws_opts: String = svc.catalog.read(|d| {
        d.workspaces
            .keys()
            .map(|w| format!(r#"<option value="{0}">{0}</option>"#, esc(w)))
            .collect()
    });
    let style_opts: String = svc.catalog.read(|d| {
        d.styles
            .values()
            .map(|s| {
                let n = s.prefixed_name();
                format!(r#"<option value="{0}">{0}</option>"#, esc(&n))
            })
            .collect()
    });

    let server_result_html = if let Some(rep) = report {
        let warn_html: String = if rep.warnings.is_empty() {
            String::new()
        } else {
            rep.warnings
                .iter()
                .map(|w| format!(r#"<div class="warn-banner">{}</div>"#, esc(w)))
                .collect()
        };
        let cards: String = rep
            .layers
            .iter()
            .map(|l| {
                let mvt = l
                    .mvt_url
                    .as_deref()
                    .map(|u| format!(r#"<div class="endpoint-row"><span class="badge badge-info">MVT</span><code>{}</code></div>"#, esc(u)))
                    .unwrap_or_default();
                let vec_lbl = if l.layer_type == "RASTER" { "WCS" } else { "WFS" };
                format!(
                    r#"<div class="publish-layer-card">
  <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;margin-bottom:10px">
    <div><span class="badge {bcls}">{}</span> <strong style="font-size:15px">{}</strong> <span style="color:var(--muted);font-size:12px">{} · style: <code>{}</code></span></div>
    <a class="btn btn-primary btn-sm" href="{}">Open Full Preview →</a>
  </div>
  <div class="endpoint-list">
    <div class="endpoint-row"><span class="badge badge-vec">WMS</span><code>{}</code></div>
    <div class="endpoint-row"><span class="badge badge-info">{vec_lbl}</span><code>{}</code></div>
    <div class="endpoint-row"><span class="badge badge-ok">OGC</span><code>{}</code></div>
    <div class="endpoint-row"><span class="badge badge-violet">XYZ</span><code>{}</code></div>
    {mvt}
  </div>
</div>"#,
                    esc(&l.layer_type),
                    esc(&l.name),
                    esc(&l.srs),
                    esc(&l.style),
                    esc(&l.preview_url),
                    esc(&l.wms_url),
                    esc(&l.wfs_or_wcs_url),
                    esc(&l.ogcapi_url),
                    esc(&l.xyz_url),
                    bcls = if l.layer_type == "RASTER" { "badge-ras" } else { "badge-vec" }
                )
            })
            .collect();
        format!(r#"<div class="gs-card publish-result"><h3>Published Live Services</h3>{warn_html}{cards}</div>"#)
    } else {
        String::new()
    };

    let content = format!(
        r##"<div id="qpClientAlert"></div>
{server_result_html}
<div id="qpResult"></div>

<form id="qpForm" method="post" action="/web/upload" enctype="multipart/form-data">
  <input type="hidden" name="opts_present" value="1"/>

  <div class="gs-card">
    <h3><span>{p_s1}</span><span class="badge badge-vec">{p_multi}</span></h3>
    <div id="qpDrop" class="dropzone" tabindex="0">
      <svg width="36" height="36" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" style="color:var(--sky)"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/></svg>
      <div class="dropzone-title">{p_drop_t}</div>
      <div class="dropzone-sub">{p_drop_s}</div>
      <input type="file" id="qpFiles" name="files" multiple required class="dropzone-input"
        accept=".shp,.dbf,.shx,.prj,.cpg,.qix,.sbn,.sbx,.zip,.geojson,.json,.gpkg,.tif,.tiff,.tfw,.asc,.png,.jpg,.jpeg,.pgw,.jgw,.wld,.kml,.kmz,.gpx,.dxf,.fgb,.tab,.csv"/>
    </div>
    <div id="qpDetected" class="qp-detected"></div>
    <div id="qpWarnings"></div>
    <div id="qpFileList" class="file-list"></div>
  </div>

  <div class="gs-card">
    <h3><span>{p_s2}</span><span class="badge badge-info">{p_defaults}</span></h3>
    <div class="form-grid">
      <div class="form-row">
        <label>{p_ws}</label>
        <select id="qpWorkspace" name="workspace">{ws_opts}</select>
      </div>
      <div class="form-row">
        <label>{p_new_ws}</label>
        <input id="qpNewWs" name="new_workspace" placeholder="{p_new_ws_ph}"/>
      </div>
      <div class="form-row">
        <label>{p_name}</label>
        <input id="qpName" name="name" placeholder="{p_name_ph}"/>
      </div>
      <div class="form-row">
        <label>{p_title}</label>
        <input id="qpTitle" name="title" placeholder="{p_title_ph}"/>
      </div>
      <div class="form-row" style="grid-column:1/-1">
        <label>{p_abs}</label>
        <textarea id="qpAbstract" name="abstract_text" placeholder="{p_abs_ph}" style="min-height:64px"></textarea>
      </div>
      <div class="form-row">
        <label>{p_kw}</label>
        <input id="qpKeywords" name="keywords" placeholder="{p_kw_ph}"/>
      </div>
      <div class="form-row">
        <label>{p_srs}</label>
        <select id="qpSrs" name="srs">
          <option value="auto" selected>{p_srs_auto}</option>
          <option value="EPSG:4326">EPSG:4326 (WGS 84)</option>
          <option value="EPSG:3857">EPSG:3857 (Web Mercator)</option>
          <option value="EPSG:26713">EPSG:26713 (NAD27 / UTM 13N)</option>
          <option value="EPSG:32647">EPSG:32647 (WGS 84 / UTM 47N)</option>
          <option value="EPSG:32648">EPSG:32648 (WGS 84 / UTM 48N)</option>
        </select>
      </div>
      <div class="form-row">
        <label>{p_conflict}</label>
        <select id="qpConflict" name="conflict">
          <option value="overwrite" selected>{p_c_ov}</option>
          <option value="rename">{p_c_rn}</option>
          <option value="fail">{p_c_fl}</option>
        </select>
      </div>
    </div>

    <div class="qp-checks">
      <label class="qp-check"><input type="checkbox" name="publish_wms" value="1" checked/> WMS</label>
      <label class="qp-check"><input type="checkbox" name="publish_wfs" value="1" checked/> WFS / WCS</label>
      <label class="qp-check"><input type="checkbox" name="publish_ogcapi" value="1" checked/> OGC API</label>
      <label class="qp-check"><input type="checkbox" name="publish_gwc" value="1" checked/> Tile Cache (GWC / MVT)</label>
      <label class="qp-check" style="margin-left:auto"><input type="checkbox" id="qpAutoPreview" name="auto_preview" value="1"/> {p_auto_prev}</label>
    </div>

    <details class="quick-style">
      <summary>{p_st_sum}</summary>
      <div class="form-grid" style="margin-top:12px">
        <div class="form-row">
          <label>{p_st_mode}</label>
          <select id="qpStyleMode" name="style_mode" onchange="syncQpStyleMode()">
            <option value="auto" selected>{p_st_auto}</option>
            <option value="existing">{p_st_ex}</option>
            <option value="custom">{p_st_cu}</option>
          </select>
        </div>
        <div class="form-row" id="qpExistingWrap" style="display:none">
          <label>{p_ex_st}</label>
          <select name="style_name">{style_opts}</select>
        </div>
      </div>
      <div id="qpCustomWrap" class="form-grid" style="display:none;margin-top:6px">
        <div class="form-row"><label>{p_fill}</label><input type="color" name="custom_fill" value="#3b82f6" style="height:36px;padding:3px"/></div>
        <div class="form-row"><label>{p_stroke}</label><input type="color" name="custom_stroke" value="#1e3a8a" style="height:36px;padding:3px"/></div>
        <div class="form-row"><label>{p_op}</label><input type="text" name="custom_opacity" value="0.75"/></div>
        <div class="form-row"><label>{p_sw}</label><input type="text" name="custom_stroke_width" value="1.5"/></div>
        <div class="form-row"><label>{p_ps}</label><select name="custom_mark"><option value="">Auto</option><option value="circle">Circle</option><option value="square">Square</option><option value="triangle">Triangle</option><option value="star">Star</option></select></div>
        <div class="form-row"><label>{p_psz}</label><input type="text" name="custom_mark_size" value="10"/></div>
        <div class="form-row"><label>{p_lbl_f}</label><input type="text" name="custom_label" placeholder="e.g. NAME"/></div>
      </div>
    </details>

    <div id="qpProgressWrap" class="progress-wrap" style="display:none">
      <div id="qpProgressBar" class="progress-bar"></div>
      <span id="qpProgressText" class="progress-text">{p_uploading}</span>
    </div>

    <div style="display:flex;gap:10px;align-items:center;margin-top:16px">
      <button type="submit" id="qpSubmitBtn" class="btn btn-primary">{p_submit}</button>
      <a class="btn" href="/web/preview">{p_view_all}</a>
      <span style="font-size:11.5px;color:var(--muted);margin-left:auto">API: <code>POST /rest/publish</code></span>
    </div>
  </div>
</form>

<script src="/web/static/ol.js"></script>
<script>
const RGS_PREFIX = location.pathname.replace(/\/web\/(upload|publish).*$/, '');
let qpSelectedFiles = [];

function escQp(s) {{
  return String(s).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;');
}}
function slugQp(s) {{
  return s.replace(/\.[^.]+$/, '').replace(/[^A-Za-z0-9_-]+/g, '_').replace(/^_+|_+$/g, '');
}}
function titleQp(s) {{
  return s.replace(/\.[^.]+$/, '').replace(/[_-]+/g, ' ').replace(/\s+/g, ' ').trim();
}}
function syncQpStyleMode() {{
  const m = document.getElementById('qpStyleMode').value;
  document.getElementById('qpExistingWrap').style.display = m === 'existing' ? '' : 'none';
  document.getElementById('qpCustomWrap').style.display = m === 'custom' ? '' : 'none';
}}
function fmtSize(n) {{
  if (n >= 1048576) return (n / 1048576).toFixed(2) + ' MB';
  return (n / 1024).toFixed(1) + ' KB';
}}

function inspectFiles(files) {{
  qpSelectedFiles = Array.from(files || []);
  const listEl = document.getElementById('qpFileList');
  const warnEl = document.getElementById('qpWarnings');
  const detEl = document.getElementById('qpDetected');
  listEl.innerHTML = '';
  warnEl.innerHTML = '';
  detEl.innerHTML = '';
  if (!qpSelectedFiles.length) return;

  const byStem = {{}};
  let totalBytes = 0;
  let shps = [], tifs = [], zips = [], gpkgs = [], gjs = [], imgs = [], ascs = [];
  for (const f of qpSelectedFiles) {{
    totalBytes += f.size;
    const ext = (f.name.split('.').pop() || '').toLowerCase();
    const stem = f.name.replace(/\.[^.]+$/, '').toLowerCase();
    if (!byStem[stem]) byStem[stem] = new Set();
    byStem[stem].add(ext);
    if (ext === 'shp') shps.push(f);
    else if (ext === 'tif' || ext === 'tiff') tifs.push(f);
    else if (ext === 'zip') zips.push(f);
    else if (ext === 'gpkg') gpkgs.push(f);
    else if (ext === 'geojson' || ext === 'json') gjs.push(f);
    else if (ext === 'asc') ascs.push(f);
    else if (['png','jpg','jpeg','gif'].includes(ext)) imgs.push(f);

    const chip = document.createElement('span');
    chip.className = 'file-chip';
    chip.innerHTML = `<strong>${{escQp(f.name)}}</strong> <span>${{fmtSize(f.size)}}</span>`;
    listEl.appendChild(chip);
  }}

  const primary = shps[0] || tifs[0] || zips[0] || gpkgs[0] || gjs[0] || ascs[0] || imgs[0] || qpSelectedFiles[0];
  let kind = 'Vector / GDAL';
  if (shps.length) kind = shps.length > 1 ? `Multi-Shapefile (${{shps.length}})` : 'Shapefile Set';
  else if (tifs.length >= 2) kind = `ImageMosaic (${{tifs.length}} GeoTIFFs)`;
  else if (tifs.length === 1) kind = 'GeoTIFF Raster';
  else if (zips.length) kind = 'GeoZIP Archive';
  else if (gpkgs.length) kind = 'GeoPackage (multi-table ready)';
  else if (gjs.length) kind = 'GeoJSON Vector';
  else if (ascs.length) kind = 'ArcGrid Raster';
  else if (imgs.length) kind = 'WorldImage Raster';

  detEl.innerHTML = `<span class="badge badge-ok">${{escQp(rgsT('publish.detected', 'Detected'))}}: ${{escQp(kind)}}</span> <span style="color:var(--muted);font-size:12px">${{qpSelectedFiles.length}} file(s) · ${{fmtSize(totalBytes)}}</span>`;

  const warns = [];
  for (const sf of shps) {{
    const st = sf.name.replace(/\.[^.]+$/, '').toLowerCase();
    const s = byStem[st] || new Set();
    const miss = [];
    if (!s.has('dbf')) miss.push('.dbf');
    if (!s.has('shx')) miss.push('.shx');
    if (miss.length) warns.push(`Shapefile '${{sf.name}}' ${{rgsT('publish.missing_sidecars', 'is missing required sidecar(s)')}}: ${{miss.join(', ')}}.`);
    if (!s.has('prj')) warns.push(`Shapefile '${{sf.name}}' ${{rgsT('publish.no_prj', 'has no .prj file — Source CRS will default to EPSG:4326 unless overridden.')}}`);
  }}
  warnEl.innerHTML = warns.map(w => `<div class="warn-banner">${{escQp(w)}}</div>`).join('');

  const nameIn = document.getElementById('qpName');
  const titleIn = document.getElementById('qpTitle');
  if (primary && !nameIn.value.trim()) nameIn.value = slugQp(primary.name);
  if (primary && !titleIn.value.trim()) titleIn.value = titleQp(primary.name);
}}

const dropEl = document.getElementById('qpDrop');
const fileInput = document.getElementById('qpFiles');
fileInput.addEventListener('change', () => inspectFiles(fileInput.files));
['dragenter', 'dragover'].forEach(ev => dropEl.addEventListener(ev, e => {{ e.preventDefault(); dropEl.classList.add('dragover'); }}));
['dragleave', 'drop'].forEach(ev => dropEl.addEventListener(ev, e => {{ e.preventDefault(); dropEl.classList.remove('dragover'); }}));
dropEl.addEventListener('drop', e => {{
  const dt = new DataTransfer();
  for (const f of e.dataTransfer.files) dt.items.add(f);
  fileInput.files = dt.files;
  inspectFiles(fileInput.files);
}});

function copyText(txt, btn) {{
  if (navigator.clipboard) navigator.clipboard.writeText(txt).then(() => {{
    const old = btn.textContent;
    btn.textContent = rgsT('common.copied', 'Copied');
    setTimeout(() => btn.textContent = old, 1200);
  }});
}}

function renderResult(rep) {{
  const box = document.getElementById('qpResult');
  const warns = (rep.warnings || []).map(w => `<div class="warn-banner">${{escQp(w)}}</div>`).join('');
  const origin = location.origin;
  const copyLbl = escQp(rgsT('common.copy', 'Copy'));
  const openPrevLbl = escQp(rgsT('publish.open_full_preview', 'Open Full Preview →'));
  const cards = rep.layers.map((l, idx) => {{
    const bcls = l.layer_type === 'RASTER' ? 'badge-ras' : 'badge-vec';
    const wfsLbl = l.layer_type === 'RASTER' ? 'WCS' : 'WFS';
    const fullWms = origin + l.wms_url;
    const fullVec = origin + l.wfs_or_wcs_url;
    const fullOgc = origin + l.ogcapi_url;
    const fullXyz = origin + l.xyz_url;
    const mvtRow = l.mvt_url ? `<div class="endpoint-row"><span class="badge badge-info">MVT</span><code>${{escQp(origin + l.mvt_url)}}</code><button type="button" class="btn btn-sm" onclick="copyText('${{escQp(origin + l.mvt_url)}}', this)">${{copyLbl}}</button></div>` : '';
    return `<div class="publish-layer-card">
      <div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;margin-bottom:10px">
        <div><span class="badge ${{bcls}}">${{escQp(l.layer_type)}}</span> <strong style="font-size:15px">${{escQp(l.name)}}</strong> <span style="color:var(--muted);font-size:12px">${{escQp(l.srs)}} · style: <code>${{escQp(l.style)}}</code></span></div>
        <a class="btn btn-primary btn-sm" href="${{escQp(l.preview_url)}}">${{openPrevLbl}}</a>
      </div>
      <div id="qpMiniMap_${{idx}}" class="mini-map"></div>
      <div class="endpoint-list">
        <div class="endpoint-row"><span class="badge badge-vec">WMS</span><code>${{escQp(fullWms)}}</code><button type="button" class="btn btn-sm" onclick="copyText('${{escQp(fullWms)}}', this)">${{copyLbl}}</button></div>
        <div class="endpoint-row"><span class="badge badge-info">${{wfsLbl}}</span><code>${{escQp(fullVec)}}</code><button type="button" class="btn btn-sm" onclick="copyText('${{escQp(fullVec)}}', this)">${{copyLbl}}</button></div>
        <div class="endpoint-row"><span class="badge badge-ok">OGC</span><code>${{escQp(fullOgc)}}</code><button type="button" class="btn btn-sm" onclick="copyText('${{escQp(fullOgc)}}', this)">${{copyLbl}}</button></div>
        <div class="endpoint-row"><span class="badge badge-violet">XYZ</span><code>${{escQp(fullXyz)}}</code><button type="button" class="btn btn-sm" onclick="copyText('${{escQp(fullXyz)}}', this)">${{copyLbl}}</button></div>
        ${{mvtRow}}
      </div>
    </div>`;
  }}).join('');
  box.innerHTML = `<div class="gs-card publish-result"><h3><span>${{escQp(rgsT('publish.published_live', 'Published Live'))}} — ${{rep.layers.length}} ${{escQp(rgsT('publish.layers_unit', 'layer(s)'))}}</span><span class="badge badge-ok">${{escQp(rep.store_type)}}</span></h3>${{warns}}${{cards}}</div>`;
  box.scrollIntoView({{ behavior: 'smooth', block: 'start' }});

  if (window.ol) {{
    rep.layers.forEach((l, idx) => {{
      const targetEl = document.getElementById('qpMiniMap_' + idx);
      if (!targetEl) return;
      const bb = l.bbox_wgs84 || [-180, -90, 180, 90];
      const ext = ol.proj.transformExtent(bb, 'EPSG:4326', 'EPSG:3857');
      const wmsSrc = new ol.source.ImageWMS({{
        url: RGS_PREFIX + '/wms',
        params: {{ LAYERS: l.name, STYLES: l.style, VERSION: '1.1.1', TRANSPARENT: 'true' }},
        ratio: 1,
        serverType: 'geoserver'
      }});
      const m = new ol.Map({{
        target: targetEl,
        layers: [new ol.layer.Image({{ source: wmsSrc }})],
        view: new ol.View({{ projection: 'EPSG:3857', center: [0, 0], zoom: 2 }})
      }});
      if (ext.every(Number.isFinite) && ext[2] > ext[0] && ext[3] > ext[1]) {{
        m.getView().fit(ext, {{ padding: [18, 18, 18, 18], maxZoom: 16 }});
      }}
    }});
  }}
}}

document.getElementById('qpForm').addEventListener('submit', function(e) {{
  if (!window.XMLHttpRequest || !window.FormData) return;
  e.preventDefault();
  const alertEl = document.getElementById('qpClientAlert');
  alertEl.innerHTML = '';
  const btn = document.getElementById('qpSubmitBtn');
  const pWrap = document.getElementById('qpProgressWrap');
  const pBar = document.getElementById('qpProgressBar');
  const pTxt = document.getElementById('qpProgressText');
  btn.disabled = true;
  pWrap.style.display = 'flex';
  pBar.style.width = '8%';
  pTxt.textContent = rgsT('publish.uploading', 'Uploading files…');

  const fd = new FormData(this);
  const xhr = new XMLHttpRequest();
  xhr.open('POST', RGS_PREFIX + '/web/upload', true);
  xhr.setRequestHeader('Accept', 'application/json');
  xhr.upload.onprogress = function(evt) {{
    if (evt.lengthComputable) {{
      const pct = Math.min(92, Math.round((evt.loaded / evt.total) * 90));
      pBar.style.width = pct + '%';
      pTxt.textContent = pct >= 90 ? rgsT('publish.validating', 'Validating & publishing…') : `${{rgsT('publish.uploading', 'Uploading')}} ${{pct}}%…`;
    }}
  }};
  xhr.onload = function() {{
    btn.disabled = false;
    pBar.style.width = '100%';
    let data = null;
    try {{ data = JSON.parse(xhr.responseText); }} catch (_) {{}}
    if (xhr.status >= 200 && xhr.status < 300 && data && data.ok) {{
      pTxt.textContent = rgsT('publish.published_ok', 'Published successfully!');
      if (data.redirect_url) {{
        location.href = data.redirect_url;
        return;
      }}
      alertEl.innerHTML = `<div class="flash-ok">Published ${{data.layers.length}} layer(s) to <strong>${{escQp(data.workspace)}}</strong> (${{escQp(data.store_type)}}).</div>`;
      renderResult(data);
    }} else {{
      pWrap.style.display = 'none';
      const errMsg = (data && data.error) ? data.error : ('Publish failed (HTTP ' + xhr.status + ')');
      alertEl.innerHTML = `<div class="flash-err">${{escQp(errMsg)}}</div>`;
      alertEl.scrollIntoView({{ behavior: 'smooth', block: 'start' }});
    }}
  }};
  xhr.onerror = function() {{
    btn.disabled = false;
    pWrap.style.display = 'none';
    alertEl.innerHTML = `<div class="flash-err">Network error while uploading files.</div>`;
  }};
  xhr.send(fd);
}});
</script>"##,
        p_s1 = esc(&i18n::tr("publish.step1_title")),
        p_multi = esc(&i18n::tr("publish.multi_badge")),
        p_drop_t = esc(&i18n::tr("publish.drop_title")),
        p_drop_s = i18n::tr("publish.drop_sub"),
        p_s2 = esc(&i18n::tr("publish.step2_title")),
        p_defaults = esc(&i18n::tr("publish.smart_defaults")),
        p_ws = esc(&i18n::tr("publish.ws_label")),
        p_new_ws = esc(&i18n::tr("publish.new_ws_label")),
        p_new_ws_ph = esc(&i18n::tr("publish.new_ws_placeholder")),
        p_name = esc(&i18n::tr("publish.name_label")),
        p_name_ph = esc(&i18n::tr("publish.name_placeholder")),
        p_title = esc(&i18n::tr("publish.title_label")),
        p_title_ph = esc(&i18n::tr("publish.title_placeholder")),
        p_abs = esc(&i18n::tr("publish.abstract_label")),
        p_abs_ph = esc(&i18n::tr("publish.abstract_placeholder")),
        p_kw = esc(&i18n::tr("publish.keywords_label")),
        p_kw_ph = esc(&i18n::tr("publish.keywords_placeholder")),
        p_srs = esc(&i18n::tr("publish.srs_label")),
        p_srs_auto = esc(&i18n::tr("publish.srs_auto")),
        p_conflict = esc(&i18n::tr("publish.conflict_label")),
        p_c_ov = esc(&i18n::tr("publish.conflict_overwrite")),
        p_c_rn = esc(&i18n::tr("publish.conflict_rename")),
        p_c_fl = esc(&i18n::tr("publish.conflict_fail")),
        p_auto_prev = esc(&i18n::tr("publish.auto_preview")),
        p_st_sum = esc(&i18n::tr("publish.styling_summary")),
        p_st_mode = esc(&i18n::tr("publish.style_mode")),
        p_st_auto = esc(&i18n::tr("publish.style_auto")),
        p_st_ex = esc(&i18n::tr("publish.style_existing")),
        p_st_cu = esc(&i18n::tr("publish.style_custom")),
        p_ex_st = esc(&i18n::tr("publish.existing_style")),
        p_fill = esc(&i18n::tr("publish.fill_color")),
        p_stroke = esc(&i18n::tr("publish.stroke_color")),
        p_op = esc(&i18n::tr("publish.fill_opacity")),
        p_sw = esc(&i18n::tr("publish.stroke_width")),
        p_ps = esc(&i18n::tr("publish.point_shape")),
        p_psz = esc(&i18n::tr("publish.point_size")),
        p_lbl_f = esc(&i18n::tr("publish.label_field")),
        p_uploading = esc(&i18n::tr("publish.uploading")),
        p_submit = esc(&i18n::tr("publish.submit_btn")),
        p_view_all = esc(&i18n::tr("publish.view_all_btn")),
    );

    render_layout(
        &i18n::tr("pages.upload_title"),
        &i18n::tr("pages.upload_desc"),
        "upload",
        auth,
        flash,
        &content,
    )
}
