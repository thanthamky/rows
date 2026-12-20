use crate::i18n;
use crate::layout::{admin_required_box, esc, render_layout};
use rgs_gwc::GwcManager;
use rgs_ows::AppServices;
use rgs_security::AuthContext;
use sysinfo::System;

fn render_layer_gallery(svc: &AppServices, auth: &AuthContext, limit: usize, heading_key: &str) -> String {
    use rgs_core::LayerType;

    let items = svc.catalog.read(|d| {
        d.layers
            .values()
            .filter(|l| l.enabled)
            .filter(|l| svc.security.can_access_layer(auth, &l.workspace, &l.name, "r"))
            .take(limit)
            .map(|l| {
                let key = l.prefixed_name();
                let (title, srs) = if l.layer_type == LayerType::Raster {
                    d.coverages
                        .get(&key)
                        .map(|c| (c.title.clone(), c.srs.clone()))
                        .unwrap_or_default()
                } else {
                    d.feature_types
                        .get(&key)
                        .map(|f| (f.title.clone(), f.srs.clone()))
                        .unwrap_or_default()
                };
                (l.clone(), title, srs)
            })
            .collect::<Vec<_>>()
    });

    let heading = esc(&i18n::tr(heading_key));
    let view_all = esc(&i18n::tr("home.view_all_gallery"));
    let open_map = esc(&i18n::tr("home.open_map"));

    let cards: String = if items.is_empty() {
        format!(
            r#"<div style="grid-column:1/-1;text-align:center;color:var(--muted);padding:24px 12px">{}</div>"#,
            esc(&i18n::tr("common.no_results"))
        )
    } else {
        items
            .into_iter()
            .map(|(l, meta_title, meta_srs)| {
                let full_name = l.prefixed_name();
                let enc_name = percent_encoding::utf8_percent_encode(&full_name, percent_encoding::NON_ALPHANUMERIC).to_string();
                let enc_style = percent_encoding::utf8_percent_encode(&l.default_style, percent_encoding::NON_ALPHANUMERIC).to_string();
                let bb = svc.layer_bbox_in_crs(&l, "EPSG:4326");
                let (mut minx, mut miny, mut maxx, mut maxy) = (bb.minx, bb.miny, bb.maxx, bb.maxy);
                if (maxx - minx).abs() < 1e-6 {
                    minx -= 0.1;
                    maxx += 0.1;
                }
                if (maxy - miny).abs() < 1e-6 {
                    miny -= 0.1;
                    maxy += 0.1;
                }
                let is_raster = l.layer_type == LayerType::Raster;
                let (type_lbl, type_bg, type_fg) = if is_raster {
                    ("RASTER", "rgba(254, 243, 199, 0.94)", "#92400e")
                } else {
                    ("VECTOR", "rgba(224, 242, 254, 0.94)", "#075985")
                };
                let display_title = if meta_title.trim().is_empty() { l.name.clone() } else { meta_title };
                let srs_txt = if meta_srs.trim().is_empty() { "EPSG:4326".to_string() } else { meta_srs };
                let thumb_url = format!(
                    "/wms?SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS={enc_name}&STYLES={enc_style}&SRS=EPSG:4326&BBOX={minx:.6},{miny:.6},{maxx:.6},{maxy:.6}&WIDTH=320&HEIGHT=200&FORMAT=image/png"
                );
                format!(
                    r#"<a class="gallery-card" href="/web/preview?layer={enc_name}">
  <div class="gallery-thumb">
    <img src="{thumb_url}" alt="{alt}" loading="lazy"/>
    <div class="gallery-thumb-badges">
      <span class="gallery-type-pill" style="background:{type_bg};color:{type_fg}">{type_lbl}</span>
      <span class="gallery-ws-pill">{ws}</span>
    </div>
  </div>
  <div class="gallery-body">
    <div class="gallery-title" title="{alt}">{alt}</div>
    <div class="gallery-sub" title="{sub}">{sub}</div>
  </div>
  <div class="gallery-foot">
    <span class="srs-tag">{srs}</span>
    <span>{open_map}</span>
  </div>
</a>"#,
                    alt = esc(&display_title),
                    ws = esc(&l.workspace),
                    sub = esc(&full_name),
                    srs = esc(&srs_txt),
                )
            })
            .collect()
    };

    format!(
        r#"<div class="gs-card">
  <h2><span>{heading}</span><a class="btn btn-sm" href="/web/preview">{view_all}</a></h2>
  <div class="gallery-grid">{cards}</div>
</div>"#
    )
}

fn render_about_ownership_card(svc: &AppServices, gdal_txt: &str) -> String {
    let c = svc.catalog.read(|d| d.global.contact.clone());
    let or_dash = |s: &str| {
        if s.trim().is_empty() { "—".to_string() } else { esc(s) }
    };
    let city = c.address_city.trim();
    let country = c.address_country.trim();
    let loc = match (city.is_empty(), country.is_empty()) {
        (true, true) => "—".to_string(),
        (false, true) => esc(city),
        (true, false) => esc(country),
        (false, false) => format!("{}, {}", esc(city), esc(country)),
    };
    let res_html = if c.online_resource.trim().is_empty() {
        "—".to_string()
    } else if c.online_resource.starts_with("http://") || c.online_resource.starts_with("https://") {
        format!(r#"<a href="{0}" target="_blank" rel="noopener">{0}</a>"#, esc(&c.online_resource))
    } else {
        esc(&c.online_resource)
    };
    format!(
        r#"<div class="gs-card">
  <h2><span>{title}</span><span class="badge badge-info">v{ver}</span></h2>
  <div class="about-grid">
    <div class="about-item"><span class="about-item-lbl">{lbl_ver}</span><span class="about-item-val">ROWS (Rust OGC Web Service) v{ver}</span></div>
    <div class="about-item"><span class="about-item-lbl">{lbl_eng}</span><span class="about-item-val">Rust + Axum + GeoRust + OpenLayers 10</span></div>
    <div class="about-item"><span class="about-item-lbl">{lbl_bk}</span><span class="about-item-val">{bk}</span></div>
    <div class="about-item"><span class="about-item-lbl">{lbl_lic}</span><span class="about-item-val">GPL-2.0-or-later</span></div>
    <div class="about-item"><span class="about-item-lbl">{lbl_org}</span><span class="about-item-val">{org}</span></div>
    <div class="about-item"><span class="about-item-lbl">{lbl_cp}</span><span class="about-item-val">{cp}</span></div>
    <div class="about-item"><span class="about-item-lbl">{lbl_pos}</span><span class="about-item-val">{pos}</span></div>
    <div class="about-item"><span class="about-item-lbl">{lbl_loc}</span><span class="about-item-val">{loc}</span></div>
    <div class="about-item about-item-wide"><span class="about-item-lbl">{lbl_email}</span><span class="about-item-val">{email}</span></div>
    <div class="about-item about-item-wide"><span class="about-item-lbl">{lbl_res}</span><span class="about-item-val">{res_html}</span></div>
  </div>
</div>"#,
        title = esc(&i18n::tr("home.about_title")),
        ver = env!("CARGO_PKG_VERSION"),
        lbl_ver = esc(&i18n::tr("home.version_label")),
        lbl_eng = esc(&i18n::tr("home.engine_label")),
        lbl_bk = esc(&i18n::tr("home.backend_label")),
        lbl_lic = esc(&i18n::tr("home.license_label")),
        lbl_org = esc(&i18n::tr("home.org_label")),
        lbl_cp = esc(&i18n::tr("home.contact_label")),
        lbl_pos = esc(&i18n::tr("home.position_label")),
        lbl_email = esc(&i18n::tr("home.email_label")),
        lbl_loc = esc(&i18n::tr("home.location_label")),
        lbl_res = esc(&i18n::tr("home.resource_label")),
        bk = esc(gdal_txt),
        org = or_dash(&c.contact_organization),
        cp = or_dash(&c.contact_person),
        pos = or_dash(&c.contact_position),
        email = or_dash(&c.contact_email),
    )
}

fn render_services_hub_card() -> String {
    format!(
        r##"<div class="gs-card">
  <h2><span>{services_hub_title}</span><span class="badge badge-ok">{all_active}</span></h2>
  <div class="cap-grid">
    <a class="cap-pill" style="--pill-bg:var(--sky-soft);--pill-fg:var(--sky-fg)" href="/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities" target="_blank"><strong>WMS 1.3.0 / 1.1.1</strong><span>GetMap · FeatureInfo</span></a>
    <a class="cap-pill" style="--pill-bg:var(--indigo-soft);--pill-fg:var(--indigo-fg)" href="/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetCapabilities" target="_blank"><strong>WFS 2.0 / WFS-T</strong><span>GeoJSON · CSV · SHP</span></a>
    <a class="cap-pill" style="--pill-bg:var(--amber-soft);--pill-fg:var(--amber-fg)" href="/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCapabilities" target="_blank"><strong>WCS 2.0.1</strong><span>GeoTIFF · ArcGrid</span></a>
    <a class="cap-pill" style="--pill-bg:var(--emerald-soft);--pill-fg:var(--emerald-fg)" href="/gwc/service/wmts?SERVICE=WMTS&REQUEST=GetCapabilities" target="_blank"><strong>WMTS / TMS / XYZ</strong><span>PNG &amp; Vector MVT</span></a>
    <a class="cap-pill" style="--pill-bg:var(--violet-soft);--pill-fg:var(--violet-fg)" href="/csw?SERVICE=CSW&REQUEST=GetCapabilities" target="_blank"><strong>CSW 2.0.2</strong><span>Catalog Metadata</span></a>
    <a class="cap-pill" style="--pill-bg:var(--rose-soft);--pill-fg:var(--rose-fg)" href="/wps?SERVICE=WPS&REQUEST=GetCapabilities" target="_blank"><strong>WPS 1.0.0</strong><span>GeoRust Processes</span></a>
    <a class="cap-pill" style="--pill-bg:var(--teal-soft);--pill-fg:var(--teal-fg)" href="/ogc/features/v1?f=html" target="_blank"><strong>OGC API - Features</strong><span>CRUD · CQL · OpenAPI</span></a>
    <a class="cap-pill" style="--pill-bg:var(--sky-soft);--pill-fg:var(--sky-fg)" href="/ogc" target="_blank"><strong>OGC API Hub</strong><span>Tiles · Maps · Styles</span></a>
  </div>
</div>"##,
        services_hub_title = esc(&i18n::tr("home.services_hub_title")),
        all_active = esc(&i18n::tr("common.all_active")),
    )
}

pub fn page_home(svc: &AppServices, gwc: &GwcManager, auth: &AuthContext) -> String {
    use rgs_core::LayerType;
    use std::collections::BTreeMap;

    let gdal_txt = rgs_store::gdal_fallback::gdal_version().unwrap_or_else(|| "Pure GeoRust".into());

    // Anonymous portal: Version & Ownership + Public Layer Gallery ONLY (no admin stats/metrics/logs).
    if !auth.authenticated {
        let gallery = render_layer_gallery(svc, auth, 8, "home.public_gallery");
        let about = render_about_ownership_card(svc, &gdal_txt);
        let content = format!(
            r##"<div class="gs-hero">
  <div>
    <span class="gs-hero-eyebrow">{role_guest}</span>
    <h2 class="gs-hero-title">{anon_title}</h2>
    <p class="gs-hero-sub">{anon_sub}</p>
  </div>
  <div class="gs-hero-actions">
    <a class="btn btn-primary" href="/web/preview">{btn_browse}</a>
    <a class="btn" href="/web/contact">{btn_contact}</a>
  </div>
</div>
{about}
{gallery}"##,
            role_guest = esc(&i18n::tr("home.role_guest")),
            anon_title = esc(&i18n::tr("home.anon_hero_title")),
            anon_sub = esc(&i18n::tr("home.anon_hero_sub")),
            btn_browse = esc(&i18n::tr("home.browse_public")),
            btn_contact = esc(&i18n::tr("home.contact_ownership")),
        );
        return render_layout(&i18n::tr("home.anon_hero_title"), &i18n::tr("home.anon_hero_sub"), "home", auth, None, &content);
    }

    // General user portal: Accessible Layers Gallery + Public OGC Services Hub + Version & Ownership.
    if !auth.is_admin() {
        let gallery = render_layer_gallery(svc, auth, 8, "home.accessible_gallery");
        let services_hub = render_services_hub_card();
        let about = render_about_ownership_card(svc, &gdal_txt);
        let content = format!(
            r##"<div class="gs-hero">
  <div>
    <span class="gs-hero-eyebrow">{role_member}</span>
    <h2 class="gs-hero-title">{mem_title}, {uname}</h2>
    <p class="gs-hero-sub">{mem_sub}</p>
  </div>
  <div class="gs-hero-actions">
    <a class="btn btn-primary" href="/web/preview">{btn_browse}</a>
    <a class="btn btn-soft" href="/ogc" target="_blank">{btn_ogc}</a>
    <a class="btn" href="/web/contact">{btn_contact}</a>
  </div>
</div>
{gallery}
{services_hub}
{about}"##,
            role_member = esc(&i18n::tr("home.role_member")),
            mem_title = esc(&i18n::tr("home.member_hero_title")),
            uname = esc(&auth.username),
            mem_sub = esc(&i18n::tr("home.member_hero_sub")),
            btn_browse = esc(&i18n::tr("home.browse_public")),
            btn_ogc = esc(&i18n::tr("home.ogc_apis")),
            btn_contact = esc(&i18n::tr("home.contact_ownership")),
        );
        return render_layout(&i18n::tr("pages.home_title"), &i18n::tr("home.member_hero_sub"), "home", auth, None, &content);
    }

    // Admin portal: full executive dashboard with KPIs, Featured Gallery, breakdown, metrics, history & health.
    let (ws, ds, cs, vec_n, ras_n, groups, styles, sld_n, other_style_n, store_types, sample_layers) = svc.catalog.read(|d| {
        let vec_n = d.layers.values().filter(|l| l.layer_type == LayerType::Vector).count();
        let ras_n = d.layers.values().filter(|l| l.layer_type == LayerType::Raster).count();
        let sld_n = d.styles.values().filter(|s| s.format == rgs_core::StyleFormat::Sld).count();
        let mut st_map: BTreeMap<String, usize> = BTreeMap::new();
        for s in d.data_stores.values() {
            *st_map.entry(s.store_type.clone()).or_insert(0) += 1;
        }
        for s in d.coverage_stores.values() {
            *st_map.entry(s.store_type.clone()).or_insert(0) += 1;
        }
        let samples: Vec<(String, String)> = d
            .layers
            .values()
            .filter(|l| l.enabled)
            .take(10)
            .map(|l| (l.prefixed_name(), l.layer_type.as_str().to_string()))
            .collect();
        (
            d.workspaces.len(),
            d.data_stores.len(),
            d.coverage_stores.len(),
            vec_n,
            ras_n,
            d.layer_groups.len(),
            d.styles.len(),
            sld_n,
            d.styles.len().saturating_sub(sld_n),
            st_map,
            samples,
        )
    });

    let total_layers = vec_n + ras_n;
    let total_stores = ds + cs;
    let (hits, misses, cached_tiles, cached_bytes) = gwc.cache_stats();
    let hit_rate = if hits + misses > 0 { (hits as f64 / (hits + misses) as f64) * 100.0 } else { 0.0 };

    let snap = svc.stats.snapshot();
    let total_req = snap["total_requests"].as_u64().unwrap_or(0);
    let total_err = snap["total_errors"].as_u64().unwrap_or(0);
    let avg_ms = snap["avg_latency_ms"].as_f64().unwrap_or(0.0);
    let uptime = snap["uptime_seconds"].as_i64().unwrap_or(0);

    // Donut chart segments (r=42, circumference = 263.89)
    let circ = 263.89f64;
    let denom = (vec_n + ras_n + groups).max(1) as f64;
    let v_len = (vec_n as f64 / denom) * circ;
    let r_len = (ras_n as f64 / denom) * circ;
    let g_len = (groups as f64 / denom) * circ;

    // Store type chips
    let chip_palette = [
        ("var(--sky-soft)", "var(--sky-fg)"),
        ("var(--indigo-soft)", "var(--indigo-fg)"),
        ("var(--emerald-soft)", "var(--emerald-fg)"),
        ("var(--amber-soft)", "var(--amber-fg)"),
        ("var(--violet-soft)", "var(--violet-fg)"),
        ("var(--rose-soft)", "var(--rose-fg)"),
        ("var(--teal-soft)", "var(--teal-fg)"),
    ];
    let stores_suffix = i18n::tr("home.stores_suffix");
    let store_chips: String = store_types
        .iter()
        .enumerate()
        .map(|(i, (k, v))| {
            let (bg, fg) = chip_palette[i % chip_palette.len()];
            format!(
                r#"<div class="store-chip" style="--chip-bg:{bg};--chip-fg:{fg}"><strong>{}</strong><span>{v} {}</span></div>"#,
                esc(k),
                esc(&stores_suffix)
            )
        })
        .collect();

    // API Calling Metrics Bars
    let svc_defs = [
        ("WMS", "#0284c7"),
        ("WFS", "#4f46e5"),
        ("WCS", "#d97706"),
        ("WMTS/GWC", "#059669"),
        ("OGCAPI", "#0d9488"),
        ("REST", "#7c3aed"),
        ("CSW", "#64748b"),
        ("WPS", "#e11d48"),
    ];
    let by_svc = snap["by_service"].as_object();
    let max_calls = svc_defs
        .iter()
        .map(|(name, _)| by_svc.and_then(|m| m.get(*name)).and_then(|v| v.as_u64()).unwrap_or(0))
        .max()
        .unwrap_or(0)
        .max(1);
    let api_bars: String = svc_defs
        .iter()
        .map(|(name, color)| {
            let count = by_svc.and_then(|m| m.get(*name)).and_then(|v| v.as_u64()).unwrap_or(0);
            let pct = (count as f64 / max_calls as f64) * 100.0;
            format!(
                r#"<div class="bar-row"><span class="bar-name">{name}</span><div class="bar-track"><div class="bar-fill" style="width:{pct:.1}%;background:{color}"></div></div><span class="bar-val">{count}</span></div>"#
            )
        })
        .collect();

    let (mut s2xx, mut s4xx, mut s5xx) = (0u64, 0u64, 0u64);
    if let Some(st_obj) = snap["by_status"].as_object() {
        for (k, v) in st_obj {
            let code: u16 = k.parse().unwrap_or(0);
            let cnt = v.as_u64().unwrap_or(0);
            if (200..400).contains(&code) { s2xx += cnt; }
            else if (400..500).contains(&code) { s4xx += cnt; }
            else if code >= 500 { s5xx += cnt; }
        }
    }

    // Recent Changes History Timeline
    let recent_changes = svc.audit.recent(10);
    let timeline_html: String = if recent_changes.is_empty() {
        format!(
            r#"<div class="tl-item"><div class="tl-dot" style="background:var(--sky-soft);color:var(--sky-fg)">i</div><div class="tl-body"><div class="tl-head"><strong>{}</strong></div><div class="tl-meta">{}</div></div></div>"#,
            esc(&i18n::tr("home.no_changes")),
            esc(&i18n::tr("home.no_changes_desc")),
        )
    } else {
        recent_changes
            .into_iter()
            .map(|ev| {
                let (bg, fg, glyph) = match ev.category.as_str() {
                    "Layer" => ("var(--sky-soft)", "var(--sky-fg)", "L"),
                    "Store" => ("var(--violet-soft)", "var(--violet-fg)", "S"),
                    "Workspace" => ("var(--indigo-soft)", "var(--indigo-fg)", "W"),
                    "Style" => ("var(--rose-soft)", "var(--rose-fg)", "T"),
                    "Security" => ("var(--amber-soft)", "var(--amber-fg)", "K"),
                    "TileCache" => ("var(--emerald-soft)", "var(--emerald-fg)", "G"),
                    "Service" => ("var(--teal-soft)", "var(--teal-fg)", "A"),
                    _ => ("var(--bg-muted)", "var(--text-soft)", "O"),
                };
                format!(
                    r#"<div class="tl-item"><div class="tl-dot" style="background:{bg};color:{fg}">{glyph}</div><div class="tl-body"><div class="tl-head"><span class="badge" style="background:{bg};color:{fg}">{}</span><strong>{}</strong><span>{}</span></div><div class="tl-meta">by <strong>{}</strong> · {} · {}</div></div></div>"#,
                    esc(&ev.action), esc(&ev.target), esc(&ev.detail), esc(&ev.actor), esc(&ev.category), esc(&ev.timestamp)
                )
            })
            .collect()
    };

    // Lightweight targeted memory snapshot (avoids scanning every /proc process/disk/NIC per request).
    let mut sys = System::new();
    sys.refresh_memory();
    let mem_total = sys.total_memory().max(1);
    let mem_used = sys.used_memory();
    let mem_pct = (mem_used as f64 / mem_total as f64) * 100.0;
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let uptime_human = if uptime >= 3600 {
        format!("{}h {}m", uptime / 3600, (uptime % 3600) / 60)
    } else if uptime >= 60 {
        format!("{}m {}s", uptime / 60, uptime % 60)
    } else {
        format!("{uptime}s")
    };
    let featured_gallery = render_layer_gallery(svc, auth, 6, "home.featured_gallery");
    let services_hub = render_services_hub_card();

    let quick_layers: String = sample_layers
        .into_iter()
        .map(|(n, lt)| {
            let enc = percent_encoding::utf8_percent_encode(&n, percent_encoding::NON_ALPHANUMERIC);
            let dot = if lt == "RASTER" { "#d97706" } else { "#0284c7" };
            format!(r#"<a class="quick-layer-pill" href="/web/preview?layer={enc}"><span style="display:inline-block;width:7px;height:7px;border-radius:50%;background:{dot};margin-right:6px"></span>{}</a>"#, esc(&n))
        })
        .collect();

    let content = format!(
        r##"<div class="gs-hero">
  <div>
    <span class="gs-hero-eyebrow">{role_admin}</span>
    <h2 class="gs-hero-title">{hero_title}</h2>
    <p class="gs-hero-sub">{h_uptime} <strong>{uptime_human}</strong> · {h_sessions} <strong>{}</strong> · {h_engine} <strong>Rust + GeoRust + OpenLayers 10</strong> · {h_backend} <strong>{}</strong></p>
  </div>
  <div class="gs-hero-actions">
    <a class="btn btn-primary" href="/web/preview">{btn_open_preview}</a>
    <a class="btn btn-soft" href="/web/upload">{btn_upload}</a>
    <a class="btn" href="/web/stores">{btn_add_store}</a>
    <a class="btn" href="/ogc" target="_blank">{btn_ogc}</a>
  </div>
</div>

<div class="gs-stats">
  <div class="gs-stat" style="--accent:var(--sky);--accent-soft:var(--sky-soft)">
    <div class="gs-stat-ico"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 17 12 22 22 17"/><polyline points="2 12 12 17 22 12"/></svg></div>
    <div><div class="gs-stat-val">{total_layers}</div><div class="gs-stat-lbl">{kpi_layers}</div><div class="gs-stat-sub">{vec_n} {lbl_vec} · {ras_n} {lbl_ras}</div></div>
  </div>
  <div class="gs-stat" style="--accent:var(--violet);--accent-soft:var(--violet-soft)">
    <div class="gs-stat-ico"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M21 12c0 1.66-4 3-9 3s-9-1.34-9-3"/><path d="M3 5v14c0 1.66 4 3 9 3s9-1.34 9-3V5"/></svg></div>
    <div><div class="gs-stat-val">{total_stores}</div><div class="gs-stat-lbl">{kpi_stores}</div><div class="gs-stat-sub">{ds} {lbl_vec} · {cs} {lbl_ras}</div></div>
  </div>
  <div class="gs-stat" style="--accent:var(--indigo);--accent-soft:var(--indigo-soft)">
    <div class="gs-stat-ico"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/></svg></div>
    <div><div class="gs-stat-val">{ws}</div><div class="gs-stat-lbl">{kpi_ws}</div><div class="gs-stat-sub">{groups} {lbl_groups}</div></div>
  </div>
  <div class="gs-stat" style="--accent:var(--rose);--accent-soft:var(--rose-soft)">
    <div class="gs-stat-ico"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><circle cx="13.5" cy="6.5" r=".5"/><circle cx="17.5" cy="10.5" r=".5"/><circle cx="8.5" cy="7.5" r=".5"/><circle cx="6.5" cy="12.5" r=".5"/><path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.93 0 1.5-.67 1.5-1.5 0-.39-.15-.74-.39-1.01-.23-.26-.38-.61-.38-.99 0-.83.67-1.5 1.5-1.5H16c3.31 0 6-2.69 6-6 0-4.96-4.49-9-10-9z"/></svg></div>
    <div><div class="gs-stat-val">{styles}</div><div class="gs-stat-lbl">{kpi_styles}</div><div class="gs-stat-sub">{sld_n} SLD · {other_style_n} CSS/MB</div></div>
  </div>
  <div class="gs-stat" style="--accent:var(--emerald);--accent-soft:var(--emerald-soft)">
    <div class="gs-stat-ico"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><rect x="3" y="3" width="7" height="7"/><rect x="14" y="3" width="7" height="7"/><rect x="14" y="14" width="7" height="7"/><rect x="3" y="14" width="7" height="7"/></svg></div>
    <div><div class="gs-stat-val">{cached_tiles}</div><div class="gs-stat-lbl">{kpi_tiles}</div><div class="gs-stat-sub">{hit_rate:.0}% {lbl_hit} · {:.2} MB</div></div>
  </div>
  <div class="gs-stat" style="--accent:var(--amber);--accent-soft:var(--amber-soft)">
    <div class="gs-stat-ico"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><polyline points="22 12 18 12 15 21 9 3 6 12 2 12"/></svg></div>
    <div><div class="gs-stat-val">{total_req}</div><div class="gs-stat-lbl">{kpi_api}</div><div class="gs-stat-sub">{total_err} err · {avg_ms:.1} ms {lbl_avg}</div></div>
  </div>
</div>

{featured_gallery}

<div class="dash-grid-2">
  <div class="gs-card">
    <h2><span>{breakdown_title}</span><span class="badge badge-vec">{total_layers} · {total_stores}</span></h2>
    <div class="donut-wrap">
      <svg width="118" height="118" viewBox="0 0 110 110">
        <circle cx="55" cy="55" r="42" fill="none" stroke="var(--bg-muted)" stroke-width="14"/>
        <circle cx="55" cy="55" r="42" fill="none" stroke="#0284c7" stroke-width="14"
          stroke-dasharray="{v_len:.2} {circ:.2}" stroke-dashoffset="0" transform="rotate(-90 55 55)"/>
        <circle cx="55" cy="55" r="42" fill="none" stroke="#d97706" stroke-width="14"
          stroke-dasharray="{r_len:.2} {circ:.2}" stroke-dashoffset="-{v_len:.2}" transform="rotate(-90 55 55)"/>
        <circle cx="55" cy="55" r="42" fill="none" stroke="#0d9488" stroke-width="14"
          stroke-dasharray="{g_len:.2} {circ:.2}" stroke-dashoffset="-{vr_off:.2}" transform="rotate(-90 55 55)"/>
        <text x="55" y="53" text-anchor="middle" font-size="20" font-weight="800" fill="var(--text)">{total_layers}</text>
        <text x="55" y="68" text-anchor="middle" font-size="9.5" font-weight="600" fill="var(--muted)">{layers_word}</text>
      </svg>
      <div class="legend-list">
        <div class="legend-row"><span class="legend-label"><i class="legend-swatch" style="background:#0284c7"></i>{lbl_vec_full}</span><strong>{vec_n}</strong></div>
        <div class="legend-row"><span class="legend-label"><i class="legend-swatch" style="background:#d97706"></i>{lbl_ras_full}</span><strong>{ras_n}</strong></div>
        <div class="legend-row"><span class="legend-label"><i class="legend-swatch" style="background:#0d9488"></i>{lbl_groups}</span><strong>{groups}</strong></div>
        <div class="legend-row"><span class="legend-label"><i class="legend-swatch" style="background:#e11d48"></i>{lbl_carto}</span><strong>{styles}</strong></div>
      </div>
    </div>
    <div class="store-chips">{store_chips}</div>
  </div>

  <div class="gs-card">
    <h2><span>{api_metrics_title}</span><span class="badge badge-info">{avg_ms:.1} ms {lbl_avg}</span></h2>
    <div class="bar-list">{api_bars}</div>
    <div class="status-pills">
      <span class="pill-metric" style="background:var(--emerald-soft);color:var(--emerald-fg)">2xx/3xx OK: {s2xx}</span>
      <span class="pill-metric" style="background:var(--amber-soft);color:var(--amber-fg)">4xx Client: {s4xx}</span>
      <span class="pill-metric" style="background:var(--rose-soft);color:var(--rose-fg)">5xx Error: {s5xx}</span>
      <a class="pill-metric" style="background:var(--sky-soft);color:var(--sky-fg)" href="/metrics" target="_blank">Prometheus /metrics ↗</a>
    </div>
  </div>
</div>

{services_hub}

<div class="dash-grid-2">
  <div class="gs-card">
    <h2><span>{recent_changes_title}</span><span class="badge badge-violet">{} {lbl_events}</span></h2>
    <div class="timeline">{timeline_html}</div>
  </div>
  <div class="gs-card">
    <h2><span>{system_health_title}</span><a class="btn btn-sm" href="/web/status">{lbl_details}</a></h2>
    <div class="meter-row">
      <div class="meter-head"><span>{mem_util}</span><span>{:.1} / {:.1} GiB ({:.0}%)</span></div>
      <div class="meter-track"><div class="meter-fill" style="width:{mem_pct:.1}%;background:linear-gradient(90deg,#0ea5e9,#6366f1)"></div></div>
    </div>
    <div class="meter-row">
      <div class="meter-head"><span>{cache_hit_ratio}</span><span>{hits} / {misses} ({hit_rate:.0}%)</span></div>
      <div class="meter-track"><div class="meter-fill" style="width:{hit_rate:.1}%;background:linear-gradient(90deg,#10b981,#0d9488)"></div></div>
    </div>
    <div class="status-pills" style="margin-bottom:14px">
      <span class="pill-metric" style="background:var(--bg-muted);color:var(--text-soft)">CPU: {cpus} {lbl_cores}</span>
      <span class="pill-metric" style="background:var(--emerald-soft);color:var(--emerald-fg)">GWC: {cached_tiles} {lbl_tiles}</span>
    </div>
    <div style="font-size:12px;font-weight:700;color:var(--text-soft);margin-top:8px">{quick_preview_label}</div>
    <div class="quick-layers">{quick_layers}</div>
  </div>
</div>"##,
        svc.security.sessions.active_count(),
        esc(&gdal_txt),
        cached_bytes as f64 / (1024.0 * 1024.0),
        svc.audit.len(),
        mem_used as f64 / 1_073_741_824.0,
        mem_total as f64 / 1_073_741_824.0,
        mem_pct,
        vr_off = v_len + r_len,
        role_admin = esc(&i18n::tr("home.role_admin")),
        hero_title = esc(&i18n::tr("home.hero_title")),
        h_uptime = esc(&i18n::tr("home.uptime")),
        h_sessions = esc(&i18n::tr("home.sessions")),
        h_engine = esc(&i18n::tr("home.engine")),
        h_backend = esc(&i18n::tr("home.backend")),
        btn_open_preview = esc(&i18n::tr("home.open_preview")),
        btn_upload = esc(&i18n::tr("home.upload_data")),
        btn_add_store = esc(&i18n::tr("home.add_store")),
        btn_ogc = esc(&i18n::tr("home.ogc_apis")),
        kpi_layers = esc(&i18n::tr("home.published_layers")),
        kpi_stores = esc(&i18n::tr("home.connected_stores")),
        kpi_ws = esc(&i18n::tr("home.workspaces")),
        kpi_styles = esc(&i18n::tr("home.styles")),
        kpi_tiles = esc(&i18n::tr("home.cached_tiles")),
        kpi_api = esc(&i18n::tr("home.api_calls")),
        lbl_vec = esc(&i18n::tr("common.vector")),
        lbl_ras = esc(&i18n::tr("common.raster")),
        lbl_groups = esc(&i18n::tr("home.layer_groups")),
        lbl_vec_full = esc(&i18n::tr("home.vector_layers")),
        lbl_ras_full = esc(&i18n::tr("home.raster_coverages")),
        lbl_carto = esc(&i18n::tr("home.carto_styles")),
        lbl_hit = esc(&i18n::tr("home.hit")),
        lbl_avg = esc(&i18n::tr("home.avg")),
        layers_word = esc(&i18n::tr("home.layers_word")),
        breakdown_title = esc(&i18n::tr("home.breakdown_title")),
        api_metrics_title = esc(&i18n::tr("home.api_metrics_title")),
        recent_changes_title = esc(&i18n::tr("home.recent_changes_title")),
        system_health_title = esc(&i18n::tr("home.system_health_title")),
        mem_util = esc(&i18n::tr("home.mem_util")),
        cache_hit_ratio = esc(&i18n::tr("home.cache_hit_ratio")),
        quick_preview_label = esc(&i18n::tr("home.quick_preview_label")),
        lbl_events = esc(&i18n::tr("home.events")),
        lbl_details = esc(&i18n::tr("common.details")),
        lbl_cores = esc(&i18n::tr("home.cores")),
        lbl_tiles = esc(&i18n::tr("home.tiles")),
    );
    render_layout(&i18n::tr("pages.home_title"), &i18n::tr("pages.home_desc"), "home", auth, None, &content)
}

pub fn page_status(svc: &AppServices, gwc: &GwcManager, auth: &AuthContext, flash: Option<(&str, bool)>) -> String {
    if !auth.is_admin() {
        return render_layout("Server Status", "Runtime diagnostics.", "status", auth, flash, &admin_required_box());
    }
    let (v_cached, r_cached) = svc.stores.cached_counts();
    let (hits, misses, files, bytes) = gwc.cache_stats();
    let gdal = rgs_store::gdal_fallback::gdal_version().unwrap_or_else(|| "Not installed (pure GeoRust active)".into());
    let stats = svc.stats.snapshot();
    let content = format!(
        r#"<div class="gs-card"><table class="gs-table">
<tr><th>Data Directory</th><td><code>{}</code></td></tr>
<tr><th>Cache Directory</th><td><code>{}</code></td></tr>
<tr><th>Uptime</th><td>{} seconds</td></tr>
<tr><th>Total Requests / Errors</th><td>{} / {} (avg {} ms)</td></tr>
<tr><th>Active Sessions</th><td>{}</td></tr>
<tr><th>Cached Vector / Raster Stores</th><td>{} / {}</td></tr>
<tr><th>Tile Cache (Hits / Misses / Files / Size)</th><td>{hits} / {misses} / {files} / {:.2} MB</td></tr>
<tr><th>GDAL/OGR Backend</th><td>{}</td></tr>
</table>
<div style="margin-top:12px">
  <form method="post" action="/web/status/reload" class="inline-form"><button class="btn btn-primary">Reload Catalog &amp; Configuration</button></form>
</div></div>"#,
        esc(&svc.catalog.data_dir.to_string_lossy()),
        esc(&gwc.cache_dir.to_string_lossy()),
        stats["uptime_seconds"],
        stats["total_requests"],
        stats["total_errors"],
        stats["avg_latency_ms"],
        svc.security.sessions.active_count(),
        v_cached, r_cached,
        bytes as f64 / (1024.0 * 1024.0),
        esc(&gdal),
    );
    render_layout("Server Status", "Summary of runtime configuration, caches, pools, and engine backends.", "status", auth, flash, &content)
}

pub fn page_system_status(svc: &AppServices, auth: &AuthContext) -> String {
    if !auth.is_admin() {
        return render_layout("System Status", "OS & hardware metrics.", "sysstatus", auth, None, &admin_required_box());
    }
    let _ = svc;
    let mut sys = System::new();
    sys.refresh_memory();
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let content = format!(
        r#"<div class="gs-card"><table class="gs-table">
<tr><th>OS</th><td>{} {}</td></tr>
<tr><th>CPU Cores</th><td>{}</td></tr>
<tr><th>Total Memory</th><td>{:.2} GiB</td></tr>
<tr><th>Used Memory</th><td>{:.2} GiB</td></tr>
<tr><th>Available Memory</th><td>{:.2} GiB</td></tr>
</table></div>"#,
        esc(&System::name().unwrap_or_default()),
        esc(&System::os_version().unwrap_or_default()),
        cpus,
        sys.total_memory() as f64 / 1_073_741_824.0,
        sys.used_memory() as f64 / 1_073_741_824.0,
        sys.available_memory() as f64 / 1_073_741_824.0,
    );
    render_layout("System Status", "Host/container CPU and memory metrics.", "sysstatus", auth, None, &content)
}

pub fn page_logs(svc: &AppServices, auth: &AuthContext) -> String {
    if !auth.is_admin() {
        return render_layout("GeoServer Logs", "Recent server logs.", "logs", auth, None, &admin_required_box());
    }
    let mut lines = String::new();
    for e in svc.logs.recent(150) {
        lines.push_str(&format!("[{}] {:<5} {} — {}\n", e.timestamp, e.level, e.target, e.message));
    }
    if lines.is_empty() {
        lines.push_str("No log entries recorded yet.\n");
    }
    let content = format!(
        r#"<div class="gs-card"><pre style="background:#0f172a;color:#e2e8f0;padding:12px;border-radius:5px;overflow:auto;max-height:540px;font-size:11.5px">{}</pre></div>"#,
        esc(&lines)
    );
    render_layout("GeoServer Logs", "Recent in-memory server log entries.", "logs", auth, None, &content)
}

pub fn page_contact(svc: &AppServices, auth: &AuthContext) -> String {
    let gdal_txt = rgs_store::gdal_fallback::gdal_version().unwrap_or_else(|| "Pure GeoRust".into());
    let content = render_about_ownership_card(svc, &gdal_txt);
    render_layout(&i18n::tr("nav.contact"), &i18n::tr("home.about_title"), "contact", auth, None, &content)
}

pub fn page_service(svc: &AppServices, auth: &AuthContext, service: &str, flash: Option<(&str, bool)>) -> String {
    if !auth.is_admin() {
        return render_layout("Service Settings", "Configure OGC service.", &format!("svc-{service}"), auth, flash, &admin_required_box());
    }
    let info = svc.catalog.read(|d| match service {
        "wms" => d.services.wms.clone(),
        "wfs" => d.services.wfs.clone(),
        "wcs" => d.services.wcs.clone(),
        "wmts" => d.services.wmts.clone(),
        "csw" => d.services.csw.clone(),
        "wps" => d.services.wps.clone(),
        _ => d.services.ogcapi.clone(),
    });
    let content = format!(
        r#"<div class="gs-card"><form method="post" action="/web/services/{s}">
  <div class="form-row"><label style="font-weight:normal"><input type="checkbox" name="enabled" value="1" {chk} style="width:auto"/> Enabled</label></div>
  <div class="form-row"><label>Title</label><input name="title" value="{}"/></div>
  <div class="form-row"><label>Maintainer</label><input name="maintainer" value="{}"/></div>
  <div class="form-row"><label>Abstract</label><textarea name="abstract_text" rows="3">{}</textarea></div>
  <div class="form-row"><label>Fees</label><input name="fees" value="{}"/></div>
  <div class="form-row"><label>Access Constraints</label><input name="access_constraints" value="{}"/></div>
  <button type="submit" class="btn btn-primary">Save Settings</button>
</form></div>"#,
        esc(&info.title), esc(&info.maintainer), esc(&info.abstract_text),
        esc(&info.fees), esc(&info.access_constraints),
        s = esc(service),
        chk = if info.enabled { "checked" } else { "" }
    );
    render_layout(&format!("{} Settings", service.to_uppercase()), "Configure metadata and enable/disable this OGC service.", &format!("svc-{service}"), auth, flash, &content)
}

pub fn page_global_settings(svc: &AppServices, auth: &AuthContext, headers: &axum::http::HeaderMap, flash: Option<(&str, bool)>) -> String {
    if !auth.is_admin() {
        return render_layout("Global Settings", "Configure global server settings.", "settings-global", auth, flash, &admin_required_box());
    }
    let g = svc.catalog.read(|d| d.global.clone());
    let eff_pfx = svc.effective_prefix(headers);
    let eff_base = svc.base_url(headers);
    let pfx_disp = if eff_pfx.is_empty() { "/ (root)".to_string() } else { esc(&eff_pfx) };
    let content = format!(
        r#"<div class="gs-card"><form method="post" action="/web/settings/global">
  <div class="form-grid">
    <div class="form-row"><label>Proxy Base URL / Path</label><input name="proxy_base_url" value="{}" placeholder="https://maps.example.com/mymapservice or /mymapservice"/></div>
    <div class="form-row"><label>Number of Decimals</label><input name="num_decimals" type="number" value="{}"/></div>
    <div class="form-row"><label>Charset</label><input name="charset" value="{}"/></div>
    <div class="form-row"><label>Logging Profile</label><input name="logging_profile" value="{}"/></div>
  </div>
  <div class="form-row"><label style="font-weight:normal"><input type="checkbox" name="verbose" value="1" {vchk} style="width:auto"/> Verbose XML Output</label></div>
  <button type="submit" class="btn btn-primary">Save Global Settings</button>
</form></div>
<div class="gs-card"><h3>Reverse Proxy Status</h3>
  <p style="margin:0 0 8px;color:#475569">Leave <strong>Proxy Base URL</strong> blank to auto-detect from <code>X-Forwarded-Proto</code>, <code>X-Forwarded-Host</code>, and <code>X-Forwarded-Prefix</code> (or env <code>APP_CONTEXT_PATH</code> / <code>PROXY_BASE_URL</code>).</p>
  <table class="gs-table">
    <tr><th style="width:220px">Effective Path Prefix</th><td><code>{pfx_disp}</code></td></tr>
    <tr><th>Effective Base URL</th><td><code>{eff_base}</code></td></tr>
    <tr><th>WMS Endpoint</th><td><code>{eff_base}/wms</code></td></tr>
    <tr><th>Web Dashboard</th><td><code>{eff_base}/web/</code></td></tr>
  </table>
</div>"#,
        esc(g.proxy_base_url.as_deref().unwrap_or("")),
        g.num_decimals,
        esc(&g.charset),
        esc(&g.logging_profile),
        vchk = if g.verbose { "checked" } else { "" },
        eff_base = esc(&eff_base),
    );
    render_layout("Global Settings", "Global server behavior, reverse proxy base URL, precision, and logging.", "settings-global", auth, flash, &content)
}

pub fn page_gwc_layers(svc: &AppServices, gwc: &GwcManager, auth: &AuthContext, flash: Option<(&str, bool)>) -> String {
    if !auth.is_admin() {
        return render_layout("Tile Layers & Seed", "Manage integrated GWC tile caching.", "gwc-layers", auth, flash, &admin_required_box());
    }
    let mut rows = String::new();
    for l in svc.catalog.read(|d| d.layers.values().filter(|l| l.gwc_enabled).cloned().collect::<Vec<_>>()) {
        let name = l.prefixed_name();
        rows.push_str(&format!(
            r#"<tr><td><strong>{}</strong></td><td>EPSG:4326, EPSG:900913</td><td>
              <form method="post" action="/web/gwc/seed" class="inline-form">
                <input type="hidden" name="layer" value="{}"/>
                <input type="hidden" name="operation" value="seed"/>
                <select name="gridset" style="padding:2px"><option>EPSG:900913</option><option>EPSG:4326</option></select>
                <select name="format" style="padding:2px"><option>image/png</option><option>application/vnd.mapbox-vector-tile</option></select>
                <input name="zoom_stop" type="number" min="0" max="10" value="2" style="width:48px;padding:2px"/>
                <button class="btn btn-primary btn-sm">Seed</button>
              </form>
              <form method="post" action="/web/gwc/seed" class="inline-form">
                <input type="hidden" name="layer" value="{}"/><input type="hidden" name="operation" value="truncate"/>
                <button class="btn btn-danger btn-sm">Truncate</button>
              </form>
            </td></tr>"#,
            esc(&name), esc(&name), esc(&name)
        ));
    }
    let mut task_rows = String::new();
    for e in gwc.tasks.iter() {
        let t = e.value();
        task_rows.push_str(&format!(
            r#"<tr><td><code>{}</code></td><td>{}</td><td>{}</td><td>{} ({}..{})</td><td>{:?}</td><td>{} / {}</td><td>{}</td></tr>"#,
            esc(&t.id), esc(&t.layer), esc(&t.operation), esc(&t.gridset), t.zoom_start, t.zoom_stop, t.status, t.tiles_done, t.tiles_total, esc(t.message.as_deref().unwrap_or(""))
        ));
    }
    let (hits, misses, files, bytes) = gwc.cache_stats();
    let content = format!(
        r#"<div class="gs-card"><strong>Cache Stats:</strong> {hits} hits · {misses} misses · {files} cached tiles · {:.2} MB</div>
<div class="gs-card"><h3>Cached Layers</h3><table class="gs-table"><thead><tr><th>Layer</th><th>GridSets</th><th>Seed / Truncate</th></tr></thead><tbody>{rows}</tbody></table></div>
<div class="gs-card"><h3>Background Seed Tasks</h3><table class="gs-table"><thead><tr><th>ID</th><th>Layer</th><th>Op</th><th>GridSet (Zoom)</th><th>Status</th><th>Progress</th><th>Message</th></tr></thead><tbody>{task_rows}</tbody></table></div>"#,
        bytes as f64 / (1024.0 * 1024.0)
    );
    render_layout("Tile Layers", "Integrated GeoWebCache tile cache, WMTS/TMS/XYZ/MVT endpoints, and seeding.", "gwc-layers", auth, flash, &content)
}

pub fn page_gwc_gridsets(gwc: &GwcManager, auth: &AuthContext) -> String {
    let rows: String = gwc.gridsets.list().into_iter().map(|g| {
        format!("<tr><td><strong>{}</strong></td><td>{}</td><td>{}×{}</td><td>{}</td><td>{}</td></tr>", esc(&g.name), esc(&g.srs), g.tile_width, g.tile_height, g.levels, esc(&g.description))
    }).collect();
    let content = format!(r#"<div class="gs-card"><table class="gs-table"><thead><tr><th>Name</th><th>CRS</th><th>Tile Size</th><th>Zoom Levels</th><th>Description</th></tr></thead><tbody>{rows}</tbody></table></div>"#);
    render_layout("Gridsets", "Tile matrix sets available for WMTS, TMS, XYZ, and OGC API - Tiles.", "gwc-gridsets", auth, None, &content)
}

pub fn page_security_settings(svc: &AppServices, auth: &AuthContext) -> String {
    if !auth.is_admin() {
        return render_layout("Security Settings", "Authentication & encryption.", "sec-settings", auth, None, &admin_required_box());
    }
    let cfg = svc.security.config();
    let content = format!(
        r#"<div class="gs-card"><table class="gs-table">
<tr><th>Role Service</th><td>{}</td></tr>
<tr><th>Password Encoder</th><td><code>{}</code> (supports GeoServer <code>digest1:</code>, <code>argon2:</code>, <code>plain:</code>)</td></tr>
<tr><th>Catalog Access Mode</th><td><span class="badge badge-info">{}</span></td></tr>
<tr><th>HTTP Basic Auth</th><td>{}</td></tr>
<tr><th>Form + Session Auth</th><td>{}</td></tr>
<tr><th>AuthKey Query Param</th><td>{}</td></tr>
<tr><th>Remember-Me Tokens</th><td>Enabled (HMAC-SHA256)</td></tr>
<tr><th>Session TTL</th><td>{} hours</td></tr>
</table></div>"#,
        esc(&cfg.role_service_name), esc(cfg.password_scheme.as_str()),
        esc(svc.security.catalog_mode().as_str()),
        if cfg.basic_auth_enabled { "Enabled" } else { "Disabled" },
        if cfg.form_auth_enabled { "Enabled" } else { "Disabled" },
        if cfg.authkey_enabled { "Enabled" } else { "Disabled" },
        cfg.session_ttl_hours,
    );
    render_layout("Security Settings", "Authentication chain, password encoders, and session policy.", "sec-settings", auth, None, &content)
}

pub fn page_security_users(svc: &AppServices, auth: &AuthContext, flash: Option<(&str, bool)>) -> String {
    if !auth.is_admin() {
        return render_layout("Users & Groups", "Manage user accounts.", "sec-users", auth, flash, &admin_required_box());
    }
    let rows: String = svc.security.list_users().into_iter().map(|(u, roles)| {
        let st = if u.enabled { r#"<span class="badge badge-ok">enabled</span>"# } else { r#"<span class="badge badge-off">disabled</span>"# };
        let rlist: String = roles.into_iter().collect::<Vec<_>>().join(", ");
        format!(
            r#"<tr><td><strong>{}</strong></td><td>{st}</td><td>{}</td><td><form method="post" action="/web/security/users/delete" class="inline-form"><input type="hidden" name="username" value="{}"/><button class="btn btn-danger btn-sm">Delete</button></form></td></tr>"#,
            esc(&u.username), esc(&rlist), esc(&u.username)
        )
    }).collect();
    let content = format!(
        r#"<div class="gs-card"><h3>Add User</h3>
<form method="post" action="/web/security/users/create" class="form-grid">
  <div class="form-row"><label>Username</label><input name="username" required/></div>
  <div class="form-row"><label>Password</label><input name="password" type="password" required/></div>
  <div class="form-row"><label>Initial Role</label><input name="role" value="ROLE_USER"/></div>
  <div class="form-row" style="display:flex;align-items:flex-end"><button class="btn btn-primary">Create User</button></div>
</form></div>
<div class="gs-card"><table class="gs-table"><thead><tr><th>Username</th><th>Status</th><th>Roles</th><th>Actions</th></tr></thead><tbody>{rows}</tbody></table></div>"#
    );
    render_layout("Users, Groups & Roles", "Manage GeoServer users.xml accounts and role assignments.", "sec-users", auth, flash, &content)
}

pub fn page_security_roles(svc: &AppServices, auth: &AuthContext, flash: Option<(&str, bool)>) -> String {
    if !auth.is_admin() {
        return render_layout("Roles", "Manage security roles.", "sec-roles", auth, flash, &admin_required_box());
    }
    let rows: String = svc.security.list_roles().into_iter().map(|r| {
        format!(r#"<tr><td><strong>{}</strong></td><td>{}</td><td><form method="post" action="/web/security/roles/delete" class="inline-form"><input type="hidden" name="id" value="{}"/><button class="btn btn-danger btn-sm">Delete</button></form></td></tr>"#, esc(&r.id), esc(r.parent_id.as_deref().unwrap_or("—")), esc(&r.id))
    }).collect();
    let content = format!(
        r#"<div class="gs-card"><h3>Add Role</h3><form method="post" action="/web/security/roles/create" class="form-grid">
  <div class="form-row"><label>Role ID</label><input name="id" placeholder="ROLE_EDITOR" required/></div>
  <div class="form-row"><label>Parent Role (optional)</label><input name="parent_id"/></div>
  <div class="form-row" style="display:flex;align-items:flex-end"><button class="btn btn-primary">Create Role</button></div>
</form></div>
<div class="gs-card"><table class="gs-table"><thead><tr><th>Role</th><th>Parent</th><th>Actions</th></tr></thead><tbody>{rows}</tbody></table></div>"#
    );
    render_layout("Roles", "Manage roles.xml role hierarchy.", "sec-roles", auth, flash, &content)
}

pub fn page_security_rules(svc: &AppServices, auth: &AuthContext, kind: &str, flash: Option<(&str, bool)>) -> String {
    if !auth.is_admin() {
        return render_layout("Security Rules", "Access control rules.", &format!("sec-{kind}"), auth, flash, &admin_required_box());
    }
    let rules = svc.security.rules();
    let (title, desc, body) = match kind {
        "data" => {
            let rows: String = rules.layers.iter().map(|r| format!("<tr><td><code>{}</code></td><td>{}</td></tr>", esc(&r.key()), esc(&r.roles.join(", ")))).collect();
            ("Data Security", "Rules persisted to security/layers.properties (mode: HIDE/CHALLENGE/MIXED).", format!(
                r#"<div class="gs-card"><h3>Add Layer Rule</h3><form method="post" action="/web/security/data" class="form-grid">
                  <div class="form-row"><label>Workspace (* for all)</label><input name="workspace" value="*"/></div>
                  <div class="form-row"><label>Layer (* for all)</label><input name="layer" value="*"/></div>
                  <div class="form-row"><label>Mode</label><select name="op"><option value="r">Read (r)</option><option value="w">Write (w)</option></select></div>
                  <div class="form-row"><label>Roles (comma-sep)</label><input name="roles" value="ADMIN"/></div>
                  <div class="form-row" style="display:flex;align-items:flex-end"><button class="btn btn-primary">Save Rule</button></div>
                </form></div><div class="gs-card"><table class="gs-table"><thead><tr><th>Rule</th><th>Roles</th></tr></thead><tbody>{rows}</tbody></table></div>"#
            ))
        }
        "services" => {
            let rows: String = rules.services.iter().map(|r| format!("<tr><td><code>{}</code></td><td>{}</td></tr>", esc(&r.key()), esc(&r.roles.join(", ")))).collect();
            ("Service Security", "Rules persisted to security/services.properties.", format!(
                r#"<div class="gs-card"><h3>Add Service Rule</h3><form method="post" action="/web/security/services" class="form-grid">
                  <div class="form-row"><label>Service (e.g. wfs)</label><input name="service" value="wfs"/></div>
                  <div class="form-row"><label>Method (optional, e.g. Transaction)</label><input name="method"/></div>
                  <div class="form-row"><label>Roles</label><input name="roles" value="ADMIN"/></div>
                  <div class="form-row" style="display:flex;align-items:flex-end"><button class="btn btn-primary">Save Rule</button></div>
                </form></div><div class="gs-card"><table class="gs-table"><thead><tr><th>Rule</th><th>Roles</th></tr></thead><tbody>{rows}</tbody></table></div>"#
            ))
        }
        _ => {
            let rows: String = rules.rest.iter().map(|r| format!("<tr><td><code>{}</code></td><td>{}</td></tr>", esc(&r.key()), esc(&r.roles.join(", ")))).collect();
            ("REST Security", "Rules persisted to security/rest.properties.", format!(
                r#"<div class="gs-card"><table class="gs-table"><thead><tr><th>Path;Methods</th><th>Roles</th></tr></thead><tbody>{rows}</tbody></table></div>"#
            ))
        }
    };
    render_layout(title, desc, &format!("sec-{kind}"), auth, flash, &body)
}

pub fn page_demo_requests(auth: &AuthContext) -> String {
    let content = r#"<div class="gs-card">
  <div class="form-row"><label>Endpoint Preset</label>
    <select id="preset" onchange="loadPreset()">
      <option value="/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities">WMS 1.3.0 GetCapabilities</option>
      <option value="/wfs?SERVICE=WFS&VERSION=2.0.0&REQUEST=GetCapabilities">WFS 2.0.0 GetCapabilities</option>
      <option value="/wcs?SERVICE=WCS&VERSION=2.0.1&REQUEST=GetCapabilities">WCS 2.0.1 GetCapabilities</option>
      <option value="/gwc/service/wmts?SERVICE=WMTS&REQUEST=GetCapabilities">WMTS 1.0.0 GetCapabilities</option>
      <option value="/ogc/features/v1/collections">OGC API - Features Collections</option>
      <option value="/wps?SERVICE=WPS&REQUEST=Execute&IDENTIFIER=vec:Centroid&DATAINPUTS=geom=POLYGON((0%200,10%200,10%2010,0%2010,0%200))">WPS vec:Centroid</option>
    </select>
  </div>
  <div class="form-row"><label>URL</label><input id="reqUrl" value="/wms?SERVICE=WMS&VERSION=1.3.0&REQUEST=GetCapabilities"/></div>
  <button class="btn btn-primary" onclick="sendReq()">Submit Request</button>
</div>
<div class="gs-card"><h3>Response</h3><pre id="respOut" style="background:#0f172a;color:#e2e8f0;padding:12px;border-radius:4px;max-height:460px;overflow:auto;font-size:11.5px">Click Submit Request to test an endpoint.</pre></div>
<script>
function loadPreset() { document.getElementById('reqUrl').value = document.getElementById('preset').value; }
async function sendReq() {
  const url = document.getElementById('reqUrl').value;
  const out = document.getElementById('respOut');
  out.textContent = 'Loading...';
  const r = await fetch(url);
  const txt = await r.text();
  out.textContent = `HTTP ${r.status}\n\n${txt.slice(0, 12000)}`;
}
</script>"#;
    render_layout("Demo Requests", "Test live WMS, WFS, WCS, WMTS, CSW, WPS, and OGC API requests.", "demo-req", auth, None, content)
}

pub fn page_demo_srs(svc: &AppServices, auth: &AuthContext, q: &str) -> String {
    let rows: String = svc.crs.search(q).into_iter().take(150).map(|c| {
        format!(r#"<tr><td><strong>{}</strong></td><td>{}</td><td>{}</td><td><code>{}</code></td></tr>"#, esc(&c.code), esc(&c.name), if c.is_geographic { "Geographic" } else { "Projected" }, esc(&c.proj4))
    }).collect();
    let content = format!(
        r#"<div class="gs-card"><form method="get" action="/web/demos/srs" style="display:flex;gap:8px;max-width:420px"><input name="q" value="{}" placeholder="Search EPSG code or name..."/><button class="btn btn-primary">Search</button></form></div>
<div class="gs-card"><table class="gs-table"><thead><tr><th>Code</th><th>Name</th><th>Type</th><th>PROJ.4</th></tr></thead><tbody>{rows}</tbody></table></div>"#,
        esc(q)
    );
    render_layout("SRS List", "Spatial reference systems supported by the pure-Rust PROJ engine.", "demo-srs", auth, None, &content)
}

pub fn page_demo_reproject(svc: &AppServices, auth: &AuthContext, src: &str, dst: &str, x: &str, y: &str) -> String {
    let result_html = if !x.is_empty() && !y.is_empty() {
        match (x.parse::<f64>(), y.parse::<f64>()) {
            (Ok(xv), Ok(yv)) => match svc.crs.transform_point(src, dst, xv, yv) {
                Ok((ox, oy)) => format!(r#"<div class="flash-ok">Result ({}): <strong>{ox:.8}, {oy:.8}</strong></div>"#, esc(dst)),
                Err(e) => format!(r#"<div class="flash-err">Error: {}</div>"#, esc(&e.to_string())),
            },
            _ => r#"<div class="flash-err">Invalid numeric coordinates</div>"#.to_string(),
        }
    } else {
        String::new()
    };
    let content = format!(
        r#"{result_html}<div class="gs-card"><form method="get" action="/web/demos/reproject" class="form-grid">
  <div class="form-row"><label>Source CRS</label><input name="src" value="{}"/></div>
  <div class="form-row"><label>Target CRS</label><input name="dst" value="{}"/></div>
  <div class="form-row"><label>X / Longitude</label><input name="x" value="{}"/></div>
  <div class="form-row"><label>Y / Latitude</label><input name="y" value="{}"/></div>
  <div class="form-row" style="display:flex;align-items:flex-end"><button class="btn btn-primary">Transform</button></div>
</form></div>"#,
        esc(src), esc(dst), esc(x), esc(y)
    );
    render_layout("Reprojection Console", "Convert coordinates between EPSG coordinate reference systems.", "demo-reproj", auth, None, &content)
}
