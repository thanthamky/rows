use crate::model::*;
use crate::xml_util::{tag, xml_escape, XmlNode};
use crate::{CoreError, CoreResult};
use parking_lot::RwLock;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Default)]
pub struct CatalogData {
    pub global: GlobalSettings,
    pub services: ServicesConfig,
    pub workspaces: BTreeMap<String, WorkspaceInfo>,
    pub namespaces: BTreeMap<String, NamespaceInfo>, // keyed by prefix
    pub data_stores: BTreeMap<String, DataStoreInfo>, // keyed by "ws:name"
    pub coverage_stores: BTreeMap<String, CoverageStoreInfo>, // keyed by "ws:name"
    pub wms_stores: BTreeMap<String, WmsStoreInfo>, // keyed by "ws:name"
    pub feature_types: BTreeMap<String, FeatureTypeInfo>, // keyed by "ws:name"
    pub coverages: BTreeMap<String, CoverageInfo>, // keyed by "ws:name"
    pub wms_layers: BTreeMap<String, WmsLayerInfo>, // keyed by "ws:name"
    pub layers: BTreeMap<String, LayerInfo>, // keyed by "ws:name"
    pub layer_groups: BTreeMap<String, LayerGroupInfo>, // keyed by "ws:name" or "name"
    pub styles: BTreeMap<String, StyleInfo>, // keyed by "ws:name" or "name"
}

pub struct Catalog {
    pub data_dir: PathBuf,
    inner: RwLock<CatalogData>,
    revision: AtomicU64,
    cluster_token: RwLock<String>,
}

impl Catalog {
    pub fn load_or_init(data_dir: impl AsRef<Path>) -> CoreResult<Self> {
        let dir = data_dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;
        for sub in ["workspaces", "styles", "layergroups", "security", "data", "coverages", "gwc"] {
            fs::create_dir_all(dir.join(sub))?;
        }
        let cat = Self {
            data_dir: dir,
            inner: RwLock::new(CatalogData::default()),
            revision: AtomicU64::new(1),
            cluster_token: RwLock::new(String::new()),
        };
        cat.reload()?;
        Ok(cat)
    }

    pub fn cluster_rev_path(&self) -> PathBuf {
        self.data_dir.join(".rgs_catalog_rev")
    }

    pub fn disk_cluster_token(&self) -> Option<String> {
        fs::read_to_string(self.cluster_rev_path())
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn last_cluster_token(&self) -> String {
        self.cluster_token.read().clone()
    }

    /// Writes a new unique token to `.rgs_catalog_rev` so sibling containers sharing
    /// `data_dir` reload catalog state and invalidate caches cleanly.
    pub fn mark_cluster_dirty(&self) {
        let tok = format!(
            "{}-{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0),
            uuid::Uuid::new_v4().simple()
        );
        if atomic_write(&self.cluster_rev_path(), tok.as_bytes()).is_ok() {
            *self.cluster_token.write() = tok;
        }
    }

    pub fn sync_if_changed(&self) -> CoreResult<bool> {
        if let Some(disk_tok) = self.disk_cluster_token() {
            if disk_tok != *self.cluster_token.read() {
                self.reload()?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    pub fn bump_revision(&self) {
        self.revision.fetch_add(1, Ordering::Relaxed);
    }

    pub fn read<R>(&self, f: impl FnOnce(&CatalogData) -> R) -> R {
        f(&self.inner.read())
    }

    pub fn write<R>(&self, f: impl FnOnce(&mut CatalogData) -> R) -> R {
        let res = f(&mut self.inner.write());
        self.revision.fetch_add(1, Ordering::Relaxed);
        res
    }

    pub fn resolve_data_path(&self, raw: &str) -> PathBuf {
        let cleaned = raw
            .trim()
            .strip_prefix("file://")
            .or_else(|| raw.trim().strip_prefix("file:"))
            .unwrap_or(raw.trim());
        let p = Path::new(cleaned);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.data_dir.join(p)
        }
    }

    pub fn style_file_path(&self, style: &StyleInfo) -> PathBuf {
        match &style.workspace {
            Some(ws) if !ws.is_empty() => self.data_dir.join("workspaces").join(ws).join("styles").join(&style.filename),
            _ => self.data_dir.join("styles").join(&style.filename),
        }
    }

    pub fn read_style_content(&self, name: &str) -> CoreResult<(StyleInfo, String)> {
        let info = self
            .find_style(name)
            .ok_or_else(|| CoreError::NotFound(format!("Style '{name}'")))?;
        let path = self.style_file_path(&info);
        let content = fs::read_to_string(&path)
            .map_err(|e| CoreError::Io(e))?;
        Ok((info, content))
    }

    pub fn find_style(&self, name: &str) -> Option<StyleInfo> {
        self.read(|d| {
            if let Some(s) = d.styles.get(name) {
                return Some(s.clone());
            }
            if let Some((_, short)) = name.split_once(':') {
                if let Some(s) = d.styles.get(short) {
                    return Some(s.clone());
                }
            }
            d.styles
                .values()
                .find(|s| s.name.eq_ignore_ascii_case(name) || s.prefixed_name().eq_ignore_ascii_case(name))
                .cloned()
        })
    }

    pub fn find_layer(&self, name: &str) -> Option<LayerInfo> {
        self.read(|d| {
            if let Some(l) = d.layers.get(name) {
                return Some(l.clone());
            }
            // Support unqualified name lookup (matching GeoServer default workspace behavior)
            if !name.contains(':') {
                if let Some(def_ws) = d.workspaces.values().find(|w| w.is_default) {
                    if let Some(l) = d.layers.get(&format!("{}:{name}", def_ws.name)) {
                        return Some(l.clone());
                    }
                }
                if let Some(l) = d.layers.values().find(|l| l.name == name) {
                    return Some(l.clone());
                }
            }
            d.layers
                .values()
                .find(|l| l.prefixed_name().eq_ignore_ascii_case(name))
                .cloned()
        })
    }

    pub fn find_layer_group(&self, name: &str) -> Option<LayerGroupInfo> {
        self.read(|d| {
            if let Some(g) = d.layer_groups.get(name) {
                return Some(g.clone());
            }
            d.layer_groups
                .values()
                .find(|g| g.name == name || g.prefixed_name() == name)
                .cloned()
        })
    }

    pub fn default_workspace(&self) -> Option<WorkspaceInfo> {
        self.read(|d| {
            d.workspaces
                .values()
                .find(|w| w.is_default)
                .or_else(|| d.workspaces.values().next())
                .cloned()
        })
    }

    pub fn reload(&self) -> CoreResult<()> {
        // Capture token before reading disk so a concurrent write mid-reload is caught on next sync.
        let seen_token = self.disk_cluster_token().unwrap_or_default();
        let mut data = CatalogData::default();
        let mut id_to_ws: BTreeMap<String, String> = BTreeMap::new();
        let mut id_to_style: BTreeMap<String, String> = BTreeMap::new();
        let mut id_to_ds: BTreeMap<String, (String, String)> = BTreeMap::new();
        let mut id_to_cs: BTreeMap<String, (String, String)> = BTreeMap::new();
        let mut id_to_resource: BTreeMap<String, (String, String, LayerType)> = BTreeMap::new();

        // 1. global.xml & service configs
        if let Ok(xml) = fs::read_to_string(self.data_dir.join("global.xml")) {
            if let Ok(node) = XmlNode::parse(&xml) {
                parse_global_xml(&node, &mut data.global);
            }
        }
        load_service_xml(&self.data_dir.join("wms.xml"), &mut data.services.wms);
        load_service_xml(&self.data_dir.join("wfs.xml"), &mut data.services.wfs);
        load_service_xml(&self.data_dir.join("wcs.xml"), &mut data.services.wcs);
        load_service_xml(&self.data_dir.join("wmts.xml"), &mut data.services.wmts);
        load_service_xml(&self.data_dir.join("csw.xml"), &mut data.services.csw);
        load_service_xml(&self.data_dir.join("wps.xml"), &mut data.services.wps);
        load_service_xml(&self.data_dir.join("ogcapi.xml"), &mut data.services.ogcapi);

        // 2. global styles
        self.load_styles_dir(&self.data_dir.join("styles"), None, &mut data, &mut id_to_style);

        // 3. default workspace id
        let default_ws_id = fs::read_to_string(self.data_dir.join("workspaces/default.xml"))
            .ok()
            .and_then(|xml| XmlNode::parse(&xml).ok())
            .and_then(|n| n.child_text("id").map(|s| s.to_string()));

        // 4. workspaces, namespaces, workspace styles, stores, resources, layers
        let ws_root = self.data_dir.join("workspaces");
        if let Ok(entries) = fs::read_dir(&ws_root) {
            let mut dirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort();
            for ws_dir in dirs {
                let ws_xml = ws_dir.join("workspace.xml");
                if !ws_xml.exists() {
                    continue;
                }
                let Ok(node) = fs::read_to_string(&ws_xml).ok().and_then(|s| XmlNode::parse(&s).ok()).ok_or(()) else {
                    continue;
                };
                let ws_id = node.child_text_or("id", &new_id("WorkspaceInfoImpl"));
                let ws_name = node.child_text_or(
                    "name",
                    ws_dir.file_name().and_then(|n| n.to_str()).unwrap_or("default"),
                );
                let isolated = node.child_text("isolated").map(|s| s == "true").unwrap_or(false);
                let is_default = default_ws_id.as_deref() == Some(ws_id.as_str());
                id_to_ws.insert(ws_id.clone(), ws_name.clone());
                data.workspaces.insert(
                    ws_name.clone(),
                    WorkspaceInfo {
                        id: ws_id,
                        name: ws_name.clone(),
                        isolated,
                        is_default,
                        date_created: node.child_text("dateCreated").map(|s| s.to_string()),
                        date_modified: node.child_text("dateModified").map(|s| s.to_string()),
                    },
                );

                // namespace.xml
                let ns_xml = ws_dir.join("namespace.xml");
                if let Ok(ns_str) = fs::read_to_string(&ns_xml) {
                    if let Ok(ns_node) = XmlNode::parse(&ns_str) {
                        let ns = NamespaceInfo {
                            id: ns_node.child_text_or("id", &new_id("NamespaceInfoImpl")),
                            prefix: ns_node.child_text_or("prefix", &ws_name),
                            uri: ns_node.child_text_or("uri", &format!("http://rustgeoserver.local/{ws_name}")),
                            isolated: ns_node.child_text("isolated").map(|s| s == "true").unwrap_or(false),
                        };
                        data.namespaces.insert(ns.prefix.clone(), ns);
                    }
                }

                // workspace-local styles
                self.load_styles_dir(&ws_dir.join("styles"), Some(&ws_name), &mut data, &mut id_to_style);

                // stores inside workspace
                if let Ok(st_entries) = fs::read_dir(&ws_dir) {
                    let mut st_dirs: Vec<PathBuf> = st_entries
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()) != Some("styles"))
                        .collect();
                    st_dirs.sort();
                    for st_dir in st_dirs {
                        if st_dir.join("datastore.xml").exists() {
                            if let Ok(ds_str) = fs::read_to_string(st_dir.join("datastore.xml")) {
                                if let Ok(ds_node) = XmlNode::parse(&ds_str) {
                                    let ds = parse_datastore_xml(&ds_node, &ws_name);
                                    let key = format!("{ws_name}:{}", ds.name);
                                    id_to_ds.insert(ds.id.clone(), (ws_name.clone(), ds.name.clone()));
                                    data.data_stores.insert(key, ds.clone());
                                    self.load_store_resources(
                                        &st_dir,
                                        &ws_name,
                                        &ds.name,
                                        LayerType::Vector,
                                        &id_to_style,
                                        &mut id_to_resource,
                                        &mut data,
                                    );
                                }
                            }
                        } else if st_dir.join("coveragestore.xml").exists() {
                            if let Ok(cs_str) = fs::read_to_string(st_dir.join("coveragestore.xml")) {
                                if let Ok(cs_node) = XmlNode::parse(&cs_str) {
                                    let cs = parse_coveragestore_xml(&cs_node, &ws_name);
                                    let key = format!("{ws_name}:{}", cs.name);
                                    id_to_cs.insert(cs.id.clone(), (ws_name.clone(), cs.name.clone()));
                                    data.coverage_stores.insert(key, cs.clone());
                                    self.load_store_resources(
                                        &st_dir,
                                        &ws_name,
                                        &cs.name,
                                        LayerType::Raster,
                                        &id_to_style,
                                        &mut id_to_resource,
                                        &mut data,
                                    );
                                }
                            }
                        } else if st_dir.join("wmsstore.xml").exists() {
                            if let Ok(ws_str) = fs::read_to_string(st_dir.join("wmsstore.xml")) {
                                if let Ok(ws_node) = XmlNode::parse(&ws_str) {
                                    let store = parse_wmsstore_xml(&ws_node, &ws_name);
                                    let key = format!("{ws_name}:{}", store.name);
                                    data.wms_stores.insert(key, store.clone());
                                    self.load_store_resources(
                                        &st_dir,
                                        &ws_name,
                                        &store.name,
                                        LayerType::Wms,
                                        &id_to_style,
                                        &mut id_to_resource,
                                        &mut data,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        // Ensure at least one default workspace marked
        if !data.workspaces.values().any(|w| w.is_default) {
            if let Some(first) = data.workspaces.values_mut().next() {
                first.is_default = true;
            }
        }

        // 5. global & workspace layer groups
        self.load_layer_groups_dir(&self.data_dir.join("layergroups"), None, &id_to_resource, &id_to_style, &mut data);
        for ws_name in data.workspaces.keys().cloned().collect::<Vec<_>>() {
            self.load_layer_groups_dir(
                &self.data_dir.join("workspaces").join(&ws_name).join("layergroups"),
                Some(&ws_name),
                &id_to_resource,
                &id_to_style,
                &mut data,
            );
        }

        let _ = (id_to_ws, id_to_ds, id_to_cs);
        *self.inner.write() = data;
        *self.cluster_token.write() = seen_token;
        self.revision.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn load_styles_dir(
        &self,
        dir: &Path,
        workspace: Option<&str>,
        data: &mut CatalogData,
        id_to_style: &mut BTreeMap<String, String>,
    ) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("xml"))
            .collect();
        files.sort();
        for p in files {
            let Ok(xml) = fs::read_to_string(&p) else { continue };
            let Ok(node) = XmlNode::parse(&xml) else { continue };
            let name = node.child_text_or(
                "name",
                p.file_stem().and_then(|s| s.to_str()).unwrap_or("style"),
            );
            let id = node.child_text_or("id", &new_id("StyleInfoImpl"));
            let format = node
                .child_text("format")
                .map(StyleFormat::from_str_lossy)
                .unwrap_or(StyleFormat::Sld);
            let filename = node.child_text_or("filename", &format!("{name}.{}", format.extension()));
            let lang_ver = node
                .child("languageVersion")
                .and_then(|v| v.child_text("version"))
                .unwrap_or("1.0.0")
                .to_string();
            let style = StyleInfo {
                id: id.clone(),
                name: name.clone(),
                workspace: workspace.map(|s| s.to_string()),
                filename,
                format,
                language_version: lang_ver,
                legend_url: None,
            };
            let key = style.prefixed_name();
            id_to_style.insert(id, key.clone());
            data.styles.insert(key, style);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn load_store_resources(
        &self,
        st_dir: &Path,
        ws_name: &str,
        store_name: &str,
        kind: LayerType,
        id_to_style: &BTreeMap<String, String>,
        id_to_resource: &mut BTreeMap<String, (String, String, LayerType)>,
        data: &mut CatalogData,
    ) {
        let Ok(entries) = fs::read_dir(st_dir) else { return };
        let mut rdirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        rdirs.sort();
        for rdir in rdirs {
            let (res_id, res_name) = match kind {
                LayerType::Vector => {
                    let ft_path = rdir.join("featuretype.xml");
                    if !ft_path.exists() { continue; }
                    let Ok(xml) = fs::read_to_string(&ft_path) else { continue };
                    let Ok(node) = XmlNode::parse(&xml) else { continue };
                    let ft = parse_featuretype_xml(&node, ws_name, store_name);
                    let key = format!("{ws_name}:{}", ft.name);
                    let tup = (ft.id.clone(), ft.name.clone());
                    id_to_resource.insert(ft.id.clone(), (ws_name.to_string(), ft.name.clone(), LayerType::Vector));
                    data.feature_types.insert(key, ft);
                    tup
                }
                LayerType::Raster => {
                    let cov_path = rdir.join("coverage.xml");
                    if !cov_path.exists() { continue; }
                    let Ok(xml) = fs::read_to_string(&cov_path) else { continue };
                    let Ok(node) = XmlNode::parse(&xml) else { continue };
                    let cov = parse_coverage_xml(&node, ws_name, store_name);
                    let key = format!("{ws_name}:{}", cov.name);
                    let tup = (cov.id.clone(), cov.name.clone());
                    id_to_resource.insert(cov.id.clone(), (ws_name.to_string(), cov.name.clone(), LayerType::Raster));
                    data.coverages.insert(key, cov);
                    tup
                }
                LayerType::Wms | LayerType::Wmts => {
                    let wl_path = rdir.join("wmslayer.xml");
                    if !wl_path.exists() { continue; }
                    let Ok(xml) = fs::read_to_string(&wl_path) else { continue };
                    let Ok(node) = XmlNode::parse(&xml) else { continue };
                    let wl = parse_wmslayer_xml(&node, ws_name, store_name);
                    let key = format!("{ws_name}:{}", wl.name);
                    let tup = (wl.id.clone(), wl.name.clone());
                    id_to_resource.insert(wl.id.clone(), (ws_name.to_string(), wl.name.clone(), LayerType::Wms));
                    data.wms_layers.insert(key, wl);
                    tup
                }
            };

            let layer_path = rdir.join("layer.xml");
            let mut layer = LayerInfo {
                id: new_id("LayerInfoImpl"),
                name: res_name.clone(),
                workspace: ws_name.to_string(),
                layer_type: kind,
                resource_id: res_id,
                resource_name: res_name.clone(),
                default_style: match kind {
                    LayerType::Raster => "raster".to_string(),
                    _ => "generic".to_string(),
                },
                styles: Vec::new(),
                enabled: true,
                advertised: true,
                queryable: true,
                path: "/".to_string(),
                attribution_title: None,
                attribution_href: None,
                gwc_enabled: true,
                gwc_gridsets: vec!["EPSG:4326".into(), "EPSG:900913".into()],
                gwc_formats: vec![
                    "image/png".into(),
                    "image/jpeg".into(),
                    "application/vnd.mapbox-vector-tile".into(),
                ],
                metadata: BTreeMap::new(),
            };
            if let Ok(xml) = fs::read_to_string(&layer_path) {
                if let Ok(lnode) = XmlNode::parse(&xml) {
                    layer.id = lnode.child_text_or("id", &layer.id);
                    layer.name = lnode.child_text_or("name", &layer.name);
                    layer.enabled = lnode.child_text("enabled").map(|s| s != "false").unwrap_or(true);
                    layer.advertised = lnode.child_text("advertised").map(|s| s != "false").unwrap_or(true);
                    layer.queryable = lnode.child_text("queryable").map(|s| s != "false").unwrap_or(true);
                    layer.path = lnode.child_text_or("path", "/");
                    if let Some(ds) = lnode.child("defaultStyle") {
                        if let Some(sid) = ds.child_text("id") {
                            if let Some(sname) = id_to_style.get(sid) {
                                layer.default_style = sname.clone();
                            }
                        } else if let Some(sname) = ds.child_text("name") {
                            layer.default_style = sname.to_string();
                        }
                    }
                    if let Some(st_list) = lnode.child("styles") {
                        for s in st_list.children_named("style") {
                            if let Some(sid) = s.child_text("id") {
                                if let Some(sname) = id_to_style.get(sid) {
                                    layer.styles.push(sname.clone());
                                }
                            } else if let Some(sname) = s.child_text("name") {
                                layer.styles.push(sname.to_string());
                            }
                        }
                    }
                    if let Some(attr) = lnode.child("attribution") {
                        layer.attribution_title = attr.child_text("title").map(|s| s.to_string());
                        layer.attribution_href = attr.child_text("href").map(|s| s.to_string());
                    }
                    if let Some(md) = lnode.child("metadata") {
                        for e in md.children_named("entry") {
                            if let Some(k) = e.attr("key") {
                                layer.metadata.insert(k.to_string(), e.text.clone());
                            }
                        }
                    }
                }
            }
            data.layers.insert(layer.prefixed_name(), layer);
        }
    }

    fn load_layer_groups_dir(
        &self,
        dir: &Path,
        workspace: Option<&str>,
        id_to_resource: &BTreeMap<String, (String, String, LayerType)>,
        id_to_style: &BTreeMap<String, String>,
        data: &mut CatalogData,
    ) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("xml"))
            .collect();
        files.sort();
        for p in files {
            let Ok(xml) = fs::read_to_string(&p) else { continue };
            let Ok(node) = XmlNode::parse(&xml) else { continue };
            let name = node.child_text_or(
                "name",
                p.file_stem().and_then(|s| s.to_str()).unwrap_or("group"),
            );
            let mut publishables = Vec::new();
            let mut style_names: Vec<Option<String>> = Vec::new();
            if let Some(st) = node.child("styles") {
                for s in st.children_named("style") {
                    if let Some(id) = s.child_text("id") {
                        style_names.push(id_to_style.get(id).cloned());
                    } else {
                        style_names.push(s.child_text("name").map(|v| v.to_string()));
                    }
                }
            }
            if let Some(pubs) = node.child("publishables") {
                for (i, pnode) in pubs.children_named("published").enumerate() {
                    let is_group = pnode.attr("type") == Some("layerGroup");
                    let lname = if let Some(n) = pnode.child_text("name") {
                        n.to_string()
                    } else if let Some(id) = pnode.child_text("id") {
                        // Look up layer by id or resource_id
                        data.layers
                            .values()
                            .find(|l| l.id == id || l.resource_id == id)
                            .map(|l| l.prefixed_name())
                            .or_else(|| {
                                id_to_resource
                                    .get(id)
                                    .map(|(w, r, _)| format!("{w}:{r}"))
                            })
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    if !lname.is_empty() {
                        publishables.push(LayerGroupEntry {
                            layer_name: lname,
                            style_name: style_names.get(i).cloned().flatten(),
                            is_group,
                        });
                    }
                }
            }
            let bounds = node
                .child("bounds")
                .map(parse_bbox_xml)
                .unwrap_or_default();
            let lg = LayerGroupInfo {
                id: node.child_text_or("id", &new_id("LayerGroupInfoImpl")),
                name,
                workspace: workspace.map(|s| s.to_string()),
                title: node.child_text_or("title", ""),
                abstract_text: node.child_text_or("abstractTxt", ""),
                mode: node
                    .child_text("mode")
                    .map(LayerGroupMode::from_str_lossy)
                    .unwrap_or(LayerGroupMode::Single),
                query_disabled: node.child_text("queryDisabled").map(|s| s == "true").unwrap_or(false),
                publishables,
                bounds,
                enabled: node.child_text("enabled").map(|s| s != "false").unwrap_or(true),
                advertised: node.child_text("advertised").map(|s| s != "false").unwrap_or(true),
            };
            data.layer_groups.insert(lg.prefixed_name(), lg);
        }
    }

    // --- Atomic XML Writers ---

    pub fn save_global(&self, global: &GlobalSettings) -> CoreResult<()> {
        let xml = format!(
            "<global>\n  <settings>\n    <id>SettingsInfoImpl-global</id>\n    <contact>\n      {}\n      {}\n      {}\n      {}\n      {}\n      {}\n      {}\n      {}\n      {}\n      {}\n    </contact>\n    {}\n    {}\n    {}\n    {}\n    {}\n    {}\n    {}\n    {}\n  </settings>\n  {}\n  {}\n  {}\n  <metadata>\n    <entry key=\"logRequestsEnabled\">{}</entry>\n    <entry key=\"loggingProfile\">{}</entry>\n  </metadata>\n</global>\n",
            tag("contactPerson", &global.contact.contact_person),
            tag("contactOrganization", &global.contact.contact_organization),
            tag("contactPosition", &global.contact.contact_position),
            tag("addressType", &global.contact.address_type),
            tag("addressCity", &global.contact.address_city),
            tag("addressState", &global.contact.address_state),
            tag("addressCountry", &global.contact.address_country),
            tag("contactEmail", &global.contact.contact_email),
            tag("onlineResource", &global.contact.online_resource),
            tag("welcome", &global.contact.welcome),
            tag("charset", &global.charset),
            tag("numDecimals", &global.num_decimals.to_string()),
            tag("onlineResource", &global.online_resource),
            global.proxy_base_url.as_deref().map(|u| tag("proxyBaseUrl", u)).unwrap_or_default(),
            tag("verbose", &global.verbose.to_string()),
            tag("verboseExceptions", &global.verbose_exceptions.to_string()),
            tag("localWorkspaceIncludesPrefix", &global.local_workspace_includes_prefix.to_string()),
            tag("webUIMode", &global.web_ui_mode),
            tag("updateSequence", &global.update_sequence.to_string()),
            tag("featureTypeCacheSize", &global.feature_type_cache_size.to_string()),
            tag("globalServices", &global.global_services.to_string()),
            global.log_requests_enabled,
            xml_escape(&global.logging_profile),
        );
        atomic_write(&self.data_dir.join("global.xml"), xml.as_bytes())?;
        self.write(|d| d.global = global.clone());
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn save_service(&self, svc: &ServiceInfo) -> CoreResult<()> {
        let root = svc.id.to_lowercase();
        let versions: String = svc
            .versions
            .iter()
            .map(|v| format!("    <org.geotools.util.Version><version>{}</version></org.geotools.util.Version>\n", xml_escape(v)))
            .collect();
        let keywords: String = svc
            .keywords
            .iter()
            .map(|k| format!("    {}\n", tag("string", k)))
            .collect();
        let meta: String = svc
            .metadata
            .iter()
            .map(|(k, v)| format!("    <entry key=\"{}\">{}</entry>\n", xml_escape(k), xml_escape(v)))
            .collect();
        let xml = format!(
            "<{root}>\n  {}\n  {}\n  {}\n  {}\n  {}\n  {}\n  {}\n  {}\n  {}\n  <versions>\n{versions}  </versions>\n  <keywords>\n{keywords}  </keywords>\n  {}\n  {}\n  <metadata>\n{meta}  </metadata>\n</{root}>\n",
            tag("id", &svc.id),
            tag("enabled", &svc.enabled.to_string()),
            tag("name", &svc.name),
            tag("title", &svc.title),
            tag("maintainer", &svc.maintainer),
            tag("abstrct", &svc.abstract_text),
            tag("accessConstraints", &svc.access_constraints),
            tag("fees", &svc.fees),
            tag("onlineResource", &svc.online_resource),
            tag("citeCompliant", &svc.cite_compliant.to_string()),
            tag("verbose", &svc.verbose.to_string()),
        );
        atomic_write(&self.data_dir.join(format!("{root}.xml")), xml.as_bytes())?;
        self.write(|d| match root.as_str() {
            "wms" => d.services.wms = svc.clone(),
            "wfs" => d.services.wfs = svc.clone(),
            "wcs" => d.services.wcs = svc.clone(),
            "wmts" => d.services.wmts = svc.clone(),
            "csw" => d.services.csw = svc.clone(),
            "wps" => d.services.wps = svc.clone(),
            "ogcapi" => d.services.ogcapi = svc.clone(),
            _ => {}
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn upsert_workspace(&self, ws: WorkspaceInfo, ns_uri: Option<String>) -> CoreResult<()> {
        let dir = self.data_dir.join("workspaces").join(&ws.name);
        fs::create_dir_all(&dir)?;
        let xml = format!(
            "<workspace>\n  {}\n  {}\n  {}\n</workspace>\n",
            tag("id", &ws.id),
            tag("name", &ws.name),
            tag("isolated", &ws.isolated.to_string()),
        );
        atomic_write(&dir.join("workspace.xml"), xml.as_bytes())?;
        let uri = ns_uri.unwrap_or_else(|| format!("http://rustgeoserver.local/{}", ws.name));
        let ns = NamespaceInfo {
            id: new_id("NamespaceInfoImpl"),
            prefix: ws.name.clone(),
            uri: uri.clone(),
            isolated: ws.isolated,
        };
        let ns_xml = format!(
            "<namespace>\n  {}\n  {}\n  {}\n  {}\n</namespace>\n",
            tag("id", &ns.id),
            tag("prefix", &ns.prefix),
            tag("uri", &ns.uri),
            tag("isolated", &ns.isolated.to_string()),
        );
        atomic_write(&dir.join("namespace.xml"), ns_xml.as_bytes())?;
        if ws.is_default {
            let def_xml = format!("<workspace>\n  {}\n</workspace>\n", tag("id", &ws.id));
            atomic_write(&self.data_dir.join("workspaces/default.xml"), def_xml.as_bytes())?;
        }
        self.write(|d| {
            if ws.is_default {
                for existing in d.workspaces.values_mut() {
                    existing.is_default = false;
                }
            }
            d.workspaces.insert(ws.name.clone(), ws);
            d.namespaces.entry(ns.prefix.clone()).or_insert(ns);
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn delete_workspace(&self, name: &str, recurse: bool) -> CoreResult<()> {
        let has_stores = self.read(|d| {
            d.data_stores.values().any(|s| s.workspace == name)
                || d.coverage_stores.values().any(|s| s.workspace == name)
                || d.wms_stores.values().any(|s| s.workspace == name)
        });
        if has_stores && !recurse {
            return Err(CoreError::InvalidInput("Workspace is not empty; pass recurse=true".into()));
        }
        let dir = self.data_dir.join("workspaces").join(name);
        if dir.exists() {
            fs::remove_dir_all(&dir)?;
        }
        self.write(|d| {
            d.workspaces.remove(name);
            d.namespaces.remove(name);
            d.data_stores.retain(|_, s| s.workspace != name);
            d.coverage_stores.retain(|_, s| s.workspace != name);
            d.wms_stores.retain(|_, s| s.workspace != name);
            d.feature_types.retain(|_, f| f.workspace != name);
            d.coverages.retain(|_, c| c.workspace != name);
            d.wms_layers.retain(|_, l| l.workspace != name);
            d.layers.retain(|_, l| l.workspace != name);
            d.layer_groups.retain(|_, g| g.workspace.as_deref() != Some(name));
            d.styles.retain(|_, s| s.workspace.as_deref() != Some(name));
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn upsert_datastore(&self, ds: DataStoreInfo) -> CoreResult<()> {
        let ws_id = self
            .read(|d| d.workspaces.get(&ds.workspace).map(|w| w.id.clone()))
            .ok_or_else(|| CoreError::NotFound(format!("Workspace '{}'", ds.workspace)))?;
        let dir = self.data_dir.join("workspaces").join(&ds.workspace).join(&ds.name);
        fs::create_dir_all(&dir)?;
        let params: String = ds
            .connection_parameters
            .iter()
            .map(|(k, v)| format!("    <entry key=\"{}\">{}</entry>\n", xml_escape(k), xml_escape(v)))
            .collect();
        let xml = format!(
            "<dataStore>\n  {}\n  {}\n  {}\n  {}\n  {}\n  <workspace><id>{}</id></workspace>\n  <connectionParameters>\n{params}  </connectionParameters>\n</dataStore>\n",
            tag("id", &ds.id),
            tag("name", &ds.name),
            tag("description", &ds.description),
            tag("type", &ds.store_type),
            tag("enabled", &ds.enabled.to_string()),
            xml_escape(&ws_id),
        );
        atomic_write(&dir.join("datastore.xml"), xml.as_bytes())?;
        self.write(|d| {
            d.data_stores.insert(format!("{}:{}", ds.workspace, ds.name), ds);
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn delete_datastore(&self, ws: &str, name: &str, recurse: bool) -> CoreResult<()> {
        let has_layers = self.read(|d| {
            d.feature_types
                .values()
                .any(|f| f.workspace == ws && f.store == name)
        });
        if has_layers && !recurse {
            return Err(CoreError::InvalidInput("DataStore is not empty; pass recurse=true".into()));
        }
        let dir = self.data_dir.join("workspaces").join(ws).join(name);
        if dir.exists() {
            fs::remove_dir_all(&dir)?;
        }
        self.write(|d| {
            d.data_stores.remove(&format!("{ws}:{name}"));
            let removed: Vec<String> = d
                .feature_types
                .iter()
                .filter(|(_, f)| f.workspace == ws && f.store == name)
                .map(|(k, _)| k.clone())
                .collect();
            for k in removed {
                d.feature_types.remove(&k);
                d.layers.remove(&k);
            }
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn upsert_coveragestore(&self, cs: CoverageStoreInfo) -> CoreResult<()> {
        let ws_id = self
            .read(|d| d.workspaces.get(&cs.workspace).map(|w| w.id.clone()))
            .ok_or_else(|| CoreError::NotFound(format!("Workspace '{}'", cs.workspace)))?;
        let dir = self.data_dir.join("workspaces").join(&cs.workspace).join(&cs.name);
        fs::create_dir_all(&dir)?;
        let xml = format!(
            "<coverageStore>\n  {}\n  {}\n  {}\n  {}\n  {}\n  <workspace><id>{}</id></workspace>\n  {}\n</coverageStore>\n",
            tag("id", &cs.id),
            tag("name", &cs.name),
            tag("description", &cs.description),
            tag("type", &cs.store_type),
            tag("enabled", &cs.enabled.to_string()),
            xml_escape(&ws_id),
            tag("url", &cs.url),
        );
        atomic_write(&dir.join("coveragestore.xml"), xml.as_bytes())?;
        self.write(|d| {
            d.coverage_stores.insert(format!("{}:{}", cs.workspace, cs.name), cs);
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn upsert_wmsstore(&self, ws_store: WmsStoreInfo) -> CoreResult<()> {
        let ws_id = self
            .read(|d| d.workspaces.get(&ws_store.workspace).map(|w| w.id.clone()))
            .ok_or_else(|| CoreError::NotFound(format!("Workspace '{}'", ws_store.workspace)))?;
        let dir = self.data_dir.join("workspaces").join(&ws_store.workspace).join(&ws_store.name);
        fs::create_dir_all(&dir)?;
        let xml = format!(
            "<wmsStore>\n  {}\n  {}\n  {}\n  {}\n  <workspace><id>{}</id></workspace>\n  {}\n  {}\n  {}\n</wmsStore>\n",
            tag("id", &ws_store.id),
            tag("name", &ws_store.name),
            tag("description", &ws_store.description),
            tag("enabled", &ws_store.enabled.to_string()),
            xml_escape(&ws_id),
            tag("capabilitiesURL", &ws_store.capabilities_url),
            tag("maxConnections", &ws_store.max_connections.to_string()),
            tag("readTimeout", &ws_store.read_timeout.to_string()),
        );
        atomic_write(&dir.join("wmsstore.xml"), xml.as_bytes())?;
        self.write(|d| {
            d.wms_stores.insert(format!("{}:{}", ws_store.workspace, ws_store.name), ws_store);
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn upsert_featuretype_and_layer(&self, ft: FeatureTypeInfo, layer: LayerInfo) -> CoreResult<()> {
        let dir = self
            .data_dir
            .join("workspaces")
            .join(&ft.workspace)
            .join(&ft.store)
            .join(&ft.name);
        fs::create_dir_all(&dir)?;
        let kw: String = ft.keywords.iter().map(|k| format!("    {}\n", tag("string", k))).collect();
        let attrs: String = ft
            .attributes
            .iter()
            .map(|a| {
                format!(
                    "    <attribute><name>{}</name><minOccurs>{}</minOccurs><maxOccurs>{}</maxOccurs><nillable>{}</nillable>{}</attribute>\n",
                    xml_escape(&a.name),
                    a.min_occurs,
                    a.max_occurs,
                    a.nillable,
                    a.binding.as_deref().map(|b| tag("binding", b)).unwrap_or_default(),
                )
            })
            .collect();
        let meta: String = ft
            .metadata
            .iter()
            .map(|(k, v)| format!("    <entry key=\"{}\">{}</entry>\n", xml_escape(k), xml_escape(v)))
            .collect();
        let xml = format!(
            "<featureType>\n  {}\n  {}\n  {}\n  {}\n  {}\n  <keywords>\n{kw}  </keywords>\n  {}\n  {}\n  {}\n  {}\n  {}\n  {}\n  {}\n  {}\n  <metadata>\n{meta}  </metadata>\n  <attributes>\n{attrs}  </attributes>\n</featureType>\n",
            tag("id", &ft.id),
            tag("name", &ft.name),
            tag("nativeName", &ft.native_name),
            tag("title", &ft.title),
            tag("abstract", &ft.abstract_text),
            tag("srs", &ft.srs),
            format_bbox_xml("nativeBoundingBox", &ft.native_bbox),
            format_bbox_xml("latLonBoundingBox", &ft.lat_lon_bbox),
            tag("projectionPolicy", ft.projection_policy.as_str()),
            tag("enabled", &ft.enabled.to_string()),
            tag("advertised", &ft.advertised.to_string()),
            tag("maxFeatures", &ft.max_features.to_string()),
            ft.cql_filter.as_deref().map(|c| tag("cqlFilter", c)).unwrap_or_default(),
        );
        atomic_write(&dir.join("featuretype.xml"), xml.as_bytes())?;
        self.write_layer_xml(&dir, &layer)?;
        self.write(|d| {
            d.feature_types.insert(format!("{}:{}", ft.workspace, ft.name), ft);
            d.layers.insert(layer.prefixed_name(), layer);
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn upsert_coverage_and_layer(&self, cov: CoverageInfo, layer: LayerInfo) -> CoreResult<()> {
        let dir = self
            .data_dir
            .join("workspaces")
            .join(&cov.workspace)
            .join(&cov.store)
            .join(&cov.name);
        fs::create_dir_all(&dir)?;
        let kw: String = cov.keywords.iter().map(|k| format!("    {}\n", tag("string", k))).collect();
        let xml = format!(
            "<coverage>\n  {}\n  {}\n  {}\n  {}\n  {}\n  <keywords>\n{kw}  </keywords>\n  {}\n  {}\n  {}\n  {}\n  {}\n  {}\n</coverage>\n",
            tag("id", &cov.id),
            tag("name", &cov.name),
            tag("nativeName", &cov.native_name),
            tag("title", &cov.title),
            tag("abstract", &cov.abstract_text),
            tag("srs", &cov.srs),
            format_bbox_xml("nativeBoundingBox", &cov.native_bbox),
            format_bbox_xml("latLonBoundingBox", &cov.lat_lon_bbox),
            tag("nativeFormat", &cov.native_format),
            tag("enabled", &cov.enabled.to_string()),
            tag("advertised", &cov.advertised.to_string()),
        );
        atomic_write(&dir.join("coverage.xml"), xml.as_bytes())?;
        self.write_layer_xml(&dir, &layer)?;
        self.write(|d| {
            d.coverages.insert(format!("{}:{}", cov.workspace, cov.name), cov);
            d.layers.insert(layer.prefixed_name(), layer);
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn save_layer(&self, layer: LayerInfo) -> CoreResult<()> {
        let store_name = self.read(|d| {
            let key = layer.prefixed_name();
            d.feature_types
                .get(&key)
                .map(|f| f.store.clone())
                .or_else(|| d.coverages.get(&key).map(|c| c.store.clone()))
                .or_else(|| d.wms_layers.get(&key).map(|w| w.store.clone()))
        });
        if let Some(store) = store_name {
            let dir = self
                .data_dir
                .join("workspaces")
                .join(&layer.workspace)
                .join(store)
                .join(&layer.resource_name);
            fs::create_dir_all(&dir)?;
            self.write_layer_xml(&dir, &layer)?;
        }
        self.write(|d| {
            d.layers.insert(layer.prefixed_name(), layer);
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn delete_layer(&self, prefixed: &str) -> CoreResult<()> {
        let (ws, store, res) = self.read(|d| {
            if let Some(ft) = d.feature_types.get(prefixed) {
                return Some((ft.workspace.clone(), ft.store.clone(), ft.name.clone()));
            }
            if let Some(cov) = d.coverages.get(prefixed) {
                return Some((cov.workspace.clone(), cov.store.clone(), cov.name.clone()));
            }
            if let Some(wl) = d.wms_layers.get(prefixed) {
                return Some((wl.workspace.clone(), wl.store.clone(), wl.name.clone()));
            }
            None
        }).ok_or_else(|| CoreError::NotFound(format!("Layer '{prefixed}'")))?;
        let dir = self.data_dir.join("workspaces").join(ws).join(store).join(res);
        if dir.exists() {
            fs::remove_dir_all(&dir)?;
        }
        self.write(|d| {
            d.layers.remove(prefixed);
            d.feature_types.remove(prefixed);
            d.coverages.remove(prefixed);
            d.wms_layers.remove(prefixed);
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    fn write_layer_xml(&self, dir: &Path, layer: &LayerInfo) -> CoreResult<()> {
        let styles_xml: String = layer
            .styles
            .iter()
            .map(|s| format!("    <style><name>{}</name></style>\n", xml_escape(s)))
            .collect();
        let meta_xml: String = layer
            .metadata
            .iter()
            .map(|(k, v)| format!("    <entry key=\"{}\">{}</entry>\n", xml_escape(k), xml_escape(v)))
            .collect();
        let xml = format!(
            "<layer>\n  {}\n  {}\n  {}\n  {}\n  <defaultStyle><name>{}</name></defaultStyle>\n  <styles>\n{styles_xml}  </styles>\n  <resource class=\"{}\"><id>{}</id></resource>\n  {}\n  {}\n  {}\n  <metadata>\n{meta_xml}  </metadata>\n</layer>\n",
            tag("name", &layer.name),
            tag("id", &layer.id),
            tag("path", &layer.path),
            tag("type", layer.layer_type.as_str()),
            xml_escape(&layer.default_style),
            match layer.layer_type {
                LayerType::Raster => "coverage",
                LayerType::Wms => "wmsLayer",
                _ => "featureType",
            },
            xml_escape(&layer.resource_id),
            tag("enabled", &layer.enabled.to_string()),
            tag("advertised", &layer.advertised.to_string()),
            tag("queryable", &layer.queryable.to_string()),
        );
        atomic_write(&dir.join("layer.xml"), xml.as_bytes())
    }

    pub fn upsert_style(&self, style: StyleInfo, content: &str) -> CoreResult<()> {
        let dir = match &style.workspace {
            Some(ws) if !ws.is_empty() => self.data_dir.join("workspaces").join(ws).join("styles"),
            _ => self.data_dir.join("styles"),
        };
        fs::create_dir_all(&dir)?;
        atomic_write(&dir.join(&style.filename), content.as_bytes())?;
        let xml = format!(
            "<style>\n  {}\n  {}\n  {}\n  <languageVersion><version>{}</version></languageVersion>\n  {}\n</style>\n",
            tag("id", &style.id),
            tag("name", &style.name),
            tag("format", style.format.as_str()),
            xml_escape(&style.language_version),
            tag("filename", &style.filename),
        );
        atomic_write(&dir.join(format!("{}.xml", style.name)), xml.as_bytes())?;
        self.write(|d| {
            d.styles.insert(style.prefixed_name(), style);
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn delete_style(&self, name: &str) -> CoreResult<()> {
        let info = self
            .find_style(name)
            .ok_or_else(|| CoreError::NotFound(format!("Style '{name}'")))?;
        let content_path = self.style_file_path(&info);
        let xml_path = content_path.with_file_name(format!("{}.xml", info.name));
        let _ = fs::remove_file(&content_path);
        let _ = fs::remove_file(&xml_path);
        self.write(|d| {
            d.styles.remove(&info.prefixed_name());
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn upsert_layer_group(&self, lg: LayerGroupInfo) -> CoreResult<()> {
        let dir = match &lg.workspace {
            Some(ws) if !ws.is_empty() => self.data_dir.join("workspaces").join(ws).join("layergroups"),
            _ => self.data_dir.join("layergroups"),
        };
        fs::create_dir_all(&dir)?;
        let pubs: String = lg
            .publishables
            .iter()
            .map(|p| {
                format!(
                    "    <published type=\"{}\"><name>{}</name></published>\n",
                    if p.is_group { "layerGroup" } else { "layer" },
                    xml_escape(&p.layer_name)
                )
            })
            .collect();
        let styles: String = lg
            .publishables
            .iter()
            .map(|p| match &p.style_name {
                Some(s) => format!("    <style><name>{}</name></style>\n", xml_escape(s)),
                None => "    <style/>\n".to_string(),
            })
            .collect();
        let xml = format!(
            "<layerGroup>\n  {}\n  {}\n  {}\n  {}\n  {}\n  {}\n  {}\n  {}\n  <publishables>\n{pubs}  </publishables>\n  <styles>\n{styles}  </styles>\n  {}\n</layerGroup>\n",
            tag("id", &lg.id),
            tag("name", &lg.name),
            tag("title", &lg.title),
            tag("abstractTxt", &lg.abstract_text),
            tag("mode", lg.mode.as_str()),
            tag("queryDisabled", &lg.query_disabled.to_string()),
            tag("enabled", &lg.enabled.to_string()),
            tag("advertised", &lg.advertised.to_string()),
            format_bbox_xml("bounds", &lg.bounds),
        );
        atomic_write(&dir.join(format!("{}.xml", lg.name)), xml.as_bytes())?;
        self.write(|d| {
            d.layer_groups.insert(lg.prefixed_name(), lg);
        });
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn delete_layer_group(&self, name: &str) -> CoreResult<()> {
        let info = self
            .find_layer_group(name)
            .ok_or_else(|| CoreError::NotFound(format!("LayerGroup '{name}'")))?;
        let dir = match &info.workspace {
            Some(ws) if !ws.is_empty() => self.data_dir.join("workspaces").join(ws).join("layergroups"),
            _ => self.data_dir.join("layergroups"),
        };
        let _ = fs::remove_file(dir.join(format!("{}.xml", info.name)));
        self.write(|d| {
            d.layer_groups.remove(&info.prefixed_name());
        });
        self.mark_cluster_dirty();
        Ok(())
    }
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> CoreResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp.{}",
        path.extension().and_then(|e| e.to_str()).unwrap_or("dat"),
        uuid::Uuid::new_v4().simple()
    ));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn load_service_xml(path: &Path, target: &mut ServiceInfo) {
    let Ok(xml) = fs::read_to_string(path) else { return };
    let Ok(node) = XmlNode::parse(&xml) else { return };
    target.enabled = node.child_text("enabled").map(|s| s != "false").unwrap_or(target.enabled);
    target.name = node.child_text_or("name", &target.name);
    target.title = node.child_text_or("title", &target.title);
    target.abstract_text = node.child_text_or("abstrct", &target.abstract_text);
    target.maintainer = node.child_text_or("maintainer", &target.maintainer);
    target.online_resource = node.child_text_or("onlineResource", &target.online_resource);
    target.access_constraints = node.child_text_or("accessConstraints", &target.access_constraints);
    target.fees = node.child_text_or("fees", &target.fees);
    target.cite_compliant = node.child_text("citeCompliant").map(|s| s == "true").unwrap_or(false);
    target.verbose = node.child_text("verbose").map(|s| s == "true").unwrap_or(false);
    if let Some(kw) = node.child("keywords") {
        let items: Vec<String> = kw.children_named("string").map(|c| c.text.clone()).collect();
        if !items.is_empty() {
            target.keywords = items;
        }
    }
    if let Some(vers) = node.child("versions") {
        let items: Vec<String> = vers
            .children
            .iter()
            .filter_map(|c| c.child_text("version").map(|s| s.to_string()))
            .collect();
        if !items.is_empty() {
            target.versions = items;
        }
    }
    if let Some(md) = node.child("metadata") {
        for e in md.children_named("entry") {
            if let Some(k) = e.attr("key") {
                target.metadata.insert(k.to_string(), e.text.clone());
            }
        }
    }
}

fn parse_global_xml(node: &XmlNode, g: &mut GlobalSettings) {
    if let Some(s) = node.child("settings") {
        if let Some(c) = s.child("contact") {
            g.contact.contact_person = c.child_text_or("contactPerson", &g.contact.contact_person);
            g.contact.contact_organization = c.child_text_or("contactOrganization", &g.contact.contact_organization);
            g.contact.contact_position = c.child_text_or("contactPosition", &g.contact.contact_position);
            g.contact.address_type = c.child_text_or("addressType", &g.contact.address_type);
            g.contact.address_city = c.child_text_or("addressCity", &g.contact.address_city);
            g.contact.address_state = c.child_text_or("addressState", &g.contact.address_state);
            g.contact.address_country = c.child_text_or("addressCountry", &g.contact.address_country);
            g.contact.contact_email = c.child_text_or("contactEmail", &g.contact.contact_email);
            g.contact.online_resource = c.child_text_or("onlineResource", &g.contact.online_resource);
            g.contact.welcome = c.child_text_or("welcome", &g.contact.welcome);
        }
        g.charset = s.child_text_or("charset", &g.charset);
        if let Some(n) = s.child_text("numDecimals").and_then(|v| v.parse().ok()) {
            g.num_decimals = n;
        }
        g.online_resource = s.child_text_or("onlineResource", &g.online_resource);
        g.proxy_base_url = s.child_text("proxyBaseUrl").map(|v| v.to_string());
        g.verbose = s.child_text("verbose").map(|v| v == "true").unwrap_or(g.verbose);
        g.verbose_exceptions = s.child_text("verboseExceptions").map(|v| v == "true").unwrap_or(g.verbose_exceptions);
        g.local_workspace_includes_prefix = s
            .child_text("localWorkspaceIncludesPrefix")
            .map(|v| v == "true")
            .unwrap_or(g.local_workspace_includes_prefix);
    }
    if let Some(u) = node.child_text("updateSequence").and_then(|v| v.parse().ok()) {
        g.update_sequence = u;
    }
    g.global_services = node.child_text("globalServices").map(|v| v != "false").unwrap_or(true);
    g.web_ui_mode = node.child_text_or("webUIMode", &g.web_ui_mode);
}

fn parse_datastore_xml(node: &XmlNode, ws_name: &str) -> DataStoreInfo {
    let mut params = BTreeMap::new();
    if let Some(cp) = node.child("connectionParameters") {
        for e in cp.children_named("entry") {
            if let Some(k) = e.attr("key") {
                params.insert(k.to_string(), e.text.clone());
            }
        }
    }
    let store_type = node
        .child_text("type")
        .map(|s| s.to_string())
        .or_else(|| params.get("dbtype").cloned())
        .unwrap_or_else(|| "Shapefile".to_string());
    DataStoreInfo {
        id: node.child_text_or("id", &new_id("DataStoreInfoImpl")),
        name: node.child_text_or("name", "store"),
        workspace: ws_name.to_string(),
        description: node.child_text_or("description", ""),
        store_type,
        enabled: node.child_text("enabled").map(|s| s != "false").unwrap_or(true),
        connection_parameters: params,
        metadata: BTreeMap::new(),
    }
}

fn parse_coveragestore_xml(node: &XmlNode, ws_name: &str) -> CoverageStoreInfo {
    CoverageStoreInfo {
        id: node.child_text_or("id", &new_id("CoverageStoreInfoImpl")),
        name: node.child_text_or("name", "covstore"),
        workspace: ws_name.to_string(),
        description: node.child_text_or("description", ""),
        store_type: node.child_text_or("type", "GeoTIFF"),
        enabled: node.child_text("enabled").map(|s| s != "false").unwrap_or(true),
        url: node.child_text_or("url", ""),
        metadata: BTreeMap::new(),
    }
}

fn parse_wmsstore_xml(node: &XmlNode, ws_name: &str) -> WmsStoreInfo {
    WmsStoreInfo {
        id: node.child_text_or("id", &new_id("WMSStoreInfoImpl")),
        name: node.child_text_or("name", "wmsstore"),
        workspace: ws_name.to_string(),
        description: node.child_text_or("description", ""),
        enabled: node.child_text("enabled").map(|s| s != "false").unwrap_or(true),
        capabilities_url: node.child_text_or("capabilitiesURL", ""),
        username: node.child_text("user").map(|s| s.to_string()),
        password: node.child_text("password").map(|s| s.to_string()),
        max_connections: node.child_text("maxConnections").and_then(|s| s.parse().ok()).unwrap_or(6),
        read_timeout: node.child_text("readTimeout").and_then(|s| s.parse().ok()).unwrap_or(60),
        metadata: BTreeMap::new(),
    }
}

fn parse_featuretype_xml(node: &XmlNode, ws_name: &str, store_name: &str) -> FeatureTypeInfo {
    let mut attributes = Vec::new();
    if let Some(list) = node.child("attributes") {
        for a in list.children_named("attribute") {
            attributes.push(AttributeTypeInfo {
                name: a.child_text_or("name", ""),
                min_occurs: a.child_text("minOccurs").and_then(|s| s.parse().ok()).unwrap_or(0),
                max_occurs: a.child_text("maxOccurs").and_then(|s| s.parse().ok()).unwrap_or(1),
                nillable: a.child_text("nillable").map(|s| s != "false").unwrap_or(true),
                binding: a.child_text("binding").map(|s| s.to_string()),
            });
        }
    }
    let mut metadata = BTreeMap::new();
    if let Some(md) = node.child("metadata") {
        for e in md.children_named("entry") {
            if let Some(k) = e.attr("key") {
                metadata.insert(k.to_string(), e.text.clone());
            }
        }
    }
    let keywords = node
        .child("keywords")
        .map(|k| k.children_named("string").map(|s| s.text.clone()).collect())
        .unwrap_or_default();
    let name = node.child_text_or("name", "layer");
    let native_bbox = node.child("nativeBoundingBox").map(parse_bbox_xml).unwrap_or_default();
    let lat_lon_bbox = node.child("latLonBoundingBox").map(parse_bbox_xml).unwrap_or_else(|| native_bbox.clone());
    let sql_view = metadata.get("JDBC_VIRTUAL_TABLE").cloned();
    FeatureTypeInfo {
        id: node.child_text_or("id", &new_id("FeatureTypeInfoImpl")),
        name: name.clone(),
        native_name: node.child_text_or("nativeName", &name),
        workspace: ws_name.to_string(),
        store: store_name.to_string(),
        namespace_id: node.child("namespace").and_then(|n| n.child_text("id")).map(|s| s.to_string()),
        title: node.child_text_or("title", &name),
        abstract_text: node
            .child_text("abstract")
            .or_else(|| node.child_text("abstractTxt"))
            .unwrap_or("")
            .to_string(),
        keywords,
        native_crs: node.child_text("nativeCRS").map(|s| s.to_string()),
        srs: node.child_text_or("srs", "EPSG:4326"),
        native_bbox,
        lat_lon_bbox,
        projection_policy: node
            .child_text("projectionPolicy")
            .map(ProjectionPolicy::from_str_lossy)
            .unwrap_or(ProjectionPolicy::ForceDeclared),
        enabled: node.child_text("enabled").map(|s| s != "false").unwrap_or(true),
        advertised: node.child_text("advertised").map(|s| s != "false").unwrap_or(true),
        max_features: node.child_text("maxFeatures").and_then(|s| s.parse().ok()).unwrap_or(0),
        num_decimals: node.child_text("numDecimals").and_then(|s| s.parse().ok()).unwrap_or(0),
        cql_filter: node.child_text("cqlFilter").map(|s| s.to_string()),
        attributes,
        metadata,
        sql_view,
    }
}

fn parse_coverage_xml(node: &XmlNode, ws_name: &str, store_name: &str) -> CoverageInfo {
    let name = node.child_text_or("name", "coverage");
    let native_bbox = node.child("nativeBoundingBox").map(parse_bbox_xml).unwrap_or_default();
    let lat_lon_bbox = node.child("latLonBoundingBox").map(parse_bbox_xml).unwrap_or_else(|| native_bbox.clone());
    let keywords = node
        .child("keywords")
        .map(|k| k.children_named("string").map(|s| s.text.clone()).collect())
        .unwrap_or_default();
    let supported_formats = node
        .child("supportedFormats")
        .map(|sf| sf.children_named("string").map(|s| s.text.clone()).collect())
        .unwrap_or_else(|| vec!["GeoTIFF".into(), "ArcGrid".into(), "PNG".into(), "JPEG".into()]);
    CoverageInfo {
        id: node.child_text_or("id", &new_id("CoverageInfoImpl")),
        name: name.clone(),
        native_name: node.child_text_or("nativeName", &name),
        workspace: ws_name.to_string(),
        store: store_name.to_string(),
        namespace_id: node.child("namespace").and_then(|n| n.child_text("id")).map(|s| s.to_string()),
        title: node.child_text_or("title", &name),
        abstract_text: node.child_text_or("abstract", ""),
        keywords,
        native_crs: node.child_text("nativeCRS").map(|s| s.to_string()),
        srs: node.child_text_or("srs", "EPSG:4326"),
        native_bbox,
        lat_lon_bbox,
        native_format: node.child_text_or("nativeFormat", "GeoTIFF"),
        supported_formats,
        default_interpolation: node.child_text_or("defaultInterpolationMethod", "nearest neighbor"),
        enabled: node.child_text("enabled").map(|s| s != "false").unwrap_or(true),
        advertised: node.child_text("advertised").map(|s| s != "false").unwrap_or(true),
        grid_width: 0,
        grid_height: 0,
        bands: 1,
        metadata: BTreeMap::new(),
    }
}

fn parse_wmslayer_xml(node: &XmlNode, ws_name: &str, store_name: &str) -> WmsLayerInfo {
    let name = node.child_text_or("name", "wmslayer");
    let native_bbox = node.child("nativeBoundingBox").map(parse_bbox_xml).unwrap_or_default();
    let lat_lon_bbox = node.child("latLonBoundingBox").map(parse_bbox_xml).unwrap_or_else(|| native_bbox.clone());
    WmsLayerInfo {
        id: node.child_text_or("id", &new_id("WMSLayerInfoImpl")),
        name: name.clone(),
        native_name: node.child_text_or("nativeName", &name),
        workspace: ws_name.to_string(),
        store: store_name.to_string(),
        title: node.child_text_or("title", &name),
        abstract_text: node.child_text_or("abstract", ""),
        srs: node.child_text_or("srs", "EPSG:4326"),
        native_bbox,
        lat_lon_bbox,
        enabled: node.child_text("enabled").map(|s| s != "false").unwrap_or(true),
        advertised: node.child_text("advertised").map(|s| s != "false").unwrap_or(true),
    }
}

fn parse_bbox_xml(node: &XmlNode) -> BoundingBox {
    let minx = node.child_text("minx").and_then(|s| s.parse().ok()).unwrap_or(-180.0);
    let miny = node.child_text("miny").and_then(|s| s.parse().ok()).unwrap_or(-90.0);
    let maxx = node.child_text("maxx").and_then(|s| s.parse().ok()).unwrap_or(180.0);
    let maxy = node.child_text("maxy").and_then(|s| s.parse().ok()).unwrap_or(90.0);
    let crs = node
        .child_text("crs")
        .map(|s| {
            if s.starts_with("EPSG:") || s.starts_with("CRS:") {
                s.to_string()
            } else {
                crate::crs::CrsRegistry::new().guess_from_wkt(s)
            }
        })
        .unwrap_or_else(|| "EPSG:4326".to_string());
    BoundingBox::new(minx, miny, maxx, maxy, crs)
}

fn format_bbox_xml(tag_name: &str, bb: &BoundingBox) -> String {
    format!(
        "<{tag_name}>\n    <minx>{}</minx>\n    <maxx>{}</maxx>\n    <miny>{}</miny>\n    <maxy>{}</maxy>\n    <crs>{}</crs>\n  </{tag_name}>",
        bb.minx,
        bb.maxx,
        bb.miny,
        bb.maxy,
        xml_escape(&bb.crs)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn test_catalog_roundtrip_tempdir() {
        let tmp = tempfile::tempdir().unwrap();
        let cat = Catalog::load_or_init(tmp.path()).unwrap();
        let ws = WorkspaceInfo {
            id: new_id("ws"),
            name: "demo".into(),
            isolated: false,
            is_default: true,
            date_created: None,
            date_modified: None,
        };
        cat.upsert_workspace(ws, Some("http://example.com/demo".into())).unwrap();
        let cat2 = Catalog::load_or_init(tmp.path()).unwrap();
        assert!(cat2.read(|d| d.workspaces.contains_key("demo")));
        assert_eq!(
            cat2.read(|d| d.namespaces.get("demo").unwrap().uri.clone()),
            "http://example.com/demo"
        );
    }

    #[test]
    fn test_loads_real_geoserver_release_data_dir() {
        let gs_data = Path::new("/home/geo/rustgeoserver/reference/geoserver/data/release");
        if gs_data.exists() {
            let cat = Catalog::load_or_init(gs_data).unwrap();
            let (ws_n, ds_n, cs_n, layer_n, lg_n, style_n) = cat.read(|d| {
                (
                    d.workspaces.len(),
                    d.data_stores.len(),
                    d.coverage_stores.len(),
                    d.layers.len(),
                    d.layer_groups.len(),
                    d.styles.len(),
                )
            });
            assert!(ws_n >= 4, "ws={ws_n}");
            assert!(ds_n >= 4, "ds={ds_n}");
            assert!(cs_n >= 3, "cs={cs_n}");
            assert!(layer_n >= 15, "layers={layer_n}");
            assert!(lg_n >= 3, "groups={lg_n}");
            assert!(style_n >= 20, "styles={style_n}");
            assert!(cat.find_layer("topp:states").is_some());
            assert!(cat.find_layer("sf:roads").is_some());
            assert!(cat.find_layer("sf:sfdem").is_some());
        }
    }
}
