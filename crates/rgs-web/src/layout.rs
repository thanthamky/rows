use crate::i18n;
use rgs_core::xml_util::xml_escape;
use rgs_security::AuthContext;

pub fn esc(s: &str) -> String {
    xml_escape(s)
}

pub const GEOSERVER_CSS: &str = r#"
:root {
  --bg-shell: #f6f9fc;
  --bg-card: #ffffff;
  --bg-header: rgba(255, 255, 255, 0.94);
  --bg-subtle: #f8fafc;
  --bg-muted: #f1f5f9;
  --bg-hover: #f0f9ff;
  --hero-grad: linear-gradient(125deg, #ffffff 0%, #f0f9ff 48%, #f5f3ff 100%);
  --hero-border: #dbeafe;
  --border: #e6ecf3;
  --border-strong: #cfd9e5;
  --text: #182230;
  --text-soft: #334155;
  --muted: #64748b;
  --sky: #0284c7; --sky-soft: #e0f2fe; --sky-fg: #075985;
  --indigo: #4f46e5; --indigo-soft: #e0e7ff; --indigo-fg: #3730a3;
  --emerald: #059669; --emerald-soft: #d1fae5; --emerald-fg: #065f46;
  --amber: #d97706; --amber-soft: #fef3c7; --amber-fg: #92400e;
  --violet: #7c3aed; --violet-soft: #ede9fe; --violet-fg: #5b21b6;
  --rose: #e11d48; --rose-soft: #ffe4e6; --rose-fg: #9f1239;
  --teal: #0d9488; --teal-soft: #ccfbf1; --teal-fg: #115e59;
  --radius: 18px;
  --radius-sm: 12px;
  --shadow: 0 4px 22px -6px rgba(15, 23, 42, 0.08), 0 2px 6px -2px rgba(15, 23, 42, 0.04);
  --shadow-hover: 0 14px 32px -10px rgba(2, 132, 199, 0.18), 0 6px 14px -6px rgba(15, 23, 42, 0.08);
  color-scheme: light;
}
[data-theme="dark"] {
  --bg-shell: #0b1220;
  --bg-card: #131c2e;
  --bg-header: rgba(19, 28, 46, 0.92);
  --bg-subtle: #182338;
  --bg-muted: #1e2c44;
  --bg-hover: #1b2d47;
  --hero-grad: linear-gradient(125deg, #131c2e 0%, #162642 52%, #201c3f 100%);
  --hero-border: #263a5c;
  --border: #223047;
  --border-strong: #314461;
  --text: #e8eef7;
  --text-soft: #cbd5e1;
  --muted: #94a3b8;
  --sky: #38bdf8; --sky-soft: rgba(14, 165, 233, 0.18); --sky-fg: #7dd3fc;
  --indigo: #818cf8; --indigo-soft: rgba(99, 102, 241, 0.2); --indigo-fg: #a5b4fc;
  --emerald: #34d399; --emerald-soft: rgba(16, 185, 129, 0.18); --emerald-fg: #6ee7b7;
  --amber: #fbbf24; --amber-soft: rgba(245, 158, 11, 0.18); --amber-fg: #fde68a;
  --violet: #a78bfa; --violet-soft: rgba(139, 92, 246, 0.2); --violet-fg: #c4b5fd;
  --rose: #fb7185; --rose-soft: rgba(244, 63, 94, 0.18); --rose-fg: #fda4af;
  --teal: #2dd4bf; --teal-soft: rgba(20, 184, 166, 0.18); --teal-fg: #5eead4;
  --shadow: 0 6px 24px -6px rgba(0, 0, 0, 0.45), 0 2px 6px -2px rgba(0, 0, 0, 0.3);
  --shadow-hover: 0 14px 30px -8px rgba(0, 0, 0, 0.55), 0 4px 12px -4px rgba(0, 0, 0, 0.35);
  color-scheme: dark;
}
* { box-sizing: border-box; }
body {
  margin: 0;
  font-family: "Inter", -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif;
  font-size: 13.5px;
  color: var(--text);
  background: var(--bg-shell);
  -webkit-font-smoothing: antialiased;
}
a { color: var(--sky); text-decoration: none; }
a:hover { text-decoration: underline; }

/* ---- Top Bar ---- */
.gs-header {
  background: var(--bg-header);
  backdrop-filter: blur(10px);
  color: var(--text);
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 22px;
  height: 64px;
  border-bottom: 1px solid var(--border);
  box-shadow: 0 1px 10px rgba(15, 23, 42, 0.04);
  position: sticky;
  top: 0;
  z-index: 100;
}
.gs-brand { display: flex; align-items: center; gap: 11px; color: var(--text); font-weight: 800; font-size: 18px; letter-spacing: -0.4px; }
.gs-brand:hover { text-decoration: none; }
.gs-brand-icon {
  width: 38px; height: 38px; border-radius: 10px;
  display: inline-flex; align-items: center; justify-content: center;
  overflow: hidden; flex-shrink: 0;
  box-shadow: 0 6px 14px -4px rgba(14, 165, 233, 0.42);
}
.gs-brand-icon img { width: 100%; height: 100%; object-fit: cover; display: block; }
.gs-brand small {
  font-weight: 600; font-size: 11px; color: var(--indigo);
  background: var(--indigo-soft); padding: 3px 9px; border-radius: 999px;
}
.gs-top-tabs {
  display: inline-flex; align-items: center; gap: 4px;
  background: var(--bg-muted); padding: 4px; border-radius: 999px;
  border: 1px solid var(--border); margin-left: 18px;
}
.gs-top-tab {
  display: inline-flex; align-items: center; gap: 6px;
  padding: 5px 14px; border-radius: 999px;
  font-size: 12.5px; font-weight: 600; color: var(--text-soft);
  text-decoration: none; transition: all 0.16s ease; white-space: nowrap;
}
.gs-top-tab:hover { color: var(--sky); text-decoration: none; }
.gs-top-tab.active {
  background: var(--bg-card); color: var(--sky-fg);
  box-shadow: 0 2px 8px -2px rgba(15, 23, 42, 0.12);
}
[data-theme="dark"] .gs-top-tab.active {
  background: var(--sky-soft); color: var(--sky-fg);
}
.gs-header-left { display: flex; align-items: center; gap: 4px; min-width: 0; }
.gs-header-right { display: flex; align-items: center; gap: 10px; font-size: 12.5px; }
.gs-role-chip {
  font-size: 10px; font-weight: 700; letter-spacing: 0.3px; text-transform: uppercase;
  padding: 2px 7px; border-radius: 999px;
  background: var(--bg-card); color: var(--sky-fg); border: 1px solid var(--border);
}
.gs-sidebar-role {
  display: flex; align-items: center; gap: 8px;
  margin: 0 4px 12px; padding: 8px 11px; border-radius: 12px;
  background: var(--bg-subtle); border: 1px solid var(--border);
  font-size: 11.5px; font-weight: 700; color: var(--text-soft);
}
.gs-sidebar-role-dot {
  width: 8px; height: 8px; border-radius: 50%; flex-shrink: 0;
  background: var(--role-color, var(--sky));
  box-shadow: 0 0 0 3px var(--role-glow, var(--sky-soft));
}
.gs-live-pill {
  display: inline-flex; align-items: center; gap: 7px;
  background: var(--emerald-soft); color: var(--emerald-fg);
  padding: 5px 12px; border-radius: 999px; font-weight: 600; font-size: 12px;
}
.gs-live-dot {
  width: 8px; height: 8px; border-radius: 50%; background: var(--emerald);
  box-shadow: 0 0 0 3px rgba(5, 150, 105, 0.2);
}
.gs-user-badge {
  background: var(--sky-soft); color: var(--sky-fg);
  padding: 6px 12px; border-radius: 999px; font-size: 12px; font-weight: 500;
  display: flex; align-items: center; gap: 7px;
}
.gs-theme-btn {
  display: inline-flex; align-items: center; gap: 6px;
  background: var(--bg-muted) !important; color: var(--text-soft) !important;
  border: 1px solid var(--border-strong) !important; box-shadow: none !important;
  padding: 5px 12px !important; border-radius: 999px; font-size: 12px; font-weight: 600; cursor: pointer;
  transition: all 0.15s ease;
}
.gs-theme-btn:hover { background: var(--bg-hover) !important; color: var(--sky) !important; }
.gs-lang-select {
  background: var(--bg-muted); color: var(--text-soft);
  border: 1px solid var(--border-strong); border-radius: 999px;
  padding: 5px 10px; font-size: 12px; font-weight: 600; cursor: pointer; outline: none;
  transition: all 0.15s ease;
}
.gs-lang-select:hover, .gs-lang-select:focus { border-color: var(--sky); color: var(--sky); }
.gs-header-right input {
  padding: 6px 11px; border: 1px solid var(--border-strong); border-radius: 999px;
  width: 118px; font-size: 12px; background: var(--bg-card); color: var(--text); outline: none;
}
.gs-header-right input:focus { border-color: var(--sky); box-shadow: 0 0 0 3px rgba(2, 132, 199, 0.12); }
.gs-header-right button {
  background: linear-gradient(135deg, #0284c7 0%, #4f46e5 100%);
  color: #fff; border: none; padding: 6px 15px; border-radius: 999px;
  cursor: pointer; font-weight: 600; font-size: 12px;
  box-shadow: 0 4px 10px -2px rgba(79, 70, 229, 0.35);
}
.gs-header-right button:hover { opacity: 0.92; }

/* ---- Layout Shell & Sidebar ---- */
.gs-shell { display: flex; min-height: calc(100vh - 64px); }
.gs-sidebar {
  width: 244px;
  flex-shrink: 0;
  background: var(--bg-card);
  border-right: 1px solid var(--border);
  padding: 16px 12px;
}
.gs-nav-group { margin-bottom: 14px; }
.gs-nav-group + .gs-nav-group {
  padding-top: 10px;
  border-top: 1px solid var(--border);
}
.gs-nav-title {
  padding: 4px 12px 6px;
  font-size: 10.5px;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.7px;
  color: var(--muted);
}
.gs-nav-link {
  position: relative;
  display: flex; align-items: center; gap: 10px;
  padding: 8px 12px;
  margin-bottom: 2px;
  border-radius: 12px;
  color: var(--text-soft);
  font-size: 13px;
  font-weight: 500;
  transition: background 0.15s ease, color 0.15s ease, transform 0.15s ease;
}
.gs-nav-ico {
  width: 26px; height: 26px; border-radius: 8px; flex-shrink: 0;
  display: inline-flex; align-items: center; justify-content: center;
  background: var(--ico-bg, var(--bg-muted));
  color: var(--ico-fg, var(--text-soft));
  transition: transform 0.15s ease, background 0.15s ease;
}
[data-theme="dark"] .gs-nav-ico { background: rgba(148, 163, 184, 0.14); }
.gs-nav-ico svg { width: 14px; height: 14px; display: block; }
.gs-nav-link:hover .gs-nav-ico { transform: scale(1.06); }
.gs-nav-link:hover { background: var(--bg-muted); text-decoration: none; color: var(--text); transform: translateX(2px); }
.gs-nav-link.active {
  background: linear-gradient(90deg, var(--sky-soft) 0%, var(--indigo-soft) 100%);
  color: var(--sky-fg);
  font-weight: 700;
  box-shadow: 0 2px 8px -4px rgba(2, 132, 199, 0.35);
}
.gs-nav-link.active::before {
  content: ""; position: absolute; left: 2px; top: 50%; transform: translateY(-50%);
  width: 3px; height: 18px; border-radius: 99px; background: var(--sky);
}
.gs-main { flex: 1; padding: 24px 28px; min-width: 0; max-width: 1520px; }
.gs-page-head { margin-bottom: 20px; }
.gs-page-title { margin: 0 0 4px 0; font-size: 24px; font-weight: 800; letter-spacing: -0.5px; color: var(--text); }
.gs-page-desc { margin: 0; color: var(--muted); font-size: 13.5px; }

/* ---- Top Navigation Bar: Back Button + Breadcrumb ---- */
.gs-nav-bar {
  display: flex; flex-wrap: wrap; align-items: center; gap: 12px;
  margin-bottom: 14px; padding: 8px 14px;
  background: var(--bg-card); border: 1px solid var(--border); border-radius: 14px;
  box-shadow: 0 2px 10px -4px rgba(15, 23, 42, 0.06);
}
.gs-back-btn {
  display: inline-flex; align-items: center; gap: 6px;
  padding: 5px 12px; border-radius: 8px;
  background: var(--bg-muted); border: 1px solid var(--border-strong);
  color: var(--text-soft); font-size: 12px; font-weight: 600;
  text-decoration: none; white-space: nowrap; transition: all 0.15s ease;
}
.gs-back-btn:hover {
  background: var(--sky-soft); border-color: var(--sky); color: var(--sky-fg);
  text-decoration: none; transform: translateX(-1px);
}
.gs-back-btn svg { width: 14px; height: 14px; flex-shrink: 0; }
.gs-nav-divider { width: 1px; height: 18px; background: var(--border-strong); }
.gs-breadcrumbs {
  display: flex; flex-wrap: wrap; align-items: center; gap: 6px;
  font-size: 12.5px; color: var(--muted); min-width: 0;
}
.gs-breadcrumbs a {
  color: var(--text-soft); font-weight: 500; text-decoration: none;
  padding: 2px 6px; border-radius: 6px; transition: background 0.12s ease, color 0.12s ease;
}
.gs-breadcrumbs a:hover { background: var(--bg-muted); color: var(--sky); text-decoration: none; }
.gs-crumb-sep { color: var(--muted); opacity: 0.65; user-select: none; font-size: 11px; }
.gs-crumb-current { color: var(--text); font-weight: 700; padding: 2px 4px; }

/* ---- SmartArt Elevated Rounded Cards ---- */
.gs-card {
  background: var(--bg-card);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 20px 22px;
  margin-bottom: 18px;
  box-shadow: var(--shadow);
}
.gs-card h2, .gs-card h3 {
  margin: 0 0 14px 0; color: var(--text); font-size: 15.5px; font-weight: 700;
  display: flex; align-items: center; justify-content: space-between; gap: 8px;
}
.gs-hero {
  position: relative; overflow: hidden;
  background: var(--hero-grad);
  border: 1px solid var(--hero-border);
  border-radius: 22px;
  padding: 26px 28px;
  margin-bottom: 20px;
  box-shadow: var(--shadow);
  display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 18px;
}
.gs-hero::before {
  content: ""; position: absolute; inset: 0; pointer-events: none;
  background-image: url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='360' height='180' viewBox='0 0 360 180' fill='none'%3E%3Cpath d='M-20 140C40 100 100 165 180 120C260 75 300 130 390 85' stroke='%230284c7' stroke-opacity='0.12' stroke-width='1.5'/%3E%3Cpath d='M-20 105C60 55 120 130 200 75C280 20 320 95 390 45' stroke='%234f46e5' stroke-opacity='0.10' stroke-width='1.5'/%3E%3Cpath d='M-20 65C50 20 130 85 215 35C295 -10 330 50 390 15' stroke='%230d9488' stroke-opacity='0.09' stroke-width='1.2'/%3E%3Ccircle cx='305' cy='46' r='26' stroke='%230284c7' stroke-opacity='0.10' stroke-width='1.2' stroke-dasharray='4 4'/%3E%3Ccircle cx='305' cy='46' r='44' stroke='%234f46e5' stroke-opacity='0.08' stroke-width='1'/%3E%3C/svg%3E");
  background-repeat: no-repeat; background-position: right center; background-size: 460px auto;
}
.gs-hero > * { position: relative; z-index: 1; }
.gs-hero-eyebrow {
  display: inline-flex; align-items: center; gap: 6px;
  padding: 4px 11px; margin-bottom: 10px; border-radius: 999px;
  background: var(--sky-soft); color: var(--sky-fg);
  font-size: 11px; font-weight: 700; letter-spacing: 0.35px; text-transform: uppercase;
}
.gs-hero-title { font-size: 24px; font-weight: 800; letter-spacing: -0.5px; margin: 0 0 6px; }
.gs-hero-sub { margin: 0; color: var(--muted); font-size: 13.5px; max-width: 720px; line-height: 1.5; }
.gs-hero-actions { display: flex; flex-wrap: wrap; gap: 9px; }

/* ---- ArcGIS Online-Inspired Rounded Gallery Cards ---- */
.gallery-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(248px, 1fr));
  gap: 18px;
}
.gallery-card {
  background: var(--bg-card);
  border: 1px solid var(--border);
  border-radius: 18px;
  overflow: hidden;
  display: flex; flex-direction: column;
  box-shadow: var(--shadow);
  color: inherit; text-decoration: none;
  transition: transform 0.18s ease, box-shadow 0.18s ease, border-color 0.18s ease;
}
.gallery-card:hover {
  transform: translateY(-4px);
  box-shadow: var(--shadow-hover);
  border-color: var(--sky);
  text-decoration: none;
}
.gallery-thumb {
  position: relative;
  aspect-ratio: 16 / 10;
  background: #ffffff;
  border-bottom: 1px solid var(--border);
  overflow: hidden;
  display: flex; align-items: center; justify-content: center;
}
.gallery-thumb img {
  width: 100%; height: 100%; object-fit: cover; display: block;
  transition: transform 0.28s ease;
}
.gallery-card:hover .gallery-thumb img { transform: scale(1.04); }
.gallery-thumb-badges {
  position: absolute; top: 10px; left: 10px; right: 10px;
  display: flex; align-items: center; justify-content: space-between; gap: 6px;
  pointer-events: none;
}
.gallery-type-pill {
  padding: 3px 9px; border-radius: 999px; font-size: 10px; font-weight: 800;
  letter-spacing: 0.4px; text-transform: uppercase;
  backdrop-filter: blur(8px);
  box-shadow: 0 2px 8px rgba(15, 23, 42, 0.12);
}
.gallery-ws-pill {
  padding: 3px 8px; border-radius: 999px; font-size: 10px; font-weight: 700;
  background: rgba(255, 255, 255, 0.9); color: #182230;
  border: 1px solid rgba(203, 213, 225, 0.8);
  backdrop-filter: blur(8px);
}
.gallery-body {
  padding: 13px 16px 10px;
  display: flex; flex-direction: column; gap: 4px; flex: 1;
}
.gallery-title {
  font-size: 14px; font-weight: 700; color: var(--text);
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}
.gallery-sub {
  font-size: 11.5px; color: var(--muted);
  white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}
.gallery-foot {
  display: flex; align-items: center; justify-content: space-between;
  padding: 9px 16px 12px;
  border-top: 1px solid var(--border);
  font-size: 12px; font-weight: 700; color: var(--sky);
  background: var(--bg-subtle);
}
.gallery-foot .srs-tag {
  font-size: 10.5px; font-weight: 600; color: var(--muted);
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
}

/* ---- Version & Ownership Portal Grid ---- */
.about-grid {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 12px;
}
.about-item {
  padding: 12px 15px; border-radius: 14px;
  background: var(--bg-subtle); border: 1px solid var(--border);
  display: flex; flex-direction: column; gap: 4px; min-width: 0;
}
.about-item-wide { grid-column: span 2; }
.about-item-lbl {
  font-size: 10.5px; font-weight: 700; text-transform: uppercase;
  letter-spacing: 0.45px; color: var(--muted);
}
.about-item-val {
  font-size: 13px; font-weight: 600; color: var(--text);
  overflow-wrap: anywhere;
}

/* ---- KPI Grid ---- */
.gs-stats {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 16px;
  margin-bottom: 20px;
}
.gs-stat {
  background: var(--bg-card);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 18px 20px;
  box-shadow: var(--shadow);
  transition: transform 0.18s ease, box-shadow 0.18s ease;
  display: flex; align-items: flex-start; gap: 14px;
  position: relative; overflow: hidden;
}
.gs-stat:hover { transform: translateY(-3px); box-shadow: var(--shadow-hover); }
.gs-stat::after {
  content: ""; position: absolute; left: 0; right: 0; bottom: 0; height: 3px;
  background: var(--accent, var(--sky)); opacity: 0.75;
}
.gs-stat-ico {
  width: 46px; height: 46px; border-radius: 14px; flex-shrink: 0;
  display: flex; align-items: center; justify-content: center;
  background: var(--accent-soft, var(--sky-soft)); color: var(--accent, var(--sky));
}
.gs-stat-val { font-size: 26px; font-weight: 800; letter-spacing: -0.5px; color: var(--text); line-height: 1.1; }
.gs-stat-lbl { font-size: 11.5px; font-weight: 600; color: var(--muted); margin-top: 3px; }
.gs-stat-sub { font-size: 11px; color: var(--muted); margin-top: 6px; }

/* ---- Dashboard 2-Column SmartArt Grid ---- */
.dash-grid-2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 18px; margin-bottom: 18px; }
.dash-grid-2 .gs-card { margin-bottom: 0; }
.donut-wrap { display: flex; align-items: center; gap: 22px; flex-wrap: wrap; }
.legend-list { flex: 1; min-width: 170px; display: flex; flex-direction: column; gap: 9px; }
.legend-row { display: flex; align-items: center; justify-content: space-between; font-size: 12.5px; }
.legend-label { display: flex; align-items: center; gap: 8px; font-weight: 600; color: var(--text-soft); }
.legend-swatch { width: 11px; height: 11px; border-radius: 4px; display: inline-block; }

.store-chips { display: grid; grid-template-columns: repeat(auto-fill, minmax(128px, 1fr)); gap: 10px; margin-top: 16px; }
.store-chip {
  background: var(--chip-bg, var(--bg-subtle)); border: 1px solid var(--border);
  border-top: 3px solid var(--chip-fg, var(--sky)); border-radius: 12px;
  padding: 10px 12px; display: flex; flex-direction: column; gap: 4px;
}
.store-chip strong { font-size: 12px; color: var(--chip-fg, var(--text)); }
.store-chip span { font-size: 11px; color: var(--muted); }

/* ---- Horizontal API Metric Bars ---- */
.bar-list { display: flex; flex-direction: column; gap: 10px; }
.bar-row { display: grid; grid-template-columns: 88px 1fr 56px; gap: 10px; align-items: center; font-size: 12px; }
.bar-name { font-weight: 700; color: var(--text-soft); }
.bar-track { height: 11px; background: var(--bg-muted); border-radius: 999px; overflow: hidden; }
.bar-fill { height: 100%; border-radius: 999px; transition: width 0.35s ease; }
.bar-val { text-align: right; font-weight: 700; color: var(--text); font-variant-numeric: tabular-nums; }

.status-pills { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 14px; }
.pill-metric {
  padding: 5px 11px; border-radius: 999px; font-size: 11.5px; font-weight: 700;
  display: inline-flex; align-items: center; gap: 6px;
}
.cap-grid {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 12px;
}
.cap-pill {
  display: flex; flex-direction: column; gap: 3px;
  padding: 13px 15px; border-radius: 14px;
  background: var(--pill-bg, var(--bg-subtle));
  border: 1px solid var(--border);
  color: var(--pill-fg, var(--text));
  transition: transform 0.15s ease, box-shadow 0.15s ease, border-color 0.15s ease;
}
.cap-pill:hover {
  transform: translateY(-2px); box-shadow: var(--shadow-hover);
  border-color: var(--pill-fg, var(--sky)); text-decoration: none;
}
.cap-pill strong { font-size: 12.5px; font-weight: 700; color: var(--pill-fg, var(--text)); }
.cap-pill span { font-size: 11px; color: var(--muted); }
[data-theme="dark"] .cap-pill {
  background: var(--bg-subtle);
  border-color: var(--border-strong);
  border-left: 3px solid var(--pill-fg, var(--sky));
}
[data-theme="dark"] .cap-pill strong { color: var(--pill-fg, var(--sky)); }

/* ---- SmartArt Timeline (Changes History) ---- */
.timeline { display: flex; flex-direction: column; gap: 12px; max-height: 360px; overflow: auto; padding-right: 4px; }
.tl-item {
  display: flex; gap: 12px; align-items: flex-start;
  padding: 11px 13px; border-radius: 12px; background: var(--bg-subtle); border: 1px solid var(--border);
}
.tl-dot {
  width: 32px; height: 32px; border-radius: 10px; flex-shrink: 0;
  display: flex; align-items: center; justify-content: center; font-weight: 800; font-size: 12px;
}
.tl-body { flex: 1; min-width: 0; }
.tl-head { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; font-size: 12.5px; }
.tl-meta { font-size: 11px; color: var(--muted); margin-top: 3px; }

/* ---- Progress Meter ---- */
.meter-row { margin-bottom: 12px; }
.meter-head { display: flex; justify-content: space-between; font-size: 12px; font-weight: 600; margin-bottom: 5px; }
.meter-track { height: 10px; background: var(--bg-muted); border-radius: 999px; overflow: hidden; }
.meter-fill { height: 100%; border-radius: 999px; }

/* ---- Filter Bar & Pagination ---- */
.filter-bar {
  display: flex; flex-wrap: wrap; gap: 10px; align-items: flex-end;
  padding: 14px 16px; margin-bottom: 16px;
  background: var(--bg-subtle); border: 1px solid var(--border); border-radius: 14px;
}
.filter-field { display: flex; flex-direction: column; gap: 4px; min-width: 130px; }
.filter-field.grow { flex: 1; min-width: 180px; }
.filter-field label { font-size: 11px; font-weight: 700; color: var(--muted); text-transform: uppercase; letter-spacing: 0.4px; }
.filter-field input, .filter-field select {
  padding: 7px 10px; border: 1px solid var(--border-strong); border-radius: 9px;
  font-size: 12.5px; background: var(--bg-card); color: var(--text); outline: none;
}
.filter-field input:focus, .filter-field select:focus {
  border-color: var(--sky); box-shadow: 0 0 0 3px rgba(2, 132, 199, 0.14);
}
.pagination-bar {
  display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 10px;
  margin-top: 14px; padding-top: 12px; border-top: 1px solid var(--border); font-size: 12px; color: var(--muted);
}
.page-links { display: flex; flex-wrap: wrap; gap: 5px; align-items: center; }
.page-btn {
  display: inline-flex; align-items: center; justify-content: center;
  min-width: 32px; height: 30px; padding: 0 9px; border-radius: 8px;
  border: 1px solid var(--border-strong); background: var(--bg-card); color: var(--text-soft);
  font-size: 12px; font-weight: 600; text-decoration: none;
}
.page-btn:hover { background: var(--bg-hover); color: var(--sky); text-decoration: none; }
.page-btn.active { background: var(--sky); border-color: var(--sky); color: #fff; }
.page-btn.disabled { opacity: 0.45; pointer-events: none; }

/* ---- Legend thumbnail & Style file upload ---- */
.legend-swatch-box {
  display: inline-flex; align-items: center; justify-content: center;
  background: #ffffff; border: 1px solid var(--border-strong); border-radius: 8px;
  padding: 4px 8px; min-width: 44px; min-height: 28px; max-width: 140px; overflow: hidden;
}
.legend-swatch-box img { display: block; max-height: 36px; max-width: 124px; }
.style-upload-box {
  display: flex; flex-wrap: wrap; align-items: center; gap: 12px;
  padding: 12px 14px; margin-bottom: 12px;
  background: var(--bg-subtle); border: 1px dashed var(--border-strong); border-radius: 12px;
}
.style-upload-status { font-size: 12px; font-weight: 600; color: var(--emerald-fg); }
.style-upload-status.err { color: var(--rose-fg); }

/* ---- Quick Publish ---- */
.dropzone {
  position: relative; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 8px;
  padding: 28px 20px; text-align: center; cursor: pointer;
  background: var(--bg-subtle); border: 2px dashed var(--border-strong); border-radius: 16px;
  transition: border-color 0.15s ease, background 0.15s ease;
}
.dropzone:hover, .dropzone.dragover { border-color: var(--sky); background: var(--bg-hover); }
.dropzone-title { font-size: 15px; font-weight: 700; color: var(--text); }
.dropzone-sub { font-size: 12px; color: var(--muted); max-width: 720px; line-height: 1.5; }
.dropzone-input {
  position: absolute; inset: 0; width: 100%; height: 100%; opacity: 0; cursor: pointer;
}
.qp-detected { margin-top: 12px; display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
.file-list { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 10px; }
.file-chip {
  display: inline-flex; align-items: center; gap: 6px; padding: 5px 10px; border-radius: 8px;
  background: var(--bg-muted); border: 1px solid var(--border); font-size: 12px; color: var(--text);
}
.file-chip span { color: var(--muted); font-size: 11px; }
.warn-banner {
  margin-top: 10px; padding: 9px 13px; border-radius: 10px; font-size: 12px; font-weight: 600;
  background: var(--amber-soft); color: var(--amber-fg); border: 1px solid var(--amber);
}
.qp-checks { display: flex; flex-wrap: wrap; align-items: center; gap: 16px; margin: 14px 0; }
.qp-check { display: inline-flex; align-items: center; gap: 6px; font-size: 12.5px; font-weight: 600; color: var(--text-soft); cursor: pointer; }
.qp-check input { width: auto; }
details.quick-style {
  margin-top: 8px; padding: 12px 14px; border-radius: 12px;
  background: var(--bg-subtle); border: 1px solid var(--border);
}
details.quick-style summary { cursor: pointer; font-weight: 700; font-size: 12.5px; color: var(--text-soft); }
.progress-wrap {
  position: relative; height: 28px; margin-top: 14px; border-radius: 999px; overflow: hidden;
  background: var(--bg-muted); border: 1px solid var(--border); display: flex; align-items: center;
}
.progress-bar {
  height: 100%; width: 0%; background: linear-gradient(90deg, #0ea5e9, #6366f1); transition: width 0.2s ease;
}
.progress-text {
  position: absolute; left: 0; right: 0; text-align: center; font-size: 11.5px; font-weight: 700; color: var(--text);
}
.publish-result { border-color: var(--emerald); }
.publish-layer-card {
  padding: 14px 16px; margin-top: 12px; border-radius: 14px;
  background: var(--bg-subtle); border: 1px solid var(--border);
}
.mini-map {
  width: 100%; height: 260px; margin-bottom: 12px; border-radius: 12px; overflow: hidden;
  background: #ffffff; border: 1px solid var(--border-strong);
}
.mini-map .ol-viewport { background: #ffffff !important; }
.endpoint-list { display: flex; flex-direction: column; gap: 6px; }
.endpoint-row {
  display: grid; grid-template-columns: 52px 1fr auto; gap: 8px; align-items: center;
  padding: 5px 8px; border-radius: 8px; background: var(--bg-card); border: 1px solid var(--border);
}
.endpoint-row code { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 11.5px; }

/* ---- Tables / Badges / Buttons / Forms ---- */
table.gs-table { width: 100%; border-collapse: collapse; font-size: 12.5px; }
table.gs-table th { background: var(--bg-subtle); text-align: left; padding: 10px 12px; border-bottom: 2px solid var(--border); color: var(--muted); font-weight: 700; font-size: 11.5px; text-transform: uppercase; letter-spacing: 0.4px; }
table.gs-table td { padding: 9px 12px; border-bottom: 1px solid var(--border); vertical-align: middle; color: var(--text); }
table.gs-table tr:hover td { background: var(--bg-hover); }
.badge { display: inline-block; padding: 3px 9px; border-radius: 999px; font-size: 11px; font-weight: 700; }
.badge-ok { background: var(--emerald-soft); color: var(--emerald-fg); }
.badge-off { background: var(--rose-soft); color: var(--rose-fg); }
.badge-vec { background: var(--sky-soft); color: var(--sky-fg); }
.badge-ras { background: var(--amber-soft); color: var(--amber-fg); }
.badge-info { background: var(--indigo-soft); color: var(--indigo-fg); }
.badge-violet { background: var(--violet-soft); color: var(--violet-fg); }
.btn {
  display: inline-flex; align-items: center; gap: 6px;
  padding: 7px 14px; border-radius: 10px; font-size: 12.5px; font-weight: 600;
  border: 1px solid var(--border-strong); background: var(--bg-card); color: var(--text); cursor: pointer;
  box-shadow: 0 1px 2px rgba(15,23,42,0.04); transition: all 0.15s ease;
}
.btn:hover { background: var(--bg-muted); transform: translateY(-1px); text-decoration: none; }
.btn-primary {
  background: linear-gradient(135deg, #0284c7 0%, #4f46e5 100%);
  color: #fff; border: none; box-shadow: 0 4px 12px -3px rgba(2, 132, 199, 0.45);
}
.btn-primary:hover { opacity: 0.94; color: #fff; }
.btn-soft { background: var(--sky-soft); color: var(--sky-fg); border-color: transparent; }
.btn-soft:hover { opacity: 0.9; }
.btn-danger { background: var(--rose-soft); color: var(--rose-fg); border-color: transparent; }
.btn-danger:hover { background: var(--rose); color: #fff; }
.btn-sm { padding: 4px 10px; font-size: 11.5px; border-radius: 8px; }
.form-grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: 14px; }
.form-row { margin-bottom: 12px; }
.form-row label { display: block; font-weight: 600; font-size: 12px; margin-bottom: 5px; color: var(--text-soft); }
.form-row input, .form-row select, .form-row textarea {
  width: 100%; padding: 8px 11px; border: 1px solid var(--border-strong); border-radius: 10px;
  font-size: 13px; font-family: inherit; background: var(--bg-card); color: var(--text); outline: none;
}
.form-row input:focus, .form-row select:focus, .form-row textarea:focus {
  border-color: var(--sky); box-shadow: 0 0 0 3px rgba(2, 132, 199, 0.14);
}
.form-row textarea.code { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12px; min-height: 280px; }
.flash-ok { background: var(--emerald-soft); border: 1px solid var(--emerald); color: var(--emerald-fg); padding: 11px 16px; border-radius: 12px; margin-bottom: 16px; font-weight: 600; }
.flash-err { background: var(--rose-soft); border: 1px solid var(--rose); color: var(--rose-fg); padding: 11px 16px; border-radius: 12px; margin-bottom: 16px; font-weight: 600; }
.gs-footer { padding: 14px 28px; font-size: 12px; color: var(--muted); border-top: 1px solid var(--border); background: var(--bg-card); }
.inline-form { display: inline; }
code { background: var(--bg-muted); color: var(--text); padding: 2px 6px; border-radius: 5px; font-size: 12px; }

/* ---- OpenLayers 10 Map Preview (White Canvas!) ---- */
.map-box { display: grid; grid-template-columns: 1fr 300px; gap: 16px; }
.map-viewport {
  position: relative;
  background: #ffffff;
  border: 1px solid var(--border-strong);
  border-radius: 14px;
  overflow: hidden;
  height: 580px;
  box-shadow: var(--shadow);
}
.map-viewport .ol-viewport { background: #ffffff !important; }
.ol-control button {
  background-color: rgba(2, 132, 199, 0.94) !important;
  color: #fff !important;
  border-radius: 8px !important;
  font-weight: 700 !important;
  cursor: pointer;
}
.ol-control button:hover, .ol-control button:focus { background-color: #0369a1 !important; }
.ol-mouse-position {
  top: 10px; right: 48px;
  background: rgba(255, 255, 255, 0.94);
  border: 1px solid #e2e8f0;
  border-radius: 999px;
  padding: 4px 11px;
  font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
  font-size: 11px;
  color: #182230;
  box-shadow: 0 2px 6px rgba(15,23,42,0.08);
}
.ol-scale-line {
  background: rgba(255, 255, 255, 0.92) !important;
  border: 1px solid var(--border);
  border-radius: 8px !important;
  padding: 3px 6px !important;
  bottom: 10px !important; left: 10px !important;
}
.ol-scale-line-inner { border-color: var(--sky) !important; color: #0369a1 !important; font-weight: 700 !important; }
.ol-popup {
  position: relative;
  background: var(--bg-card);
  color: var(--text);
  border: 1px solid var(--border-strong);
  border-radius: 14px;
  box-shadow: 0 14px 32px rgba(15, 23, 42, 0.24);
  min-width: 270px;
  max-width: 360px;
  overflow: visible;
  font-size: 12px;
  margin-bottom: 0;
}
.ol-popup::before, .ol-popup::after {
  content: "";
  position: absolute;
  left: 50%;
  width: 0;
  height: 0;
  pointer-events: none;
}
.ol-popup::before {
  bottom: -11px;
  margin-left: -11px;
  border-left: 11px solid transparent;
  border-right: 11px solid transparent;
  border-top: 11px solid var(--border-strong);
}
.ol-popup::after {
  bottom: -9.5px;
  margin-left: -10px;
  border-left: 10px solid transparent;
  border-right: 10px solid transparent;
  border-top: 10px solid var(--bg-card);
}
.ol-click-pin {
  width: 12px;
  height: 12px;
  border-radius: 50%;
  background: #0284c7;
  border: 2.5px solid #ffffff;
  box-shadow: 0 0 0 2px rgba(2, 132, 199, 0.45), 0 2px 6px rgba(15, 23, 42, 0.35);
  pointer-events: none;
}
.ol-popup-header {
  display: flex; align-items: center; justify-content: space-between; gap: 12px;
  padding: 12px 14px 10px 16px;
  background: var(--bg-subtle);
  border-bottom: 1px solid var(--border);
  border-radius: 13px 13px 0 0;
}
.ol-popup-title {
  font-size: 12.5px; font-weight: 700; color: var(--text); letter-spacing: -0.1px;
}
.ol-popup-closer {
  display: inline-flex; align-items: center; justify-content: center;
  width: 28px; height: 28px; padding: 0; margin: 0; flex-shrink: 0;
  border-radius: 8px; border: 1px solid var(--border-strong);
  background: var(--bg-card); color: var(--text-soft);
  font-size: 18px; font-weight: 600; line-height: 1; cursor: pointer;
  transition: background 0.15s ease, color 0.15s ease, border-color 0.15s ease;
}
.ol-popup-closer:hover {
  background: var(--rose-soft); border-color: var(--rose); color: var(--rose-fg);
}
.ol-popup-body {
  padding: 12px 16px 14px;
  max-height: 230px;
  overflow: auto;
  border-radius: 0 0 13px 13px;
}
.ol-progress {
  position: absolute; top: 0; left: 0; height: 3px; width: 0%;
  background: linear-gradient(90deg, #0ea5e9, #6366f1, #10b981);
  transition: width 0.2s ease, opacity 0.25s ease;
  z-index: 20; opacity: 0;
}
.map-toolbar {
  display: flex; flex-wrap: wrap; gap: 9px; align-items: center;
  margin-bottom: 12px; padding: 10px 14px;
  background: var(--bg-subtle); border: 1px solid var(--border); border-radius: 12px;
}
.map-toolbar label { font-size: 12px; color: var(--muted); font-weight: 600; display: inline-flex; align-items: center; gap: 5px; }
.map-toolbar select, .map-toolbar input[type="text"] {
  padding: 4px 8px; border: 1px solid var(--border-strong); border-radius: 8px; font-size: 12px; background: var(--bg-card); color: var(--text);
}
.map-status-bar {
  display: flex; justify-content: space-between; align-items: center;
  margin-top: 10px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 11px; color: var(--muted);
}

.quick-layers { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 12px; }
.quick-layer-pill {
  padding: 6px 12px; border-radius: 999px; font-size: 12px; font-weight: 600;
  background: var(--bg-subtle); border: 1px solid var(--border); color: var(--text);
  transition: all 0.15s ease;
}
.quick-layer-pill:hover { background: var(--sky-soft); border-color: var(--sky); color: var(--sky-fg); text-decoration: none; transform: translateY(-1px); }

/* ---- Preview Layer Control Toggle Switches ---- */
.layer-ctrl-list { display: flex; flex-direction: column; gap: 10px; }
.layer-ctrl-row {
  display: flex; align-items: center; justify-content: space-between; gap: 10px;
  padding: 9px 11px; border-radius: 10px;
  background: var(--bg-subtle); border: 1px solid var(--border);
}
.layer-ctrl-meta { display: flex; flex-direction: column; min-width: 0; gap: 1px; }
.layer-ctrl-meta strong {
  font-size: 12px; color: var(--text); white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}
.layer-ctrl-meta span {
  font-size: 11px; color: var(--muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis;
}
.rgs-switch {
  position: relative; display: inline-block; width: 40px; height: 22px; flex-shrink: 0; cursor: pointer;
}
.rgs-switch input { opacity: 0; width: 0; height: 0; position: absolute; }
.rgs-slider {
  position: absolute; inset: 0; border-radius: 999px;
  background: var(--border-strong); transition: background 0.18s ease;
}
.rgs-slider::before {
  content: ""; position: absolute; width: 16px; height: 16px; left: 3px; top: 3px;
  border-radius: 50%; background: #ffffff;
  box-shadow: 0 1px 3px rgba(15, 23, 42, 0.25); transition: transform 0.18s ease;
}
.rgs-switch input:checked + .rgs-slider { background: var(--sky); }
.rgs-switch input:checked + .rgs-slider::before { transform: translateX(18px); }
.rgs-switch input:focus-visible + .rgs-slider { box-shadow: 0 0 0 3px rgba(2, 132, 199, 0.25); }
.osm-sub-ctrl {
  display: flex; align-items: center; justify-content: space-between; gap: 8px;
  padding: 2px 4px 0; font-size: 11px; color: var(--muted);
}
.osm-credit { font-size: 10.5px; color: var(--muted); padding: 2px 4px 0; }

@media (max-width: 1024px) {
  .dash-grid-2 { grid-template-columns: 1fr; }
  .map-box { grid-template-columns: 1fr; }
  .gs-stats { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .cap-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .about-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
}
@media (max-width: 820px) {
  .gs-sidebar { display: none; }
  .gs-top-tabs { display: none; }
  .gs-stats { grid-template-columns: 1fr; }
  .gallery-grid { grid-template-columns: 1fr; }
  .about-grid { grid-template-columns: 1fr; }
  .about-item-wide { grid-column: span 1; }
}
"#;

fn section_for_active(active: &str, auth: &AuthContext) -> Option<(String, &'static str)> {
    match active {
        "home" => None,
        "status" | "sysstatus" | "logs" | "contact" => Some((i18n::tr("nav.overview"), "/web/")),
        "preview" | "workspaces" | "stores" | "layers" | "layergroups" | "styles" | "upload" => {
            Some((i18n::tr("nav.spatial_data"), "/web/preview"))
        }
        "svc-wms" | "svc-wfs" | "svc-wcs" | "svc-wmts" | "svc-csw" | "svc-wps" | "svc-ogcapi" => {
            Some((i18n::tr("nav.services"), "/web/"))
        }
        "gwc-layers" | "gwc-gridsets" => {
            let href = if auth.is_admin() { "/web/gwc/layers" } else { "/web/" };
            Some((i18n::tr("nav.tile_caching"), href))
        }
        "settings-global" | "sec-settings" | "sec-users" | "sec-roles" | "sec-data" | "sec-services" | "sec-rest" => {
            Some((i18n::tr("nav.administration"), "/web/settings/global"))
        }
        "demo-req" | "demo-srs" | "demo-reproj" => Some((i18n::tr("nav.dev_tools"), "/web/demos/requests")),
        _ => Some((i18n::tr("nav.dashboard"), "/web/")),
    }
}

pub fn render_layout(
    title: &str,
    desc: &str,
    active: &str,
    auth: &AuthContext,
    flash: Option<(&str, bool)>,
    content: &str,
) -> String {
    if active == "home" {
        return render_layout_with_nav(title, desc, active, auth, flash, &[], None, None, content);
    }
    if let Some((section, sec_href)) = section_for_active(active, auth) {
        let back = if active == "preview"
            || active == "gwc-layers"
            || (active == "gwc-gridsets" && !auth.is_admin())
            || active == "settings-global"
            || active == "demo-req"
        {
            "/web/"
        } else {
            sec_href
        };
        let is_plain_section = active == "preview"
            || active == "gwc-layers"
            || (active == "gwc-gridsets" && !auth.is_admin())
            || active == "settings-global"
            || active == "demo-req"
            || matches!(active, "status" | "sysstatus" | "logs" | "contact")
            || active.starts_with("svc-");
        let sec_link = if is_plain_section { None } else { Some(sec_href) };
        let dash_lbl = i18n::tr("nav.dashboard");
        let back_lbl = i18n::tr("header.back");
        let crumbs = [
            (dash_lbl.as_str(), Some("/web/")),
            (section.as_str(), sec_link),
            (title, None),
        ];
        render_layout_with_nav(title, desc, active, auth, flash, &crumbs, Some(back), Some(back_lbl.as_str()), content)
    } else {
        render_layout_with_nav(title, desc, active, auth, flash, &[], None, None, content)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_layout_with_nav(
    title: &str,
    desc: &str,
    active: &str,
    auth: &AuthContext,
    flash: Option<(&str, bool)>,
    breadcrumbs: &[(&str, Option<&str>)],
    back_href: Option<&str>,
    back_label: Option<&str>,
    content: &str,
) -> String {
    let nav_bar_html = if breadcrumbs.is_empty() && back_href.is_none() {
        String::new()
    } else {
        let back_part = if let Some(bh) = back_href {
            let lbl = back_label.unwrap_or("Back");
            format!(
                r#"<a id="gsBackBtn" class="gs-back-btn" href="{}" onclick="return rgsGoBack(this)"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><line x1="19" y1="12" x2="5" y2="12"/><polyline points="12 19 5 12 12 5"/></svg><span>{}</span></a><span class="gs-nav-divider" aria-hidden="true"></span>"#,
                esc(bh),
                esc(lbl)
            )
        } else {
            String::new()
        };
        let mut crumb_items = String::new();
        for (i, (label, href_opt)) in breadcrumbs.iter().enumerate() {
            if i > 0 {
                crumb_items.push_str(r#"<span class="gs-crumb-sep" aria-hidden="true">/</span>"#);
            }
            if let Some(href) = href_opt {
                crumb_items.push_str(&format!(r#"<a href="{}">{}</a>"#, esc(href), esc(label)));
            } else {
                crumb_items.push_str(&format!(r#"<span class="gs-crumb-current" aria-current="page">{}</span>"#, esc(label)));
            }
        }
        format!(
            r#"<div class="gs-nav-bar" role="navigation" aria-label="Breadcrumb navigation">{back_part}<nav class="gs-breadcrumbs" aria-label="Breadcrumb">{crumb_items}</nav></div>"#
        )
    };
    let nav_item = |href: &str, key: &str, label: &str, fg: &str, bg: &str, icon_svg: &str| {
        let cls = if active == key { "gs-nav-link active" } else { "gs-nav-link" };
        format!(
            r#"<a class="{cls}" href="{href}"><span class="gs-nav-ico" style="--ico-fg:{fg};--ico-bg:{bg}"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{icon_svg}</svg></span>{label}</a>"#
        )
    };

    let lang = i18n::cur_lang();
    let dir = i18n::locale_dir(&lang);
    let js_dict = i18n::js_dict_json(&lang);
    let lang_opts: String = i18n::available_locales()
        .into_iter()
        .map(|m| {
            let sel = if m.code == lang { " selected" } else { "" };
            format!(r#"<option value="{}"{sel}>{}</option>"#, esc(&m.code), esc(&m.label))
        })
        .collect();

    let is_admin = auth.is_admin();
    let is_member = auth.authenticated && !is_admin;
    let role_label = if is_admin {
        i18n::tr("home.role_admin")
    } else if is_member {
        i18n::tr("home.role_member")
    } else {
        i18n::tr("home.role_guest")
    };
    let (role_color, role_glow) = if is_admin {
        ("var(--indigo)", "var(--indigo-soft)")
    } else if is_member {
        ("var(--emerald)", "var(--emerald-soft)")
    } else {
        ("var(--sky)", "var(--sky-soft)")
    };

    let tab_publish = if is_admin {
        format!(
            r#"<a class="gs-top-tab{}" href="/web/upload">{}</a>"#,
            if active == "upload" { " active" } else { "" },
            esc(&i18n::tr("home.tab_publish"))
        )
    } else {
        String::new()
    };
    let top_tabs_html = format!(
        r#"<nav class="gs-top-tabs" aria-label="Portal tabs">
          <a class="gs-top-tab{home_act}" href="/web/">{tab_home}</a>
          <a class="gs-top-tab{gal_act}" href="/web/preview">{tab_gallery}</a>
          {tab_publish}
        </nav>"#,
        home_act = if active == "home" { " active" } else { "" },
        gal_act = if active == "preview" { " active" } else { "" },
        tab_home = esc(&i18n::tr("home.tab_home")),
        tab_gallery = esc(&i18n::tr("home.tab_gallery")),
    );

    let user_html = if auth.authenticated {
        let initial = auth.username.chars().next().unwrap_or('U').to_uppercase();
        format!(
            r#"<div class="gs-user-badge"><strong>{initial}</strong><span>{}</span><span class="gs-role-chip">{}</span></div>
            <form method="post" action="/j_spring_security_logout" class="inline-form">
              <button type="submit">{}</button>
            </form>"#,
            esc(&auth.username),
            esc(&role_label),
            esc(&i18n::tr("header.log_out")),
        )
    } else {
        format!(
            r#"<form method="post" action="/j_spring_security_check" style="display:flex;gap:7px;align-items:center">
            <input name="username" placeholder="{}" required/>
            <input name="password" type="password" placeholder="{}" required/>
            <button type="submit">{}</button>
          </form>"#,
            esc(&i18n::tr("header.username")),
            esc(&i18n::tr("header.password")),
            esc(&i18n::tr("header.sign_in")),
        )
    };

    let home = nav_item("/web/", "home", &esc(&i18n::tr("nav.dashboard")), "#0284c7", "#e0f2fe", r#"<rect x="3" y="3" width="7" height="9" rx="1"/><rect x="14" y="3" width="7" height="5" rx="1"/><rect x="14" y="12" width="7" height="9" rx="1"/><rect x="3" y="16" width="7" height="5" rx="1"/>"#);
    let contact = nav_item("/web/contact", "contact", &esc(&i18n::tr("nav.contact")), "#4f46e5", "#e0e7ff", r#"<rect x="2" y="4" width="20" height="16" rx="2"/><path d="m22 7-8.97 5.7a1.94 1.94 0 0 1-2.06 0L2 7"/>"#);
    let preview = nav_item("/web/preview", "preview", &esc(&i18n::tr("nav.preview")), "#0284c7", "#e0f2fe", r#"<polygon points="1 6 1 22 8 18 16 22 23 18 23 2 16 6 8 2 1 6"/><line x1="8" y1="2" x2="8" y2="18"/><line x1="16" y1="6" x2="16" y2="22"/>"#);

    let mut sidebar_groups = String::new();
    // Role indicator pill
    sidebar_groups.push_str(&format!(
        r#"<div class="gs-sidebar-role" style="--role-color:{role_color};--role-glow:{role_glow}"><span class="gs-sidebar-role-dot"></span><span>{}</span></div>"#,
        esc(&role_label)
    ));
    // Overview group: Anonymous & Member see Dashboard + Contact; Admin sees all Overview items.
    let mut overview_items = String::new();
    overview_items.push_str(&home);
    if is_admin {
        overview_items.push_str(&nav_item("/web/status", "status", &esc(&i18n::tr("nav.status")), "#059669", "#d1fae5", r#"<polyline points="22 12 18 12 15 21 9 3 6 12 2 12"/>"#));
        overview_items.push_str(&nav_item("/web/system-status", "sysstatus", &esc(&i18n::tr("nav.sysstatus")), "#0d9488", "#ccfbf1", r#"<rect x="4" y="4" width="16" height="16" rx="2"/><rect x="9" y="9" width="6" height="6"/><path d="M9 1v3M15 1v3M9 20v3M15 20v3M20 9h3M20 14h3M1 9h3M1 14h3"/>"#));
        overview_items.push_str(&nav_item("/web/logs", "logs", &esc(&i18n::tr("nav.logs")), "#475569", "#f1f5f9", r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="8" y1="13" x2="16" y2="13"/><line x1="8" y1="17" x2="13" y2="17"/>"#));
    }
    overview_items.push_str(&contact);
    sidebar_groups.push_str(&format!(
        r#"<div class="gs-nav-group"><div class="gs-nav-title">{}</div>{overview_items}</div>"#,
        esc(&i18n::tr("nav.overview"))
    ));

    // Spatial Data group: Anonymous & Member see Layer Preview only; Admin sees full catalog management.
    let mut spatial_items = String::new();
    spatial_items.push_str(&preview);
    if is_admin {
        spatial_items.push_str(&nav_item("/web/workspaces", "workspaces", &esc(&i18n::tr("nav.workspaces")), "#4f46e5", "#e0e7ff", r#"<path d="M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z"/>"#));
        spatial_items.push_str(&nav_item("/web/stores", "stores", &esc(&i18n::tr("nav.stores")), "#7c3aed", "#ede9fe", r#"<ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M21 12c0 1.66-4 3-9 3s-9-1.34-9-3"/><path d="M3 5v14c0 1.66 4 3 9 3s9-1.34 9-3V5"/>"#));
        spatial_items.push_str(&nav_item("/web/layers", "layers", &esc(&i18n::tr("nav.layers")), "#0284c7", "#e0f2fe", r#"<polygon points="12 2 2 7 12 12 22 7 12 2"/><polyline points="2 17 12 22 22 17"/><polyline points="2 12 12 17 22 12"/>"#));
        spatial_items.push_str(&nav_item("/web/layergroups", "layergroups", &esc(&i18n::tr("nav.layergroups")), "#0d9488", "#ccfbf1", r#"<rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/>"#));
        spatial_items.push_str(&nav_item("/web/styles", "styles", &esc(&i18n::tr("nav.styles")), "#e11d48", "#ffe4e6", r#"<circle cx="13.5" cy="6.5" r=".5" fill="currentColor"/><circle cx="17.5" cy="10.5" r=".5" fill="currentColor"/><circle cx="8.5" cy="7.5" r=".5" fill="currentColor"/><circle cx="6.5" cy="12.5" r=".5" fill="currentColor"/><path d="M12 2C6.5 2 2 6.5 2 12s4.5 10 10 10c.93 0 1.5-.67 1.5-1.5 0-.39-.15-.74-.39-1.01-.23-.26-.38-.61-.38-.99 0-.83.67-1.5 1.5-1.5H16c3.31 0 6-2.69 6-6 0-4.96-4.49-9-10-9z"/>"#));
        spatial_items.push_str(&nav_item("/web/upload", "upload", &esc(&i18n::tr("nav.upload")), "#d97706", "#fef3c7", r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/>"#));
    }
    sidebar_groups.push_str(&format!(
        r#"<div class="gs-nav-group"><div class="gs-nav-title">{}</div>{spatial_items}</div>"#,
        esc(&i18n::tr("nav.spatial_data"))
    ));

    // Services & APIs config group: Admin only.
    if is_admin {
        let mut svc_items = String::new();
        svc_items.push_str(&nav_item("/web/services/wms", "svc-wms", &esc(&i18n::tr("nav.svc_wms")), "#0284c7", "#e0f2fe", r#"<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="8.5" cy="8.5" r="1.5"/><path d="m21 15-5-5L5 21"/>"#));
        svc_items.push_str(&nav_item("/web/services/wfs", "svc-wfs", &esc(&i18n::tr("nav.svc_wfs")), "#4f46e5", "#e0e7ff", r#"<circle cx="6" cy="6" r="2.5"/><circle cx="18" cy="6" r="2.5"/><circle cx="12" cy="18" r="2.5"/><path d="M8.2 7.5 10.6 15.8M15.8 7.5 13.4 15.8M8.5 6h7"/>"#));
        svc_items.push_str(&nav_item("/web/services/wcs", "svc-wcs", &esc(&i18n::tr("nav.svc_wcs")), "#d97706", "#fef3c7", r#"<path d="M3 17h4v4H3zM10 17h4v4h-4zM17 17h4v4h-4zM3 10h4v4H3zM10 10h4v4h-4zM17 10h4v4h-4zM3 3h4v4H3zM10 3h4v4h-4zM17 3h4v4h-4z"/>"#));
        svc_items.push_str(&nav_item("/web/services/wmts", "svc-wmts", &esc(&i18n::tr("nav.svc_wmts")), "#059669", "#d1fae5", r#"<rect x="3" y="3" width="8" height="8" rx="1"/><rect x="13" y="3" width="8" height="8" rx="1"/><rect x="3" y="13" width="8" height="8" rx="1"/><rect x="13" y="13" width="8" height="8" rx="1"/>"#));
        svc_items.push_str(&nav_item("/web/services/csw", "svc-csw", &esc(&i18n::tr("nav.svc_csw")), "#7c3aed", "#ede9fe", r#"<path d="M4 19.5A2.5 2.5 0 0 1 6.5 17H20"/><path d="M6.5 2H20v20H6.5A2.5 2.5 0 0 1 4 19.5v-15A2.5 2.5 0 0 1 6.5 2z"/>"#));
        svc_items.push_str(&nav_item("/web/services/wps", "svc-wps", &esc(&i18n::tr("nav.svc_wps")), "#e11d48", "#ffe4e6", r#"<polyline points="16 18 22 12 16 6"/><polyline points="8 6 2 12 8 18"/>"#));
        svc_items.push_str(&nav_item("/web/services/ogcapi", "svc-ogcapi", &esc(&i18n::tr("nav.svc_ogcapi")), "#0d9488", "#ccfbf1", r#"<circle cx="12" cy="12" r="10"/><line x1="2" y1="12" x2="22" y2="12"/><path d="M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z"/>"#));
        sidebar_groups.push_str(&format!(
            r#"<div class="gs-nav-group"><div class="gs-nav-title">{}</div>{svc_items}</div>"#,
            esc(&i18n::tr("nav.services"))
        ));
    }

    // Tile Caching group: Member sees Gridsets only; Admin sees Tile Layers & Seed + Gridsets.
    if auth.authenticated {
        let mut gwc_items = String::new();
        if is_admin {
            gwc_items.push_str(&nav_item("/web/gwc/layers", "gwc-layers", &esc(&i18n::tr("nav.gwc_layers")), "#059669", "#d1fae5", r#"<polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/>"#));
        }
        gwc_items.push_str(&nav_item("/web/gwc/gridsets", "gwc-gridsets", &esc(&i18n::tr("nav.gwc_gridsets")), "#0d9488", "#ccfbf1", r#"<rect x="3" y="3" width="18" height="18" rx="2"/><line x1="3" y1="9" x2="21" y2="9"/><line x1="3" y1="15" x2="21" y2="15"/><line x1="9" y1="3" x2="9" y2="21"/><line x1="15" y1="3" x2="15" y2="21"/>"#));
        sidebar_groups.push_str(&format!(
            r#"<div class="gs-nav-group"><div class="gs-nav-title">{}</div>{gwc_items}</div>"#,
            esc(&i18n::tr("nav.tile_caching"))
        ));
    }

    // Administration group: Admin only.
    if is_admin {
        let mut adm_items = String::new();
        adm_items.push_str(&nav_item("/web/settings/global", "settings-global", &esc(&i18n::tr("nav.settings_global")), "#475569", "#f1f5f9", r#"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 0 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 0 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 0 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 0 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 0 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 0 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 0 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 0 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/>"#));
        adm_items.push_str(&nav_item("/web/security/settings", "sec-settings", &esc(&i18n::tr("nav.sec_settings")), "#e11d48", "#ffe4e6", r#"<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/>"#));
        adm_items.push_str(&nav_item("/web/security/users", "sec-users", &esc(&i18n::tr("nav.sec_users")), "#d97706", "#fef3c7", r#"<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>"#));
        adm_items.push_str(&nav_item("/web/security/roles", "sec-roles", &esc(&i18n::tr("nav.sec_roles")), "#7c3aed", "#ede9fe", r#"<circle cx="12" cy="8" r="6"/><path d="M15.477 12.89 17 22l-5-3-5 3 1.523-9.11"/>"#));
        adm_items.push_str(&nav_item("/web/security/data", "sec-data", &esc(&i18n::tr("nav.sec_data")), "#0284c7", "#e0f2fe", r#"<rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#));
        adm_items.push_str(&nav_item("/web/security/services", "sec-services", &esc(&i18n::tr("nav.sec_services")), "#4f46e5", "#e0e7ff", r#"<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/><path d="m9 12 2 2 4-4"/>"#));
        adm_items.push_str(&nav_item("/web/security/rest", "sec-rest", &esc(&i18n::tr("nav.sec_rest")), "#059669", "#d1fae5", r#"<path d="M21 2l-2 2m-7.61 7.61a5.5 5.5 0 1 1-7.778 7.778 5.5 5.5 0 0 1 7.777-7.777zm0 0L15.5 7.5m0 0l3 3L22 7l-3-3m-3.5 3.5L19 4"/>"#));
        sidebar_groups.push_str(&format!(
            r#"<div class="gs-nav-group"><div class="gs-nav-title">{}</div>{adm_items}</div>"#,
            esc(&i18n::tr("nav.administration"))
        ));
    }

    // Developer Tools group: Member & Admin (non-system-config utilities).
    if auth.authenticated {
        let mut dev_items = String::new();
        dev_items.push_str(&nav_item("/web/demos/requests", "demo-req", &esc(&i18n::tr("nav.demo_req")), "#4f46e5", "#e0e7ff", r#"<line x1="22" y1="2" x2="11" y2="13"/><polygon points="22 2 15 22 11 13 2 9 22 2"/>"#));
        dev_items.push_str(&nav_item("/web/demos/srs", "demo-srs", &esc(&i18n::tr("nav.demo_srs")), "#0284c7", "#e0f2fe", r#"<circle cx="12" cy="12" r="10"/><polygon points="16.24 7.76 14.12 14.12 7.76 16.24 9.88 9.88 16.24 7.76"/>"#));
        dev_items.push_str(&nav_item("/web/demos/reproject", "demo-reproj", &esc(&i18n::tr("nav.demo_reproj")), "#0d9488", "#ccfbf1", r#"<polyline points="17 1 21 5 17 9"/><path d="M3 11V9a4 4 0 0 1 4-4h14"/><polyline points="7 23 3 19 7 15"/><path d="M21 13v2a4 4 0 0 1-4 4H3"/>"#));
        sidebar_groups.push_str(&format!(
            r#"<div class="gs-nav-group"><div class="gs-nav-title">{}</div>{dev_items}</div>"#,
            esc(&i18n::tr("nav.dev_tools"))
        ));
    }

    let page_head_html = if active == "home" {
        String::new()
    } else {
        format!(
            r#"<div class="gs-page-head">
        <h1 class="gs-page-title">{}</h1>
        <p class="gs-page-desc">{}</p>
      </div>"#,
            esc(title),
            esc(desc)
        )
    };

    let flash_html = match flash {
        Some((msg, true)) => format!(r#"<div class="flash-ok">{}</div>"#, esc(msg)),
        Some((msg, false)) => format!(r#"<div class="flash-err">{}</div>"#, esc(msg)),
        None => String::new(),
    };

    format!(
        r#"<!DOCTYPE html>
<html lang="{lang}" dir="{dir}">
<head>
  <meta charset="utf-8"/>
  <meta name="viewport" content="width=device-width, initial-scale=1"/>
  <title>{title} — ROWS (Rust OGC Web Service)</title>
  <link rel="icon" type="image/png" sizes="32x32" href="/web/static/favicon.png"/>
  <link rel="apple-touch-icon" sizes="180x180" href="/web/static/apple-touch-icon.png"/>
  <link rel="stylesheet" href="/web/static/ol.css"/>
  <script>window.RGS_I18N={js_dict};(function(){{try{{var t=localStorage.getItem('rgs-theme');if(t==='dark')document.documentElement.setAttribute('data-theme','dark');}}catch(e){{}}}})();</script>
  <style>{GEOSERVER_CSS}</style>
</head>
<body>
  <header class="gs-header">
    <div class="gs-header-left">
      <a class="gs-brand" href="/web/" title="ROWS — Rust OGC Web Service">
        <span class="gs-brand-icon"><img src="/web/static/icon.png" alt="ROWS" width="38" height="38"/></span>
        <span>ROWS</span>
        <small>{hdr_badge}</small>
      </a>
      {top_tabs_html}
    </div>
    <div class="gs-header-right">
      <select id="langSelect" class="gs-lang-select" onchange="switchRgsLang(this.value)" title="{hdr_lang}" aria-label="{hdr_lang}">{lang_opts}</select>
      <button type="button" id="themeToggle" class="gs-theme-btn" onclick="toggleRgsTheme()" title="{hdr_theme_title}" aria-label="{hdr_theme_title}">
        <span id="themeIcon"></span><span id="themeLabel">{hdr_theme_dark}</span>
      </button>
      <span class="gs-live-pill"><span class="gs-live-dot"></span>{hdr_online}</span>
      {user_html}
    </div>
  </header>
  <script>
  function rgsT(k, fb) {{ return (window.RGS_I18N && window.RGS_I18N[k]) || fb || k; }}
  function switchRgsLang(code) {{
    try {{
      var u = new URL(location.href);
      u.searchParams.set('lang', code);
      location.href = u.toString();
    }} catch (e) {{
      location.search = '?lang=' + encodeURIComponent(code);
    }}
  }}
  function syncRgsThemeBtn() {{
    var isDark = document.documentElement.getAttribute('data-theme') === 'dark';
    var lbl = document.getElementById('themeLabel');
    var ico = document.getElementById('themeIcon');
    if (lbl) lbl.textContent = isDark ? rgsT('header.theme_light', 'Light') : rgsT('header.theme_dark', 'Dark');
    if (ico) ico.innerHTML = isDark
      ? '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41"/></svg>'
      : '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"/></svg>';
  }}
  function toggleRgsTheme() {{
    var isDark = document.documentElement.getAttribute('data-theme') === 'dark';
    var next = isDark ? 'light' : 'dark';
    if (next === 'dark') document.documentElement.setAttribute('data-theme', 'dark');
    else document.documentElement.removeAttribute('data-theme');
    try {{ localStorage.setItem('rgs-theme', next); }} catch (e) {{}}
    syncRgsThemeBtn();
  }}
  function rgsGoBack(el) {{
    try {{
      var ref = document.referrer;
      if (ref && window.history.length > 1) {{
        var u = new URL(ref);
        var bad = u.pathname.indexOf('/j_spring_security_') !== -1;
        if (u.origin === location.origin && !bad && u.href !== location.href) {{
          window.history.back();
          return false;
        }}
      }}
    }} catch (e) {{}}
    return true;
  }}
  syncRgsThemeBtn();
  </script>
  <div class="gs-shell">
    <nav class="gs-sidebar" aria-label="Main navigation">
      {sidebar_groups}
    </nav>
    <main class="gs-main">
      {nav_bar_html}
      {page_head_html}
      {flash_html}
      {content}
    </main>
  </div>
  <footer class="gs-footer">
    ROWS (Rust OGC Web Service) · {footer_tagline} ·
    <a href="/ogc">OGC API Hub</a> ·
    <a href="/wms?SERVICE=WMS&REQUEST=GetCapabilities">WMS</a> ·
    <a href="/wfs?SERVICE=WFS&REQUEST=GetCapabilities">WFS</a> ·
    <a href="/wcs?SERVICE=WCS&REQUEST=GetCapabilities">WCS</a> ·
    <a href="/gwc/service/wmts?SERVICE=WMTS&REQUEST=GetCapabilities">WMTS</a> ·
    <a href="/metrics">Metrics</a>
  </footer>
</body>
</html>"#,
        lang = esc(&lang),
        dir = esc(&dir),
        js_dict = js_dict,
        lang_opts = lang_opts,
        hdr_badge = esc(&i18n::tr("header.badge")),
        hdr_online = esc(&i18n::tr("header.online")),
        hdr_lang = esc(&i18n::tr("header.language")),
        hdr_theme_title = esc(&i18n::tr("header.theme_toggle_title")),
        hdr_theme_dark = esc(&i18n::tr("header.theme_dark")),
        footer_tagline = esc(&i18n::tr("header.footer_tagline")),
        title = esc(title),
    )
}

pub fn admin_required_box() -> String {
    format!(
        r#"<div class="gs-card" style="max-width:440px"><h3>{}</h3>
    <p style="color:var(--muted);margin-top:0">{}</p>
    <form method="post" action="/j_spring_security_check">
      <div class="form-row"><label>{}</label><input name="username" value="admin" required/></div>
      <div class="form-row"><label>{}</label><input name="password" type="password" required/></div>
      <div class="form-row"><label style="font-weight:500"><input type="checkbox" name="remember" value="1" style="width:auto;margin-right:6px"/>{}</label></div>
      <button type="submit" class="btn btn-primary">{}</button>
    </form></div>"#,
        esc(&i18n::tr("common.admin_signin_title")),
        i18n::tr("common.admin_signin_desc"),
        esc(&i18n::tr("header.username")),
        esc(&i18n::tr("header.password")),
        esc(&i18n::tr("common.remember_me")),
        esc(&i18n::tr("common.signin_btn")),
    )
}
