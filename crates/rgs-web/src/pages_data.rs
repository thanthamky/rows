use crate::i18n;
use crate::layout::{admin_required_box, esc, render_layout, render_layout_with_nav};
use rgs_core::LayerType;
use rgs_ows::AppServices;
use rgs_security::AuthContext;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone)]
pub struct ListQuery {
    pub q: String,
    pub name: String,
    pub ws: String,
    pub kind: String,
    pub page: usize,
    pub size: usize,
}

impl Default for ListQuery {
    fn default() -> Self {
        Self { q: String::new(), name: String::new(), ws: String::new(), kind: String::new(), page: 1, size: 10 }
    }
}

impl ListQuery {
    pub fn from_params(p: &BTreeMap<String, String>) -> Self {
        let size = p.get("size").and_then(|s| s.parse::<usize>().ok()).unwrap_or(10);
        let size = match size {
            10 | 25 | 50 | 100 => size,
            _ => 10,
        };
        let page = p.get("page").and_then(|s| s.parse::<usize>().ok()).unwrap_or(1).max(1);
        Self {
            q: p.get("q").map(|s| s.trim().to_string()).unwrap_or_default(),
            name: p.get("name").map(|s| s.trim().to_string()).unwrap_or_default(),
            ws: p.get("ws").map(|s| s.trim().to_string()).unwrap_or_default(),
            kind: p.get("type").map(|s| s.trim().to_string()).unwrap_or_default(),
            page,
            size,
        }
    }

    fn url_for_page(&self, base_path: &str, page: usize) -> String {
        let enc = |s: &str| percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string();
        let mut qs = format!("page={page}&size={}", self.size);
        if !self.q.is_empty() { qs.push_str(&format!("&q={}", enc(&self.q))); }
        if !self.name.is_empty() { qs.push_str(&format!("&name={}", enc(&self.name))); }
        if !self.ws.is_empty() { qs.push_str(&format!("&ws={}", enc(&self.ws))); }
        if !self.kind.is_empty() { qs.push_str(&format!("&type={}", enc(&self.kind))); }
        format!("{base_path}?{qs}")
    }
}

fn enc_param(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

fn matches_ci(haystack: &str, needle: &str) -> bool {
    needle.is_empty() || haystack.to_lowercase().contains(&needle.to_lowercase())
}

fn render_filter_bar(
    action: &str,
    lq: &ListQuery,
    ws_options: Option<&[String]>,
    kind_label: &str,
    kind_options: &[(String, String)],
    name_placeholder: &str,
) -> String {
    let ws_html = if let Some(list) = ws_options {
        let mut opts = format!(
            r#"<option value=""{}>{}</option>"#,
            if lq.ws.is_empty() { " selected" } else { "" },
            esc(&i18n::tr("common.all_workspaces"))
        );
        for w in list {
            let sel = if lq.ws.eq_ignore_ascii_case(w) { " selected" } else { "" };
            let label = if w == "__global__" { i18n::tr("common.global_ws") } else { w.clone() };
            opts.push_str(&format!(r#"<option value="{}"{sel}>{}</option>"#, esc(w), esc(&label)));
        }
        format!(r#"<div class="filter-field"><label>{}</label><select name="ws">{opts}</select></div>"#, esc(&i18n::tr("common.workspace")))
    } else {
        String::new()
    };

    let kind_html = if !kind_options.is_empty() {
        let mut opts = format!(
            r#"<option value=""{}>{}</option>"#,
            if lq.kind.is_empty() { " selected" } else { "" },
            esc(&i18n::tr("common.all"))
        );
        for (val, label) in kind_options {
            let sel = if lq.kind.eq_ignore_ascii_case(val) { " selected" } else { "" };
            opts.push_str(&format!(r#"<option value="{}"{sel}>{}</option>"#, esc(val), esc(label)));
        }
        format!(r#"<div class="filter-field"><label>{}</label><select name="type">{opts}</select></div>"#, esc(kind_label))
    } else {
        String::new()
    };

    let per_page = i18n::tr("common.per_page");
    let size_opts: String = [10usize, 25, 50, 100]
        .iter()
        .map(|n| {
            let sel = if lq.size == *n { " selected" } else { "" };
            format!(r#"<option value="{n}"{sel}>{n} {}</option>"#, esc(&per_page))
        })
        .collect();

    format!(
        r#"<form method="get" action="{action}" class="filter-bar">
  <div class="filter-field grow"><label>{lbl_search}</label><input name="q" value="{}" placeholder="{ph_search}"/></div>
  <div class="filter-field"><label>{lbl_name}</label><input name="name" value="{}" placeholder="{}"/></div>
  {ws_html}
  {kind_html}
  <div class="filter-field" style="min-width:105px"><label>{lbl_show}</label><select name="size">{size_opts}</select></div>
  <input type="hidden" name="page" value="1"/>
  <button type="submit" class="btn btn-primary btn-sm" style="height:34px">{lbl_filter}</button>
  <a class="btn btn-sm" href="{action}" style="height:34px">{lbl_reset}</a>
</form>"#,
        esc(&lq.q),
        esc(&lq.name),
        esc(name_placeholder),
        lbl_search = esc(&i18n::tr("common.search")),
        ph_search = esc(&i18n::tr("common.search_placeholder")),
        lbl_name = esc(&i18n::tr("common.name")),
        lbl_show = esc(&i18n::tr("common.show")),
        lbl_filter = esc(&i18n::tr("common.filter")),
        lbl_reset = esc(&i18n::tr("common.reset")),
    )
}

fn paginate_slice<'a, T>(items: &'a [T], lq: &ListQuery) -> (&'a [T], usize, usize, usize, usize) {
    let total = items.len();
    let total_pages = total.max(1).div_ceil(lq.size);
    let cur = lq.page.clamp(1, total_pages);
    let start = (cur - 1) * lq.size;
    let end = (start + lq.size).min(total);
    let slice = if start < total { &items[start..end] } else { &items[0..0] };
    let start_1 = if total == 0 { 0 } else { start + 1 };
    (slice, total, cur, total_pages, start_1)
}

fn render_pagination(
    base_path: &str,
    lq: &ListQuery,
    total: usize,
    cur: usize,
    total_pages: usize,
    start_1: usize,
    shown: usize,
) -> String {
    let end_1 = if total == 0 { 0 } else { start_1 + shown - 1 };
    let prev_lbl = i18n::tr("common.prev");
    let next_lbl = i18n::tr("common.next");
    let mut links = String::new();
    if cur > 1 {
        links.push_str(&format!(r#"<a class="page-btn" href="{}">{}</a>"#, esc(&lq.url_for_page(base_path, cur - 1)), esc(&prev_lbl)));
    } else {
        links.push_str(&format!(r#"<span class="page-btn disabled">{}</span>"#, esc(&prev_lbl)));
    }
    let lo = cur.saturating_sub(2).max(1);
    let hi = (cur + 2).min(total_pages);
    if lo > 1 {
        links.push_str(&format!(r#"<a class="page-btn" href="{}">1</a>"#, esc(&lq.url_for_page(base_path, 1))));
        if lo > 2 { links.push_str(r#"<span style="padding:0 4px">…</span>"#); }
    }
    for p in lo..=hi {
        if p == cur {
            links.push_str(&format!(r#"<span class="page-btn active">{p}</span>"#));
        } else {
            links.push_str(&format!(r#"<a class="page-btn" href="{}">{p}</a>"#, esc(&lq.url_for_page(base_path, p))));
        }
    }
    if hi < total_pages {
        if hi + 1 < total_pages { links.push_str(r#"<span style="padding:0 4px">…</span>"#); }
        links.push_str(&format!(r#"<a class="page-btn" href="{}">{total_pages}</a>"#, esc(&lq.url_for_page(base_path, total_pages))));
    }
    if cur < total_pages {
        links.push_str(&format!(r#"<a class="page-btn" href="{}">{}</a>"#, esc(&lq.url_for_page(base_path, cur + 1)), esc(&next_lbl)));
    } else {
        links.push_str(&format!(r#"<span class="page-btn disabled">{}</span>"#, esc(&next_lbl)));
    }
    format!(
        r#"<div class="pagination-bar"><span>{lbl_show} <strong>{start_1}–{end_1}</strong> {lbl_of} <strong>{total}</strong> {lbl_items} · {lbl_page} {cur} / {total_pages}</span><div class="page-links">{links}</div></div>"#,
        lbl_show = esc(&i18n::tr("common.showing")),
        lbl_of = esc(&i18n::tr("common.of")),
        lbl_items = esc(&i18n::tr("common.items")),
        lbl_page = esc(&i18n::tr("common.page")),
    )
}

pub fn page_preview(svc: &AppServices, auth: &AuthContext, selected: Option<&str>, lq: &ListQuery) -> String {
    let layers = svc.catalog.read(|d| {
        d.layers
            .values()
            .filter(|l| l.enabled)
            .filter(|l| svc.security.can_access_layer(auth, &l.workspace, &l.name, "r"))
            .cloned()
            .collect::<Vec<_>>()
    });
    let groups = svc.catalog.read(|d| {
        d.layer_groups
            .values()
            .filter(|g| g.enabled)
            .filter(|g| {
                g.publishables.iter().all(|p| {
                    let (ws, nm) = p.layer_name.split_once(':').unwrap_or(("", p.layer_name.as_str()));
                    svc.security.can_access_layer(auth, ws, nm, "r")
                })
            })
            .cloned()
            .collect::<Vec<_>>()
    });

    if let Some(target) = selected {
        let p_title_lbl = i18n::tr("pages.preview_title");
        let p_back_lbl = i18n::tr("header.back_to_preview");
        let dash_lbl = i18n::tr("nav.dashboard");
        let (title, bb, ltype, default_style, avail_styles) = if let Some(l) = svc.catalog.find_layer(target) {
            if !svc.security.can_access_layer(auth, &l.workspace, &l.name, "r") {
                let crumbs = [(dash_lbl.as_str(), Some("/web/")), (p_title_lbl.as_str(), Some("/web/preview")), (target, None)];
                return render_layout_with_nav(
                    &p_title_lbl,
                    "Access denied.",
                    "preview",
                    auth,
                    Some(("You do not have permission to view this layer.", false)),
                    &crumbs,
                    Some("/web/preview"),
                    Some(&p_back_lbl),
                    &admin_required_box(),
                );
            }
            let mut styles = vec![l.default_style.clone()];
            for s in &l.styles {
                if !styles.contains(s) { styles.push(s.clone()); }
            }
            svc.catalog.read(|d| {
                for s in d.styles.keys() {
                    if !styles.contains(s) { styles.push(s.clone()); }
                }
            });
            (l.prefixed_name(), svc.layer_bbox_in_crs(&l, "EPSG:4326"), l.layer_type.as_str().to_string(), l.default_style, styles)
        } else if let Some(g) = svc.catalog.find_layer_group(target) {
            let allowed = g.publishables.iter().all(|p| {
                let (ws, nm) = p.layer_name.split_once(':').unwrap_or(("", p.layer_name.as_str()));
                svc.security.can_access_layer(auth, ws, nm, "r")
            });
            if !allowed {
                let crumbs = [(dash_lbl.as_str(), Some("/web/")), (p_title_lbl.as_str(), Some("/web/preview")), (target, None)];
                return render_layout_with_nav(
                    &p_title_lbl,
                    "Access denied.",
                    "preview",
                    auth,
                    Some(("You do not have permission to view this layer group.", false)),
                    &crumbs,
                    Some("/web/preview"),
                    Some(&p_back_lbl),
                    &admin_required_box(),
                );
            }
            let ll = svc.crs.transform_bbox(&g.bounds, "EPSG:4326").unwrap_or_else(|_| g.bounds.clone());
            (g.prefixed_name(), ll, "GROUP".to_string(), String::new(), Vec::new())
        } else {
            let crumbs = [(dash_lbl.as_str(), Some("/web/")), (p_title_lbl.as_str(), Some("/web/preview")), (target, None)];
            return render_layout_with_nav(&p_title_lbl, "Layer not found.", "preview", auth, Some(("Layer not found", false)), &crumbs, Some("/web/preview"), Some(&p_back_lbl), "");
        };
        let style_opts: String = if avail_styles.is_empty() {
            r#"<option value="">Default</option>"#.to_string()
        } else {
            avail_styles
                .iter()
                .map(|s| {
                    let sel = if s == &default_style { " selected" } else { "" };
                    format!(r#"<option value="{0}"{sel}>{0}</option>"#, esc(s))
                })
                .collect()
        };
        let content = format!(
            r##"<div class="gs-card">
  <div class="map-toolbar">
    <strong>{title}</strong> <span class="badge badge-info">{ltype}</span>
    <label>{p_mode}: <select id="modeSel" onchange="switchMode()">
      <option value="single" selected>{p_single}</option>
      <option value="tiled">{p_tiled}</option>
    </select></label>
    <label>{p_style}: <select id="styleSel" onchange="updateParams()">{style_opts}</select></label>
    <label>{p_crs}: <select id="crsSel" onchange="switchProj()">
      <option value="EPSG:3857" selected>EPSG:3857 (Web Mercator)</option>
      <option value="EPSG:4326">EPSG:4326 (WGS 84)</option>
    </select></label>
    <label>{p_fmt}: <select id="fmtSel" onchange="updateParams()">
      <option value="image/png" selected>PNG</option>
      <option value="image/jpeg">JPEG</option>
      <option value="image/gif">GIF</option>
    </select></label>
    <label>{p_opacity}: <input id="opRange" type="range" min="0.1" max="1" step="0.05" value="1" oninput="setOpacity(this.value)" style="width:76px"/></label>
    <button type="button" class="btn btn-sm" onclick="fitLayer()">{p_reset}</button>
    <a class="btn btn-sm" href="/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS={enc_title}&SRS=EPSG:4326&BBOX={minx},{miny},{maxx},{maxy}&WIDTH=1024&HEIGHT=640&FORMAT=application/openlayers" target="_blank">{p_popout}</a>
    <a class="btn btn-sm" href="/web/preview">{p_all}</a>
  </div>
  <div class="map-toolbar" style="margin-top:-4px">
    <label style="flex:1;min-width:240px">{p_cql}:
      <input id="cqlInput" type="text" placeholder="{p_cql_ph}" style="flex:1"/>
    </label>
    <button type="button" class="btn btn-primary btn-sm" onclick="updateParams()">{p_apply}</button>
    <button type="button" class="btn btn-sm" onclick="document.getElementById('cqlInput').value='';updateParams()">{p_clear}</button>
  </div>
  <div class="map-box">
    <div class="map-viewport" id="olMap" style="background:#ffffff">
      <div class="ol-progress" id="olProg"></div>
    </div>
    <div>
      <div class="gs-card" style="margin-bottom:12px">
        <h3>{p_layer_ctrl}</h3>
        <div class="layer-ctrl-list">
          <div class="layer-ctrl-row">
            <div class="layer-ctrl-meta">
              <strong>{p_overlay}</strong>
              <span title="{title}">{title}</span>
            </div>
            <label class="rgs-switch" aria-label="{p_overlay}">
              <input type="checkbox" id="toggleOverlay" checked onchange="toggleOverlay(this.checked)"/>
              <span class="rgs-slider"></span>
            </label>
          </div>
          <div class="layer-ctrl-row">
            <div class="layer-ctrl-meta">
              <strong>{p_osm}</strong>
              <span>{p_osm_sub}</span>
            </div>
            <label class="rgs-switch" aria-label="{p_osm}">
              <input type="checkbox" id="toggleOsm" onchange="toggleOsm(this.checked)"/>
              <span class="rgs-slider"></span>
            </label>
          </div>
          <div class="osm-sub-ctrl" id="osmOpacityRow" style="display:none">
            <span>{p_bm_opacity}</span>
            <input id="osmOpRange" type="range" min="0.1" max="1" step="0.05" value="1" oninput="setOsmOpacity(this.value)" style="width:92px"/>
          </div>
          <div class="osm-credit" id="osmCredit" style="display:none">{p_osm_attr}</div>
        </div>
      </div>
      <div class="gs-card" style="margin-bottom:12px">
        <h3>{p_legend}</h3>
        <img id="legendImg" src="/wms?SERVICE=WMS&REQUEST=GetLegendGraphic&FORMAT=image/png&LAYER={enc_title}&STYLE={enc_style}" alt="Legend" style="max-width:100%"/>
      </div>
      <div class="gs-card" style="margin-bottom:12px">
        <h3>{p_finfo}</h3>
        <div id="infoBox" style="font-size:12px;max-height:240px;overflow:auto;color:var(--muted)">{p_hint}</div>
      </div>
      <div class="gs-card">
        <h3>{p_quick_ep}</h3>
        <div style="font-size:11.5px;display:flex;flex-direction:column;gap:4px">
          <a target="_blank" href="/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames={enc_title}&outputFormat=application/json&count=50">WFS GeoJSON (50)</a>
          <a target="_blank" href="/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames={enc_title}&outputFormat=csv">WFS CSV Export</a>
          <a target="_blank" href="/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames={enc_title}&outputFormat=SHAPE-ZIP">WFS SHAPE-ZIP</a>
          <a target="_blank" href="/ogc/features/v1/collections/{enc_title}/items?f=html&limit=20">OGC API Features (HTML)</a>
          <a target="_blank" href="/gwc/service/xyz/{enc_title}/0/0/0.png">XYZ Tile (0/0/0.png)</a>
          <a target="_blank" href="/gwc/service/xyz/{enc_title}/0/0/0.pbf">Vector Tile MVT (.pbf)</a>
        </div>
      </div>
    </div>
  </div>
  <div class="map-status-bar">
    <span id="bboxTxt">Initializing OpenLayers 10…</span>
    <span id="renderInfo">Canvas: #FFFFFF · Engine: OpenLayers 10</span>
  </div>
  <div id="olClickPin" class="ol-click-pin" style="display:none"></div>
  <div id="olPopup" class="ol-popup" style="display:none">
    <div class="ol-popup-header">
      <span class="ol-popup-title">{p_popup_title}</span>
      <button type="button" class="ol-popup-closer" id="olPopupClose" title="{p_close}" aria-label="{p_close}">×</button>
    </div>
    <div id="olPopupBody" class="ol-popup-body"></div>
  </div>
</div>
<script src="/web/static/ol.js"></script>
<script>
const LAYER_NAME = {json_title};
const INIT_WGS84 = [{minx}, {miny}, {maxx}, {maxy}];
let currentProj = 'EPSG:3857';
let currentMode = 'single';
let map, osmLayer, wmsLayer, wmsSource, popupOverlay, pinOverlay;
let pendingLoads = 0;

// Capture popup DOM references ONCE before OpenLayers moves popupEl into .ol-overlaycontainer-stopevent
const popupEl = document.getElementById('olPopup');
const popupClose = document.getElementById('olPopupClose');
const popupBody = document.getElementById('olPopupBody');
const pinEl = document.getElementById('olClickPin');
function hidePopup() {{
  popupEl.style.display = 'none';
  pinEl.style.display = 'none';
  if (popupOverlay) popupOverlay.setPosition(undefined);
  if (pinOverlay) pinOverlay.setPosition(undefined);
}}
popupClose.addEventListener('click', hidePopup);

function setLoading(delta) {{
  pendingLoads = Math.max(0, pendingLoads + delta);
  const bar = document.getElementById('olProg');
  if (!bar) return;
  if (pendingLoads > 0) {{
    bar.style.opacity = '1';
    bar.style.width = '75%';
  }} else {{
    bar.style.width = '100%';
    setTimeout(() => {{ if (pendingLoads === 0) {{ bar.style.opacity = '0'; bar.style.width = '0%'; }} }}, 180);
  }}
}}

function wmsParams() {{
  const fmt = document.getElementById('fmtSel').value;
  const style = document.getElementById('styleSel').value;
  const cql = document.getElementById('cqlInput').value.trim();
  const params = {{
    LAYERS: LAYER_NAME,
    VERSION: '1.1.1',
    FORMAT: fmt,
    TRANSPARENT: fmt !== 'image/jpeg',
    BGCOLOR: '0xFFFFFF',
    STYLES: style
  }};
  if (cql) params.CQL_FILTER = cql;
  return params;
}}

function buildLayer(mode) {{
  const params = wmsParams();
  let source, layer;
  if (mode === 'tiled') {{
    params.TILED = true;
    source = new ol.source.TileWMS({{
      url: '/wms',
      params,
      serverType: 'geoserver',
      transition: 150,
      cacheSize: 512,
      hidpi: false
    }});
    source.on('tileloadstart', () => setLoading(1));
    source.on('tileloadend', () => setLoading(-1));
    source.on('tileloaderror', () => setLoading(-1));
    layer = new ol.layer.Tile({{ source, preload: 2 }});
  }} else {{
    source = new ol.source.ImageWMS({{
      url: '/wms',
      params,
      ratio: 1,
      serverType: 'geoserver',
      hidpi: false
    }});
    source.on('imageloadstart', () => setLoading(1));
    source.on('imageloadend', () => setLoading(-1));
    source.on('imageloaderror', () => setLoading(-1));
    layer = new ol.layer.Image({{ source }});
  }}
  layer.setOpacity(parseFloat(document.getElementById('opRange').value || '1'));
  layer.setVisible(document.getElementById('toggleOverlay')?.checked !== false);
  layer.setZIndex(10);
  return {{ source, layer }};
}}

function buildOsmLayer() {{
  const visible = document.getElementById('toggleOsm')?.checked === true;
  const opacity = parseFloat(document.getElementById('osmOpRange')?.value || '1');
  const src = new ol.source.OSM({{ crossOrigin: 'anonymous' }});
  const layer = new ol.layer.Tile({{ source: src, visible, opacity, zIndex: 0 }});
  return layer;
}}

function toggleOverlay(on) {{
  if (wmsLayer) wmsLayer.setVisible(!!on);
}}

function toggleOsm(on) {{
  const show = !!on;
  if (osmLayer) osmLayer.setVisible(show);
  const opRow = document.getElementById('osmOpacityRow');
  const cr = document.getElementById('osmCredit');
  if (opRow) opRow.style.display = show ? 'flex' : 'none';
  if (cr) cr.style.display = show ? 'block' : 'none';
}}

function setOsmOpacity(val) {{
  if (osmLayer) osmLayer.setOpacity(parseFloat(val));
}}

function clampedWgs84(ext) {{
  return [
    Math.max(-180, Math.min(180, ext[0])),
    Math.max(-85, Math.min(85, ext[1])),
    Math.max(-180, Math.min(180, ext[2])),
    Math.max(-85, Math.min(85, ext[3]))
  ];
}}

function extentForProj(proj) {{
  const w = clampedWgs84(INIT_WGS84);
  if (proj === 'EPSG:3857') {{
    return ol.proj.transformExtent(w, 'EPSG:4326', 'EPSG:3857');
  }}
  return INIT_WGS84.slice();
}}

function initMap() {{
  popupEl.style.display = 'none';
  pinEl.style.display = 'none';
  pinOverlay = new ol.Overlay({{
    element: pinEl,
    positioning: 'center-center',
    stopEvent: false
  }});
  popupOverlay = new ol.Overlay({{
    element: popupEl,
    positioning: 'bottom-center',
    offset: [0, -14],
    stopEvent: true,
    autoPan: {{ margin: 48, animation: {{ duration: 180 }} }}
  }});

  osmLayer = buildOsmLayer();
  const built = buildLayer(currentMode);
  wmsSource = built.source;
  wmsLayer = built.layer;

  const fitExt = extentForProj(currentProj);
  map = new ol.Map({{
    target: 'olMap',
    layers: [osmLayer, wmsLayer],
    overlays: [pinOverlay, popupOverlay],
    controls: ol.control.defaults.defaults({{ attribution: false }}).extend([
      new ol.control.ZoomToExtent({{ extent: fitExt }}),
      new ol.control.ScaleLine(),
      new ol.control.FullScreen(),
      new ol.control.MousePosition({{
        coordinateFormat: c => `${{c[0].toFixed(4)}}, ${{c[1].toFixed(4)}}`,
        projection: currentProj,
        placeholder: rgsT('preview.hover_map', 'Hover map')
      }})
    ]),
    view: new ol.View({{
      projection: currentProj,
      center: [(fitExt[0]+fitExt[2])/2, (fitExt[1]+fitExt[3])/2],
      constrainResolution: false,
      smoothResolutionConstraint: true
    }})
  }});
  map.getView().fit(fitExt, {{ padding: [24, 24, 24, 24], duration: 0 }});

  map.on('moveend', updateStatusBar);
  map.on('singleclick', onMapClick);
  updateStatusBar();
}}

function updateStatusBar() {{
  if (!map) return;
  const ext = map.getView().calculateExtent(map.getSize());
  const z = map.getView().getZoom();
  document.getElementById('bboxTxt').textContent =
    `CRS: ${{currentProj}} | Zoom: ${{z !== undefined ? z.toFixed(2) : '?'}} | BBOX: ${{ext.map(n => n.toFixed(4)).join(', ')}}`;
  document.getElementById('renderInfo').textContent =
    `Mode: ${{currentMode === 'tiled' ? 'Tiled 256×256' : 'Single Tile'}} · Canvas: #FFFFFF · OpenLayers 10`;
}}

function fitLayer() {{
  if (!map) return;
  const ext = extentForProj(currentProj);
  map.getView().fit(ext, {{ padding: [24, 24, 24, 24], duration: 300 }});
}}

function switchMode() {{
  if (!map) return;
  currentMode = document.getElementById('modeSel').value;
  map.removeLayer(wmsLayer);
  const built = buildLayer(currentMode);
  wmsSource = built.source;
  wmsLayer = built.layer;
  map.addLayer(wmsLayer);
  updateStatusBar();
}}

function switchProj() {{
  if (!map) return;
  currentProj = document.getElementById('crsSel').value;
  hidePopup();
  map.removeOverlay(popupOverlay);
  map.removeOverlay(pinOverlay);
  map.setTarget(undefined);
  initMap();
}}

function updateParams() {{
  if (!wmsSource) return;
  const p = wmsParams();
  wmsSource.updateParams(p);
  const st = document.getElementById('styleSel').value;
  document.getElementById('legendImg').src =
    `/wms?SERVICE=WMS&REQUEST=GetLegendGraphic&FORMAT=image/png&LAYER=${{encodeURIComponent(LAYER_NAME)}}&STYLE=${{encodeURIComponent(st)}}`;
}}

function setOpacity(val) {{
  if (wmsLayer) wmsLayer.setOpacity(parseFloat(val));
}}

function escHtml(s) {{
  return String(s).replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;');
}}

function onMapClick(evt) {{
  const res = map.getView().getResolution();
  const url = wmsSource.getFeatureInfoUrl(evt.coordinate, res, currentProj, {{
    INFO_FORMAT: 'application/json',
    FEATURE_COUNT: 5
  }});
  if (!url) return;
  const infoBox = document.getElementById('infoBox');
  infoBox.textContent = rgsT('preview.querying', 'Querying feature info…');
  fetch(url)
    .then(r => r.json())
    .then(d => {{
      if (!d.features || d.features.length === 0) {{
        infoBox.textContent = rgsT('preview.no_features', 'No features found at clicked point.');
        hidePopup();
        return;
      }}
      const html = d.features.map(f =>
        `<div style="margin-bottom:8px"><strong>${{escHtml(f.id)}}</strong><table class="gs-table">${{
          Object.entries(f.properties || {{}}).map(([k, v]) => `<tr><th>${{escHtml(k)}}</th><td>${{escHtml(v)}}</td></tr>`).join('')
        }}</table></div>`
      ).join('');
      infoBox.innerHTML = html;
      popupBody.innerHTML = html;
      pinEl.style.display = 'block';
      pinOverlay.setPosition(evt.coordinate);
      popupEl.style.display = 'block';
      popupOverlay.setPosition(evt.coordinate);
    }})
    .catch(() => {{
      infoBox.textContent = rgsT('preview.query_failed', 'GetFeatureInfo failed.');
    }});
}}

initMap();
</script>"##,
            title = esc(&title),
            enc_title = percent_encoding::utf8_percent_encode(&title, percent_encoding::NON_ALPHANUMERIC),
            enc_style = percent_encoding::utf8_percent_encode(&default_style, percent_encoding::NON_ALPHANUMERIC),
            json_title = serde_json::to_string(&title).unwrap_or_default(),
            minx = bb.minx, miny = bb.miny, maxx = bb.maxx, maxy = bb.maxy,
            p_mode = esc(&i18n::tr("preview.mode")),
            p_single = esc(&i18n::tr("preview.mode_single")),
            p_tiled = esc(&i18n::tr("preview.mode_tiled")),
            p_style = esc(&i18n::tr("preview.style")),
            p_crs = esc(&i18n::tr("preview.crs")),
            p_fmt = esc(&i18n::tr("preview.format")),
            p_opacity = esc(&i18n::tr("preview.opacity")),
            p_reset = esc(&i18n::tr("preview.reset_extent")),
            p_popout = esc(&i18n::tr("preview.popout_ol")),
            p_all = esc(&i18n::tr("preview.all_layers")),
            p_cql = esc(&i18n::tr("preview.cql_filter")),
            p_cql_ph = esc(&i18n::tr("preview.cql_placeholder")),
            p_apply = esc(&i18n::tr("common.apply")),
            p_clear = esc(&i18n::tr("common.clear")),
            p_legend = esc(&i18n::tr("preview.legend_title")),
            p_finfo = esc(&i18n::tr("preview.feature_info_title")),
            p_hint = esc(&i18n::tr("preview.click_hint")),
            p_quick_ep = esc(&i18n::tr("preview.quick_endpoints")),
            p_popup_title = esc(&i18n::tr("preview.popup_title")),
            p_close = esc(&i18n::tr("preview.close_popup")),
            p_layer_ctrl = esc(&i18n::tr("preview.layer_control")),
            p_overlay = esc(&i18n::tr("preview.overlay_layer")),
            p_osm = esc(&i18n::tr("preview.osm_basemap")),
            p_osm_sub = esc(&i18n::tr("preview.osm_sub")),
            p_bm_opacity = esc(&i18n::tr("preview.basemap_opacity")),
            p_osm_attr = esc(&i18n::tr("preview.osm_attribution")),
        );
        let p_title_lbl = i18n::tr("pages.preview_title");
        let p_back_lbl = i18n::tr("header.back_to_preview");
        let dash_lbl = i18n::tr("nav.dashboard");
        let crumbs = [(dash_lbl.as_str(), Some("/web/")), (p_title_lbl.as_str(), Some("/web/preview")), (title.as_str(), None)];
        return render_layout_with_nav(&p_title_lbl, &i18n::tr("pages.preview_detail_desc"), "preview", auth, None, &crumbs, Some("/web/preview"), Some(&p_back_lbl), &content);
    }

    let mut ws_set: BTreeSet<String> = BTreeSet::new();
    let mut items: Vec<(String, String, String, String, String)> = Vec::new();
    for l in &layers {
        ws_set.insert(l.workspace.clone());
        let name = l.prefixed_name();
        let kind = if l.layer_type == LayerType::Raster { "RASTER" } else { "VECTOR" };
        items.push((kind.to_string(), l.workspace.clone(), name, l.default_style.clone(), String::new()));
    }
    for g in &groups {
        let gws = g.workspace.clone().unwrap_or_else(|| "__global__".to_string());
        ws_set.insert(gws.clone());
        items.push(("GROUP".to_string(), gws, g.prefixed_name(), String::new(), g.title.clone()));
    }
    let filtered: Vec<_> = items
        .into_iter()
        .filter(|(kind, ws, name, style, title)| {
            (lq.ws.is_empty() || ws.eq_ignore_ascii_case(&lq.ws))
                && (lq.kind.is_empty() || kind.eq_ignore_ascii_case(&lq.kind))
                && matches_ci(name, &lq.name)
                && (lq.q.is_empty()
                    || matches_ci(name, &lq.q)
                    || matches_ci(ws, &lq.q)
                    || matches_ci(kind, &lq.q)
                    || matches_ci(style, &lq.q)
                    || matches_ci(title, &lq.q))
        })
        .collect();
    let ws_list: Vec<String> = ws_set.into_iter().collect();
    let kind_opts = vec![
        ("VECTOR".into(), "Vector".into()),
        ("RASTER".into(), "Raster".into()),
        ("GROUP".into(), "Layer Group".into()),
    ];
    let (slice, total, cur, total_pages, start_1) = paginate_slice(&filtered, lq);
    let mut rows = String::new();
    for (kind, ws, name, _, _) in slice {
        let enc = enc_param(name);
        let badge = match kind.as_str() {
            "RASTER" => r#"<span class="badge badge-ras">RASTER</span>"#,
            "GROUP" => r#"<span class="badge badge-info">GROUP</span>"#,
            _ => r#"<span class="badge badge-vec">VECTOR</span>"#,
        };
        let ws_lbl = if ws == "__global__" { "—" } else { ws.as_str() };
        let links = match kind.as_str() {
            "VECTOR" => format!(
                r#"<a href="/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames={enc}&outputFormat=application/json&count=50" target="_blank">GeoJSON</a> · <a href="/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames={enc}&outputFormat=csv" target="_blank">CSV</a> · <a href="/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetFeature&typeNames={enc}&outputFormat=SHAPE-ZIP" target="_blank">SHAPE-ZIP</a> · <a href="/ogc/features/v1/collections/{enc}/items?f=html" target="_blank">OGC API</a>"#
            ),
            "RASTER" => format!(
                r#"<a href="/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCoverage&coverageId={enc}&format=image/tiff" target="_blank">GeoTIFF</a> · <a href="/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCoverage&coverageId={enc}&format=image/png" target="_blank">PNG</a>"#
            ),
            _ => "WMS Layer Group".to_string(),
        };
        rows.push_str(&format!(
            r#"<tr><td>{badge}</td><td>{}</td><td><strong>{}</strong></td><td><a class="btn btn-primary btn-sm" href="/web/preview?layer={enc}">{}</a></td><td>{links}</td></tr>"#,
            esc(ws_lbl),
            esc(name),
            esc(&i18n::tr("table.openlayers_map"))
        ));
    }
    if rows.is_empty() {
        rows.push_str(r#"<tr><td colspan="5" style="text-align:center;color:var(--muted);padding:20px">No matching layers found.</td></tr>"#);
    }
    let fbar = render_filter_bar("/web/preview", lq, Some(&ws_list), &i18n::tr("common.type"), &kind_opts, "e.g. states");
    let pager = render_pagination("/web/preview", lq, total, cur, total_pages, start_1, slice.len());
    let qp_html = if auth.is_admin() {
        format!(
            r#"<a class="btn btn-primary btn-sm" href="/web/upload">{}</a>"#,
            esc(&i18n::tr("preview.quick_publish_btn"))
        )
    } else {
        String::new()
    };
    let content = format!(
        r#"<div class="gs-card"><div style="display:flex;justify-content:space-between;align-items:center;gap:12px;flex-wrap:wrap;margin-bottom:12px"><h3 style="margin:0">{heading}</h3>{qp_html}</div>{fbar}<table class="gs-table"><thead><tr><th>{t_type}</th><th>{t_ws}</th><th>{t_name}</th><th>{t_cf}</th><th>{t_af}</th></tr></thead><tbody>{rows}</tbody></table>{pager}</div>"#,
        heading = esc(&i18n::tr("table.published_heading")),
        t_type = esc(&i18n::tr("table.type")),
        t_ws = esc(&i18n::tr("table.workspace")),
        t_name = esc(&i18n::tr("table.name")),
        t_cf = esc(&i18n::tr("table.common_formats")),
        t_af = esc(&i18n::tr("table.all_formats")),
    );
    render_layout(&i18n::tr("pages.preview_title"), &i18n::tr("pages.preview_desc"), "preview", auth, None, &content)
}

pub fn page_workspaces(svc: &AppServices, auth: &AuthContext, lq: &ListQuery, flash: Option<(&str, bool)>) -> String {
    if !auth.is_admin() {
        return render_layout("Workspaces", "Manage workspaces and namespaces.", "workspaces", auth, flash, &admin_required_box());
    }
    let all: Vec<(String, String, bool)> = svc.catalog.read(|d| {
        d.workspaces
            .values()
            .map(|w| {
                let uri = d.namespaces.get(&w.name).map(|n| n.uri.clone()).unwrap_or_default();
                (w.name.clone(), uri, w.is_default)
            })
            .collect()
    });
    let filtered: Vec<_> = all
        .into_iter()
        .filter(|(name, uri, is_def)| {
            let kind_ok = match lq.kind.as_str() {
                "default" => *is_def,
                "regular" => !*is_def,
                _ => true,
            };
            kind_ok
                && matches_ci(name, &lq.name)
                && (lq.q.is_empty() || matches_ci(name, &lq.q) || matches_ci(uri, &lq.q))
        })
        .collect();
    let kind_opts = vec![("default".into(), i18n::tr("common.default_opt")), ("regular".into(), i18n::tr("common.regular"))];
    let (slice, total, cur, total_pages, start_1) = paginate_slice(&filtered, lq);
    let del_lbl = esc(&i18n::tr("common.delete"));
    let def_lbl = esc(&i18n::tr("common.default_badge"));
    let mut rows: String = slice
        .iter()
        .map(|(name, uri, is_def)| {
            let def = if *is_def { format!(r#"<span class="badge badge-ok">{def_lbl}</span>"#) } else { String::new() };
            format!(
                r#"<tr><td><strong>{}</strong> {def}</td><td>{}</td><td><form method="post" action="/web/workspaces/delete" class="inline-form"><input type="hidden" name="name" value="{}"/><button class="btn btn-danger btn-sm" type="submit">{del_lbl}</button></form></td></tr>"#,
                esc(name), esc(uri), esc(name)
            )
        })
        .collect();
    if rows.is_empty() {
        rows = format!(r#"<tr><td colspan="3" style="text-align:center;color:var(--muted);padding:20px">{}</td></tr>"#, esc(&i18n::tr("common.no_results")));
    }
    let fbar = render_filter_bar("/web/workspaces", lq, None, &i18n::tr("common.type"), &kind_opts, "e.g. topp");
    let pager = render_pagination("/web/workspaces", lq, total, cur, total_pages, start_1, slice.len());
    let content = format!(
        r#"<div class="gs-card"><h3>{h_add}</h3>
<form method="post" action="/web/workspaces/create" class="form-grid">
  <div class="form-row"><label>{t_name}</label><input name="name" placeholder="myws" required/></div>
  <div class="form-row"><label>{t_ns}</label><input name="uri" placeholder="http://example.com/myws"/></div>
  <div class="form-row" style="display:flex;align-items:flex-end;gap:10px"><label style="font-weight:normal"><input type="checkbox" name="is_default" value="1" style="width:auto"/> {def_lbl}</label><button type="submit" class="btn btn-primary">{btn_create}</button></div>
</form></div>
<div class="gs-card"><h3>{h_exist}</h3>{fbar}<table class="gs-table"><thead><tr><th>{t_name}</th><th>{t_ns}</th><th>{t_act}</th></tr></thead><tbody>{rows}</tbody></table>{pager}</div>"#,
        h_add = esc(&i18n::tr("table.add_workspace")),
        h_exist = esc(&i18n::tr("table.existing_workspaces")),
        btn_create = esc(&i18n::tr("table.create_workspace")),
        t_name = esc(&i18n::tr("table.name")),
        t_ns = esc(&i18n::tr("table.namespace_uri")),
        t_act = esc(&i18n::tr("table.actions")),
    );
    render_layout(&i18n::tr("pages.workspaces_title"), &i18n::tr("pages.workspaces_desc"), "workspaces", auth, flash, &content)
}

pub fn page_stores(svc: &AppServices, auth: &AuthContext, lq: &ListQuery, flash: Option<(&str, bool)>) -> String {
    if !auth.is_admin() {
        return render_layout("Stores", "Manage vector and raster data stores.", "stores", auth, flash, &admin_required_box());
    }
    let ws_opts: String = svc.catalog.read(|d| {
        d.workspaces.keys().map(|w| format!(r#"<option value="{0}">{0}</option>"#, esc(w))).collect()
    });
    struct StoreRow { ws: String, name: String, stype: String, enabled: bool, is_raster: bool, location: String }
    let mut ws_set: BTreeSet<String> = BTreeSet::new();
    let mut type_set: BTreeSet<String> = BTreeSet::new();
    let mut all: Vec<StoreRow> = Vec::new();
    svc.catalog.read(|d| {
        for ds in d.data_stores.values() {
            ws_set.insert(ds.workspace.clone());
            type_set.insert(ds.store_type.clone());
            let loc = ds.connection_parameters.get("url").or_else(|| ds.connection_parameters.get("host")).cloned().unwrap_or_default();
            all.push(StoreRow { ws: ds.workspace.clone(), name: ds.name.clone(), stype: ds.store_type.clone(), enabled: ds.enabled, is_raster: false, location: loc });
        }
        for cs in d.coverage_stores.values() {
            ws_set.insert(cs.workspace.clone());
            type_set.insert(cs.store_type.clone());
            all.push(StoreRow { ws: cs.workspace.clone(), name: cs.name.clone(), stype: cs.store_type.clone(), enabled: cs.enabled, is_raster: true, location: cs.url.clone() });
        }
    });
    let filtered: Vec<_> = all
        .into_iter()
        .filter(|s| {
            (lq.ws.is_empty() || s.ws.eq_ignore_ascii_case(&lq.ws))
                && (lq.kind.is_empty() || s.stype.eq_ignore_ascii_case(&lq.kind))
                && matches_ci(&s.name, &lq.name)
                && (lq.q.is_empty()
                    || matches_ci(&s.name, &lq.q)
                    || matches_ci(&s.ws, &lq.q)
                    || matches_ci(&s.stype, &lq.q)
                    || matches_ci(&s.location, &lq.q))
        })
        .collect();
    let ws_list: Vec<String> = ws_set.into_iter().collect();
    let kind_opts: Vec<(String, String)> = type_set.into_iter().map(|t| (t.clone(), t)).collect();
    let (slice, total, cur, total_pages, start_1) = paginate_slice(&filtered, lq);
    let mut rows = String::new();
    for s in slice {
        let st = if s.enabled {
            format!(r#"<span class="badge badge-ok">{}</span>"#, esc(&i18n::tr("common.enabled")))
        } else {
            format!(r#"<span class="badge badge-off">{}</span>"#, esc(&i18n::tr("common.disabled")))
        };
        if s.is_raster {
            rows.push_str(&format!(
                r#"<tr><td>{}</td><td><strong>{}</strong></td><td><span class="badge badge-ras">{}</span></td><td>{st}</td><td><code>{}</code></td></tr>"#,
                esc(&s.ws), esc(&s.name), esc(&s.stype), esc(&s.location)
            ));
        } else {
            rows.push_str(&format!(
                r#"<tr><td>{}</td><td><strong>{}</strong></td><td><span class="badge badge-vec">{}</span></td><td>{st}</td><td><form method="post" action="/web/stores/test" class="inline-form"><input type="hidden" name="ws" value="{}"/><input type="hidden" name="name" value="{}"/><button class="btn btn-sm">{}</button></form> <form method="post" action="/web/stores/delete" class="inline-form"><input type="hidden" name="ws" value="{}"/><input type="hidden" name="name" value="{}"/><button class="btn btn-danger btn-sm">{}</button></form></td></tr>"#,
                esc(&s.ws), esc(&s.name), esc(&s.stype), esc(&s.ws), esc(&s.name), esc(&i18n::tr("common.discover_test")), esc(&s.ws), esc(&s.name), esc(&i18n::tr("common.delete"))
            ));
        }
    }
    if rows.is_empty() {
        rows = r#"<tr><td colspan="5" style="text-align:center;color:var(--muted);padding:20px">No matching stores found.</td></tr>"#.to_string();
    }
    let fbar = render_filter_bar("/web/stores", lq, Some(&ws_list), &i18n::tr("common.store_type"), &kind_opts, "e.g. pg_demo");
    let pager = render_pagination("/web/stores", lq, total, cur, total_pages, start_1, slice.len());
    let content = format!(
        r#"<div class="gs-card"><h3>{h_add}</h3>
<form method="post" action="/web/stores/create">
  <div class="form-grid">
    <div class="form-row"><label>{t_ws}</label><select name="workspace">{ws_opts}</select></div>
    <div class="form-row"><label>{t_sn}</label><input name="name" placeholder="postgis_demo" required/></div>
    <div class="form-row"><label>{t_type}</label><select name="store_type"><option>PostGIS</option><option>Shapefile</option><option>GeoPackage</option><option>GeoJSON</option><option>GeoTIFF</option></select></div>
    <div class="form-row"><label>File URL (for file stores)</label><input name="url" placeholder="file:data/shapefiles/states.shp"/></div>
    <div class="form-row"><label>PG Host</label><input name="host" value="postgis"/></div>
    <div class="form-row"><label>PG Port</label><input name="port" value="5432"/></div>
    <div class="form-row"><label>PG Database</label><input name="database" value="gis"/></div>
    <div class="form-row"><label>PG Schema</label><input name="schema" value="public"/></div>
    <div class="form-row"><label>PG User</label><input name="user" value="postgres"/></div>
    <div class="form-row"><label>PG Password</label><input name="passwd" type="password" value="postgres"/></div>
  </div>
  <button type="submit" class="btn btn-primary">{btn_save}</button>
</form></div>
<div class="gs-card"><h3>{h_cfg}</h3>{fbar}<table class="gs-table"><thead><tr><th>{t_ws}</th><th>{t_sn}</th><th>{t_type}</th><th>{t_st}</th><th>{t_al}</th></tr></thead><tbody>{rows}</tbody></table>{pager}</div>"#,
        h_add = esc(&i18n::tr("table.add_store")),
        h_cfg = esc(&i18n::tr("table.configured_stores")),
        btn_save = esc(&i18n::tr("table.save_store")),
        t_ws = esc(&i18n::tr("table.workspace")),
        t_sn = esc(&i18n::tr("table.store_name")),
        t_type = esc(&i18n::tr("table.type")),
        t_st = esc(&i18n::tr("table.status")),
        t_al = esc(&i18n::tr("table.actions_loc")),
    );
    render_layout(&i18n::tr("pages.stores_title"), &i18n::tr("pages.stores_desc"), "stores", auth, flash, &content)
}

pub fn page_layers(svc: &AppServices, auth: &AuthContext, lq: &ListQuery, flash: Option<(&str, bool)>) -> String {
    if !auth.is_admin() {
        return render_layout("Layers", "Manage published layers.", "layers", auth, flash, &admin_required_box());
    }
    let all_styles: Vec<String> = svc.catalog.read(|d| {
        d.styles.values().map(|s| s.prefixed_name()).collect()
    });
    let mut ws_set: BTreeSet<String> = BTreeSet::new();
    let all_layers = svc.catalog.read(|d| {
        d.layers.values().cloned().collect::<Vec<_>>()
    });
    for l in &all_layers { ws_set.insert(l.workspace.clone()); }
    let filtered: Vec<_> = all_layers
        .into_iter()
        .filter(|l| {
            let kind = if l.layer_type == LayerType::Raster { "RASTER" } else { "VECTOR" };
            let full = l.prefixed_name();
            (lq.ws.is_empty() || l.workspace.eq_ignore_ascii_case(&lq.ws))
                && (lq.kind.is_empty() || kind.eq_ignore_ascii_case(&lq.kind))
                && matches_ci(&full, &lq.name)
                && (lq.q.is_empty()
                    || matches_ci(&full, &lq.q)
                    || matches_ci(&l.workspace, &lq.q)
                    || matches_ci(&l.default_style, &lq.q)
                    || matches_ci(kind, &lq.q))
        })
        .collect();
    let ws_list: Vec<String> = ws_set.into_iter().collect();
    let kind_opts = vec![("VECTOR".into(), "Vector".into()), ("RASTER".into(), "Raster".into())];
    let (slice, total, cur, total_pages, start_1) = paginate_slice(&filtered, lq);
    let mut rows = String::new();
    for l in slice {
        let badge = if l.layer_type == LayerType::Raster { r#"<span class="badge badge-ras">RASTER</span>"# } else { r#"<span class="badge badge-vec">VECTOR</span>"# };
        let st = if l.enabled {
            format!(r#"<span class="badge badge-ok">{}</span>"#, esc(&i18n::tr("common.enabled")))
        } else {
            format!(r#"<span class="badge badge-off">{}</span>"#, esc(&i18n::tr("common.disabled")))
        };
        let name = l.prefixed_name();
        let enc = enc_param(&name);
        let style_opts: String = all_styles
            .iter()
            .map(|sn| {
                let sel = if *sn == l.default_style { " selected" } else { "" };
                format!(r#"<option value="{0}"{sel}>{0}</option>"#, esc(sn))
            })
            .collect();
        rows.push_str(&format!(
            r#"<tr><td>{badge}</td><td>{}</td><td><strong>{}</strong></td><td>{}</td><td>{st}</td><td>
              <form method="post" action="/web/layers/style" class="inline-form">
                <input type="hidden" name="layer" value="{}"/>
                <select name="style" style="padding:3px 6px;border-radius:7px;border:1px solid var(--border-strong);background:var(--bg-card);color:var(--text)">{style_opts}</select>
                <button class="btn btn-sm">{}</button>
              </form>
              <a class="btn btn-sm" href="/web/preview?layer={enc}">{}</a>
              <form method="post" action="/web/layers/delete" class="inline-form"><input type="hidden" name="layer" value="{}"/><button class="btn btn-danger btn-sm">{}</button></form>
            </td></tr>"#,
            esc(&l.workspace), esc(&name), esc(&l.default_style), esc(&name), esc(&i18n::tr("common.set_style")), esc(&i18n::tr("common.preview")), esc(&name), esc(&i18n::tr("common.delete"))
        ));
    }
    if rows.is_empty() {
        rows = r#"<tr><td colspan="6" style="text-align:center;color:var(--muted);padding:20px">No matching layers found.</td></tr>"#.to_string();
    }
    let fbar = render_filter_bar("/web/layers", lq, Some(&ws_list), &i18n::tr("common.type"), &kind_opts, "e.g. states");
    let pager = render_pagination("/web/layers", lq, total, cur, total_pages, start_1, slice.len());
    let content = format!(
        r#"<div class="gs-card">{fbar}<table class="gs-table"><thead><tr><th>{t_type}</th><th>{t_ws}</th><th>{t_ln}</th><th>{t_ds}</th><th>{t_st}</th><th>{t_act}</th></tr></thead><tbody>{rows}</tbody></table>{pager}</div>"#,
        t_type = esc(&i18n::tr("table.type")),
        t_ws = esc(&i18n::tr("table.workspace")),
        t_ln = esc(&i18n::tr("table.layer_name")),
        t_ds = esc(&i18n::tr("table.default_style")),
        t_st = esc(&i18n::tr("table.status")),
        t_act = esc(&i18n::tr("table.actions")),
    );
    render_layout(&i18n::tr("pages.layers_title"), &i18n::tr("pages.layers_desc"), "layers", auth, flash, &content)
}

pub fn page_layergroups(svc: &AppServices, auth: &AuthContext, lq: &ListQuery, flash: Option<(&str, bool)>) -> String {
    if !auth.is_admin() {
        return render_layout("Layer Groups", "Manage layer groups.", "layergroups", auth, flash, &admin_required_box());
    }
    let mut ws_set: BTreeSet<String> = BTreeSet::new();
    let mut mode_set: BTreeSet<String> = BTreeSet::new();
    let all = svc.catalog.read(|d| d.layer_groups.values().cloned().collect::<Vec<_>>());
    for g in &all {
        ws_set.insert(g.workspace.clone().unwrap_or_else(|| "__global__".to_string()));
        mode_set.insert(g.mode.as_str().to_string());
    }
    let filtered: Vec<_> = all
        .into_iter()
        .filter(|g| {
            let gws = g.workspace.as_deref().unwrap_or("__global__");
            let full = g.prefixed_name();
            let member_txt = g.publishables.iter().map(|p| p.layer_name.as_str()).collect::<Vec<_>>().join(", ");
            (lq.ws.is_empty() || gws.eq_ignore_ascii_case(&lq.ws))
                && (lq.kind.is_empty() || g.mode.as_str().eq_ignore_ascii_case(&lq.kind))
                && matches_ci(&full, &lq.name)
                && (lq.q.is_empty() || matches_ci(&full, &lq.q) || matches_ci(&member_txt, &lq.q) || matches_ci(&g.title, &lq.q))
        })
        .collect();
    let ws_list: Vec<String> = ws_set.into_iter().collect();
    let kind_opts: Vec<(String, String)> = mode_set.into_iter().map(|m| (m.clone(), m)).collect();
    let (slice, total, cur, total_pages, start_1) = paginate_slice(&filtered, lq);
    let mut rows: String = slice
        .iter()
        .map(|g| {
            let names: Vec<&str> = g.publishables.iter().map(|p| p.layer_name.as_str()).collect();
            let full = g.prefixed_name();
            let enc = enc_param(&full);
            format!(
                r#"<tr><td><strong>{}</strong></td><td><span class="badge badge-info">{}</span></td><td>{}</td><td><a class="btn btn-sm" href="/web/preview?layer={enc}">{}</a> <form method="post" action="/web/layergroups/delete" class="inline-form"><input type="hidden" name="name" value="{}"/><button class="btn btn-danger btn-sm">{}</button></form></td></tr>"#,
                esc(&full), esc(g.mode.as_str()), esc(&names.join(", ")), esc(&i18n::tr("common.preview")), esc(&full), esc(&i18n::tr("common.delete"))
            )
        })
        .collect();
    if rows.is_empty() {
        rows = r#"<tr><td colspan="4" style="text-align:center;color:var(--muted);padding:20px">No matching layer groups found.</td></tr>"#.to_string();
    }
    let fbar = render_filter_bar("/web/layergroups", lq, Some(&ws_list), &i18n::tr("common.mode"), &kind_opts, "e.g. tasmania");
    let pager = render_pagination("/web/layergroups", lq, total, cur, total_pages, start_1, slice.len());
    let content = format!(
        r#"<div class="gs-card"><h3>{h_cg}</h3>
<form method="post" action="/web/layergroups/create" class="form-grid">
  <div class="form-row"><label>{t_name}</label><input name="name" required/></div>
  <div class="form-row"><label>{t_layers} (comma-separated, e.g. topp:states,sf:roads)</label><input name="layers" required/></div>
  <div class="form-row" style="display:flex;align-items:flex-end"><button class="btn btn-primary">{btn_cg}</button></div>
</form></div>
<div class="gs-card">{fbar}<table class="gs-table"><thead><tr><th>{t_name}</th><th>{t_mode}</th><th>{t_layers}</th><th>{t_act}</th></tr></thead><tbody>{rows}</tbody></table>{pager}</div>"#,
        h_cg = esc(&i18n::tr("table.create_group")),
        btn_cg = esc(&i18n::tr("table.create_group_btn")),
        t_name = esc(&i18n::tr("table.name")),
        t_mode = esc(&i18n::tr("table.mode")),
        t_layers = esc(&i18n::tr("table.layers")),
        t_act = esc(&i18n::tr("table.actions")),
    );
    render_layout(&i18n::tr("pages.layergroups_title"), &i18n::tr("pages.layergroups_desc"), "layergroups", auth, flash, &content)
}

const STYLE_UPLOAD_JS: &str = r#"<script>
function loadStyleFile(input, nameId, fmtId, textId, statusId) {
  const file = input.files && input.files[0];
  if (!file) return;
  const reader = new FileReader();
  reader.onload = function(e) {
    const ta = document.getElementById(textId);
    if (ta) ta.value = e.target.result || '';
    const ext = (file.name.split('.').pop() || '').toLowerCase();
    const fmt = document.getElementById(fmtId);
    if (fmt) {
      if (ext === 'sld' || ext === 'xml') fmt.value = 'sld';
      else if (ext === 'css') fmt.value = 'css';
      else if (ext === 'json' || ext === 'mbstyle') fmt.value = 'mbstyle';
    }
    if (nameId) {
      const ni = document.getElementById(nameId);
      if (ni && !ni.value.trim()) {
        ni.value = file.name.replace(/\.[^.]+$/, '').replace(/[^A-Za-z0-9_-]/g, '_');
      }
    }
    const st = document.getElementById(statusId);
    if (st) {
      st.classList.remove('err');
      st.textContent = rgsT('styles.loaded_prefix', 'Loaded') + ' ' + file.name + ' (' + (file.size / 1024).toFixed(1) + ' KB) ' + rgsT('styles.loaded_suffix', 'into Definition');
    }
  };
  reader.onerror = function() {
    const st = document.getElementById(statusId);
    if (st) {
      st.classList.add('err');
      st.textContent = rgsT('styles.load_failed', 'Failed to read') + ' ' + file.name;
    }
  };
  reader.readAsText(file);
}
</script>"#;

pub fn page_styles(svc: &AppServices, auth: &AuthContext, editing: Option<&str>, lq: &ListQuery, flash: Option<(&str, bool)>) -> String {
    if !auth.is_admin() {
        return render_layout("Styles", "Manage SLD/CSS/MBStyle styles.", "styles", auth, flash, &admin_required_box());
    }
    if let Some(sname) = editing {
        let (fmt, body) = svc
            .catalog
            .read_style_content(sname)
            .map(|(i, c)| (i.format.as_str().to_string(), c))
            .unwrap_or_else(|_| ("sld".to_string(), String::new()));
        let enc_s = enc_param(sname);
        let content = format!(
            r#"<div class="gs-card"><h3>{s_edit}: {} <span class="badge badge-info">{}</span></h3>
<div class="style-upload-box">
  <label style="font-weight:700;font-size:12px;color:var(--text-soft)">{s_up}</label>
  <input type="file" id="editStyleFile" accept=".sld,.xml,.css,.json,.mbstyle" onchange="loadStyleFile(this, null, 'editStyleFmt', 'editStyleBody', 'editUploadStatus')"/>
  <span id="editUploadStatus" class="style-upload-status"></span>
</div>
<form method="post" action="/web/styles/save">
  <input type="hidden" name="name" value="{}"/>
  <div class="form-row"><label>{s_fmt}</label><select id="editStyleFmt" name="format"><option value="sld" {s_sld}>SLD 1.0/1.1</option><option value="css" {s_css}>CSS</option><option value="mbstyle" {s_mb}>MBStyle JSON</option></select></div>
  <div class="form-row"><label>{s_def}</label><textarea id="editStyleBody" name="content" class="code">{}</textarea></div>
  <button type="submit" class="btn btn-primary">{s_save}</button>
  <a class="btn" href="/web/styles">{s_back}</a>
</form></div>
<div class="gs-card"><h3>{s_leg_prev}</h3><div class="legend-swatch-box" style="max-width:none;padding:10px 14px"><img src="/wms?SERVICE=WMS&REQUEST=GetLegendGraphic&FORMAT=image/png&STYLE={enc_s}" alt="Legend" style="max-height:none;max-width:100%"/></div></div>{STYLE_UPLOAD_JS}"#,
            esc(sname), esc(&fmt), esc(sname), esc(&body),
            s_edit = esc(&i18n::tr("styles.edit_prefix")),
            s_up = esc(&i18n::tr("styles.upload_label")),
            s_fmt = esc(&i18n::tr("styles.format")),
            s_def = esc(&i18n::tr("styles.definition")),
            s_save = esc(&i18n::tr("styles.validate_save")),
            s_back = esc(&i18n::tr("styles.back_to_styles")),
            s_leg_prev = esc(&i18n::tr("styles.legend_preview")),
            s_sld = if fmt == "sld" { "selected" } else { "" },
            s_css = if fmt == "css" { "selected" } else { "" },
            s_mb = if fmt == "mbstyle" { "selected" } else { "" },
        );
        let dash_lbl = i18n::tr("nav.dashboard");
        let styles_lbl = i18n::tr("pages.styles_title");
        let back_lbl = i18n::tr("header.back_to_styles");
        let crumbs = [(dash_lbl.as_str(), Some("/web/")), (styles_lbl.as_str(), Some("/web/styles")), (sname, None)];
        return render_layout_with_nav(&i18n::tr("pages.style_editor_title"), &i18n::tr("pages.style_editor_desc"), "styles", auth, flash, &crumbs, Some("/web/styles"), Some(&back_lbl), &content);
    }

    let mut ws_set: BTreeSet<String> = BTreeSet::new();
    let all = svc.catalog.read(|d| d.styles.values().cloned().collect::<Vec<_>>());
    for s in &all {
        ws_set.insert(s.workspace.clone().unwrap_or_else(|| "__global__".to_string()));
    }
    let filtered: Vec<_> = all
        .into_iter()
        .filter(|s| {
            let sws = s.workspace.as_deref().unwrap_or("__global__");
            let full = s.prefixed_name();
            (lq.ws.is_empty() || sws.eq_ignore_ascii_case(&lq.ws))
                && (lq.kind.is_empty() || s.format.as_str().eq_ignore_ascii_case(&lq.kind))
                && matches_ci(&full, &lq.name)
                && (lq.q.is_empty() || matches_ci(&full, &lq.q) || matches_ci(&s.filename, &lq.q) || matches_ci(s.format.as_str(), &lq.q))
        })
        .collect();
    let ws_list: Vec<String> = ws_set.into_iter().collect();
    let kind_opts = vec![
        ("sld".into(), "SLD".into()),
        ("css".into(), "CSS".into()),
        ("mbstyle".into(), "MBStyle".into()),
    ];
    let (slice, total, cur, total_pages, start_1) = paginate_slice(&filtered, lq);
    let mut rows: String = slice
        .iter()
        .map(|s| {
            let n = s.prefixed_name();
            let enc_n = enc_param(&n);
            let ws_lbl = s.workspace.as_deref().map(|w| w.to_string()).unwrap_or_else(|| i18n::tr("common.global"));
            format!(
                r#"<tr><td><div class="legend-swatch-box"><img src="/wms?SERVICE=WMS&REQUEST=GetLegendGraphic&FORMAT=image/png&STYLE={enc_n}&WIDTH=26&HEIGHT=20" alt="Legend" loading="lazy"/></div></td><td><strong>{}</strong></td><td>{}</td><td><span class="badge badge-info">{}</span></td><td><code>{}</code></td><td><a class="btn btn-sm" href="/web/styles?edit={enc_n}">{}</a> <form method="post" action="/web/styles/delete" class="inline-form"><input type="hidden" name="name" value="{}"/><button class="btn btn-danger btn-sm">{}</button></form></td></tr>"#,
                esc(&n), esc(&ws_lbl), esc(s.format.as_str()), esc(&s.filename), esc(&i18n::tr("common.edit")), esc(&n), esc(&i18n::tr("common.delete"))
            )
        })
        .collect();
    if rows.is_empty() {
        rows = r#"<tr><td colspan="6" style="text-align:center;color:var(--muted);padding:20px">No matching styles found.</td></tr>"#.to_string();
    }
    let fbar = render_filter_bar("/web/styles", lq, Some(&ws_list), &i18n::tr("common.format"), &kind_opts, "e.g. polygon");
    let pager = render_pagination("/web/styles", lq, total, cur, total_pages, start_1, slice.len());
    let content = format!(
        r#"<div class="gs-card"><h3>{s_create}</h3>
<div class="style-upload-box">
  <label style="font-weight:700;font-size:12px;color:var(--text-soft)">{s_up}</label>
  <input type="file" id="newStyleFile" accept=".sld,.xml,.css,.json,.mbstyle" onchange="loadStyleFile(this, 'newStyleName', 'newStyleFmt', 'newStyleBody', 'newUploadStatus')"/>
  <span id="newUploadStatus" class="style-upload-status"></span>
</div>
<form method="post" action="/web/styles/save" class="form-grid">
  <div class="form-row"><label>{s_name}</label><input id="newStyleName" name="name" placeholder="my_style" required/></div>
  <div class="form-row"><label>{s_fmt}</label><select id="newStyleFmt" name="format"><option value="sld">SLD</option><option value="css">CSS</option><option value="mbstyle">MBStyle JSON</option></select></div>
  <div class="form-row" style="grid-column:1/-1"><label>{s_def}</label><textarea id="newStyleBody" name="content" class="code" style="min-height:150px">fill: #3b82f6;
fill-opacity: 0.7;
stroke: #1e3a8a;
stroke-width: 1.5;</textarea></div>
  <div><button type="submit" class="btn btn-primary">{s_btn}</button></div>
</form></div>
<div class="gs-card"><h3>{s_cfg}</h3>{fbar}<table class="gs-table"><thead><tr><th>{t_leg}</th><th>{t_name}</th><th>{t_ws}</th><th>{t_fmt}</th><th>{t_file}</th><th>{t_act}</th></tr></thead><tbody>{rows}</tbody></table>{pager}</div>{STYLE_UPLOAD_JS}"#,
        s_create = esc(&i18n::tr("styles.create_title")),
        s_up = esc(&i18n::tr("styles.upload_label")),
        s_name = esc(&i18n::tr("styles.style_name")),
        s_fmt = esc(&i18n::tr("styles.format")),
        s_def = esc(&i18n::tr("styles.definition")),
        s_btn = esc(&i18n::tr("styles.validate_create")),
        s_cfg = esc(&i18n::tr("styles.configured_title")),
        t_leg = esc(&i18n::tr("table.legend")),
        t_name = esc(&i18n::tr("table.name")),
        t_ws = esc(&i18n::tr("table.workspace")),
        t_fmt = esc(&i18n::tr("table.format")),
        t_file = esc(&i18n::tr("table.file")),
        t_act = esc(&i18n::tr("table.actions")),
    );
    render_layout(&i18n::tr("pages.styles_title"), &i18n::tr("pages.styles_desc"), "styles", auth, flash, &content)
}
