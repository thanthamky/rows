use axum::http::{header, HeaderMap};
use parking_lot::RwLock;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const EMBEDDED_EN: &str = include_str!("../../../i18n/en.json");
const EMBEDDED_TH: &str = include_str!("../../../i18n/th.json");

#[derive(Debug, Clone)]
pub struct LocaleMeta {
    pub code: String,
    pub label: String,
    pub dir: String,
}

#[derive(Debug, Clone)]
struct LoadedLocale {
    meta: LocaleMeta,
    flat: HashMap<String, String>,
    js_dict_json: String,
}

struct I18nState {
    default_lang: String,
    locales: BTreeMap<String, LoadedLocale>,
}

static GLOBAL_I18N: LazyLock<RwLock<I18nState>> = LazyLock::new(|| RwLock::new(load_state()));

tokio::task_local! {
    pub static CURRENT_LANG: String;
}

pub fn cur_lang() -> String {
    CURRENT_LANG
        .try_with(|s| s.clone())
        .unwrap_or_else(|_| GLOBAL_I18N.read().default_lang.clone())
}

pub fn tr(key: &str) -> String {
    let lang = cur_lang();
    t(&lang, key)
}

fn flatten_value(prefix: &str, v: &Value, out: &mut HashMap<String, String>) {
    match v {
        Value::Object(map) => {
            for (k, val) in map {
                if k == "_meta" {
                    continue;
                }
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                flatten_value(&key, val, out);
            }
        }
        Value::String(s) => {
            out.insert(prefix.to_string(), s.clone());
        }
        other => {
            out.insert(prefix.to_string(), other.to_string());
        }
    }
}

fn parse_locale_json(fallback_code: &str, raw: &str) -> Option<LoadedLocale> {
    let val: Value = serde_json::from_str(raw).ok()?;
    let meta_obj = val.get("_meta").and_then(|m| m.as_object());
    let code = meta_obj
        .and_then(|m| m.get("code"))
        .and_then(|v| v.as_str())
        .unwrap_or(fallback_code)
        .trim()
        .to_lowercase();
    let label = meta_obj
        .and_then(|m| m.get("label"))
        .and_then(|v| v.as_str())
        .unwrap_or(&code)
        .to_string();
    let dir = meta_obj
        .and_then(|m| m.get("dir"))
        .and_then(|v| v.as_str())
        .unwrap_or("ltr")
        .to_string();
    let mut flat = HashMap::new();
    flatten_value("", &val, &mut flat);

    // Pre-serialize only JS-used keys once per locale load (tiny ~1.5 KB payload, zero per-request alloc).
    let mut js_map = serde_json::Map::new();
    for (k, v) in &flat {
        if k.starts_with("header.theme_")
            || k.starts_with("preview.")
            || k.starts_with("styles.loaded_")
            || k == "styles.load_failed"
            || k.starts_with("publish.")
            || matches!(k.as_str(), "common.copy" | "common.copied" | "common.vector" | "common.raster")
        {
            js_map.insert(k.clone(), Value::String(v.clone()));
        }
    }
    let js_dict_json = serde_json::to_string(&js_map).unwrap_or_else(|_| "{}".into());

    Some(LoadedLocale {
        meta: LocaleMeta { code, label, dir },
        flat,
        js_dict_json,
    })
}

fn i18n_dir() -> PathBuf {
    std::env::var("I18N_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("./i18n"))
}

fn load_state() -> I18nState {
    let mut locales = BTreeMap::new();
    if let Some(en) = parse_locale_json("en", EMBEDDED_EN) {
        locales.insert(en.meta.code.clone(), en);
    }
    if let Some(th) = parse_locale_json("th", EMBEDDED_TH) {
        locales.insert(th.meta.code.clone(), th);
    }

    // Load external overrides/additions from I18N_DIR (e.g. Docker bind-mounted ./i18n).
    let dir = i18n_dir();
    if dir.is_dir() {
        load_from_dir(&dir, &mut locales);
    }

    let default_raw = std::env::var("DEFAULT_LANG")
        .ok()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty() && locales.contains_key(s))
        .unwrap_or_else(|| "en".into());

    I18nState {
        default_lang: default_raw,
        locales,
    }
}

fn load_from_dir(dir: &Path, locales: &mut BTreeMap<String, LoadedLocale>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("json")).unwrap_or(false))
        .collect();
    paths.sort();
    for p in paths {
        let code = p.file_stem().and_then(|s| s.to_str()).unwrap_or("en");
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Some(loc) = parse_locale_json(code, &raw) {
                locales.insert(loc.meta.code.clone(), loc);
            }
        }
    }
}

pub fn reload_locales() -> Vec<String> {
    let mut g = GLOBAL_I18N.write();
    *g = load_state();
    g.locales.keys().cloned().collect()
}

pub fn available_locales() -> Vec<LocaleMeta> {
    GLOBAL_I18N
        .read()
        .locales
        .values()
        .map(|l| l.meta.clone())
        .collect()
}

pub fn is_supported(code: &str) -> bool {
    let c = code.trim().to_lowercase();
    GLOBAL_I18N.read().locales.contains_key(&c)
}

pub fn normalize_lang(code: &str) -> Option<String> {
    let c = code.trim().to_lowercase();
    if c.is_empty() {
        return None;
    }
    let st = GLOBAL_I18N.read();
    if st.locales.contains_key(&c) {
        return Some(c);
    }
    // Match base subtag (e.g. "th-TH" -> "th", "en-US" -> "en")
    if let Some((base, _)) = c.split_once('-') {
        if st.locales.contains_key(base) {
            return Some(base.to_string());
        }
    }
    None
}

fn cookie_lang(headers: &HeaderMap) -> Option<String> {
    for val in headers.get_all(header::COOKIE) {
        if let Ok(s) = val.to_str() {
            for part in s.split(';') {
                if let Some((k, v)) = part.trim().split_once('=') {
                    if k.trim() == "rgs_lang" {
                        if let Some(norm) = normalize_lang(v) {
                            return Some(norm);
                        }
                    }
                }
            }
        }
    }
    None
}

fn accept_language(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::ACCEPT_LANGUAGE)?.to_str().ok()?;
    let mut cands: Vec<(f32, &str)> = raw
        .split(',')
        .filter_map(|item| {
            let mut parts = item.trim().split(';');
            let tag = parts.next()?.trim();
            if tag.is_empty() {
                return None;
            }
            let mut q = 1.0f32;
            for p in parts {
                if let Some(val) = p.trim().strip_prefix("q=") {
                    if let Ok(parsed) = val.parse::<f32>() {
                        q = parsed;
                    }
                }
            }
            Some((q, tag))
        })
        .collect();
    cands.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    for (_, tag) in cands {
        if let Some(norm) = normalize_lang(tag) {
            return Some(norm);
        }
    }
    None
}

/// Best-practice locale resolution: `?lang=` -> `rgs_lang` cookie -> `Accept-Language` -> `DEFAULT_LANG` (`en`).
pub fn resolve_lang(headers: &HeaderMap, query: &BTreeMap<String, String>) -> (String, Option<String>) {
    if let Some(q) = query.get("lang").and_then(|v| normalize_lang(v)) {
        return (q.clone(), Some(q));
    }
    if let Some(c) = cookie_lang(headers) {
        return (c, None);
    }
    if let Some(a) = accept_language(headers) {
        return (a, None);
    }
    (GLOBAL_I18N.read().default_lang.clone(), None)
}

/// Returns translated text for `key` in `lang` with fallback chain: `lang -> en -> key`.
pub fn t(lang: &str, key: &str) -> String {
    let st = GLOBAL_I18N.read();
    if let Some(loc) = st.locales.get(lang) {
        if let Some(s) = loc.flat.get(key) {
            return s.clone();
        }
    }
    if lang != "en" {
        if let Some(en) = st.locales.get("en") {
            if let Some(s) = en.flat.get(key) {
                return s.clone();
            }
        }
    }
    key.to_string()
}

pub fn locale_dir(lang: &str) -> String {
    GLOBAL_I18N
        .read()
        .locales
        .get(lang)
        .map(|l| l.meta.dir.clone())
        .unwrap_or_else(|| "ltr".into())
}

pub fn js_dict_json(lang: &str) -> String {
    let st = GLOBAL_I18N.read();
    st.locales
        .get(lang)
        .or_else(|| st.locales.get("en"))
        .map(|l| l.js_dict_json.clone())
        .unwrap_or_else(|| "{}".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_embedded_locales_parse_and_cover_en_keys() {
        let en = parse_locale_json("en", EMBEDDED_EN).expect("en.json valid");
        let th = parse_locale_json("th", EMBEDDED_TH).expect("th.json valid");
        assert!(!en.flat.is_empty());
        let missing: Vec<&String> = en.flat.keys().filter(|k| !th.flat.contains_key(*k)).collect();
        assert!(missing.is_empty(), "th.json missing keys from en.json: {missing:?}");
        let extra: Vec<&String> = th.flat.keys().filter(|k| !en.flat.contains_key(*k)).collect();
        assert!(extra.is_empty(), "th.json has unknown extra keys: {extra:?}");
    }

    #[test]
    fn test_locale_resolution_priority() {
        let mut h = HeaderMap::new();
        h.insert(header::ACCEPT_LANGUAGE, "th-TH,th;q=0.9,en;q=0.5".parse().unwrap());
        let empty = BTreeMap::new();
        assert_eq!(resolve_lang(&h, &empty).0, "th");

        h.insert(header::COOKIE, "rgs_lang=en".parse().unwrap());
        assert_eq!(resolve_lang(&h, &empty).0, "en");

        let mut q = BTreeMap::new();
        q.insert("lang".into(), "th".into());
        let (lang, set_cookie) = resolve_lang(&h, &q);
        assert_eq!(lang, "th");
        assert_eq!(set_cookie.as_deref(), Some("th"));
    }

    #[test]
    fn test_fallback_chain() {
        assert_eq!(t("th", "nav.dashboard"), "แดชบอร์ด");
        assert_eq!(t("en", "nav.dashboard"), "Dashboard");
        assert_eq!(t("xx", "nav.dashboard"), "Dashboard");
        assert_eq!(t("en", "nonexistent.key"), "nonexistent.key");
    }
}
