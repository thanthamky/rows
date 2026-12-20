use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum CatalogMode {
    #[default]
    Hide,
    Challenge,
    Mixed,
}

impl CatalogMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            CatalogMode::Hide => "HIDE",
            CatalogMode::Challenge => "CHALLENGE",
            CatalogMode::Mixed => "MIXED",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_uppercase().as_str() {
            "CHALLENGE" => CatalogMode::Challenge,
            "MIXED" => CatalogMode::Mixed,
            _ => CatalogMode::Hide,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerRule {
    pub workspace: String, // "*" or name
    pub layer: String,     // "*" or name
    pub operation: String, // "r" | "w" | "a"
    pub roles: Vec<String>,
}

impl LayerRule {
    pub fn key(&self) -> String {
        format!("{}.{}.{}", self.workspace, self.layer, self.operation)
    }

    pub fn specificity(&self) -> u8 {
        let ws = if self.workspace == "*" { 0 } else { 2 };
        let l = if self.layer == "*" { 0 } else { 1 };
        ws + l
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceRule {
    pub service: String,          // "*" or "wfs"
    pub method: Option<String>,   // None or "Transaction"
    pub roles: Vec<String>,
}

impl ServiceRule {
    pub fn key(&self) -> String {
        match &self.method {
            Some(m) if !m.is_empty() => format!("{}.{}", self.service, m),
            _ => self.service.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestRule {
    pub path: String,             // e.g. "/**" or "/rest/workspaces/**"
    pub methods: Vec<String>,     // e.g. ["GET"], ["POST","PUT","DELETE"]
    pub roles: Vec<String>,
}

impl RestRule {
    pub fn key(&self) -> String {
        format!("{};{}", self.path, self.methods.join(","))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessRules {
    pub mode: CatalogMode,
    pub layers: Vec<LayerRule>,
    pub services: Vec<ServiceRule>,
    pub rest: Vec<RestRule>,
}

impl Default for AccessRules {
    fn default() -> Self {
        Self {
            mode: CatalogMode::Hide,
            layers: vec![
                LayerRule { workspace: "*".into(), layer: "*".into(), operation: "r".into(), roles: vec!["*".into()] },
                LayerRule { workspace: "*".into(), layer: "*".into(), operation: "w".into(), roles: vec!["ADMIN".into(), "GROUP_ADMIN".into()] },
            ],
            services: vec![
                ServiceRule { service: "wfs".into(), method: Some("DropStoredQuery".into()), roles: vec!["ADMIN".into(), "GROUP_ADMIN".into()] },
                ServiceRule { service: "wfs".into(), method: Some("CreateStoredQuery".into()), roles: vec!["ADMIN".into(), "GROUP_ADMIN".into()] },
            ],
            rest: vec![
                RestRule { path: "/**".into(), methods: vec!["GET".into()], roles: vec!["ADMIN".into()] },
                RestRule { path: "/**".into(), methods: vec!["POST".into(), "DELETE".into(), "PUT".into()], roles: vec!["ADMIN".into()] },
            ],
        }
    }
}

impl AccessRules {
    pub fn parse_layers_properties(content: &str) -> (CatalogMode, Vec<LayerRule>) {
        let mut mode = CatalogMode::Hide;
        let mut rules = Vec::new();
        for raw in content.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let k = k.trim();
            let v = v.trim();
            if k.eq_ignore_ascii_case("mode") {
                mode = CatalogMode::from_str_lossy(v);
                continue;
            }
            let parts: Vec<&str> = k.split('.').collect();
            if parts.len() == 3 {
                let roles: Vec<String> = v
                    .split(',')
                    .map(|r| r.trim().to_string())
                    .filter(|r| !r.is_empty())
                    .collect();
                rules.push(LayerRule {
                    workspace: parts[0].to_string(),
                    layer: parts[1].to_string(),
                    operation: parts[2].to_lowercase(),
                    roles,
                });
            }
        }
        (mode, rules)
    }

    pub fn format_layers_properties(&self) -> String {
        let mut out = String::from("# GeoServer compatible layer security rules\n# workspace.layer.operation=ROLE1,ROLE2\n");
        for r in &self.layers {
            out.push_str(&format!("{}={}\n", r.key(), r.roles.join(",")));
        }
        out.push_str(&format!("mode={}\n", self.mode.as_str()));
        out
    }

    pub fn parse_services_properties(content: &str) -> Vec<ServiceRule> {
        let mut rules = Vec::new();
        for raw in content.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let roles: Vec<String> = v
                .split(',')
                .map(|r| r.trim().to_string())
                .filter(|r| !r.is_empty())
                .collect();
            if let Some((svc, method)) = k.trim().split_once('.') {
                rules.push(ServiceRule {
                    service: svc.trim().to_lowercase(),
                    method: Some(method.trim().to_string()),
                    roles,
                });
            } else {
                rules.push(ServiceRule {
                    service: k.trim().to_lowercase(),
                    method: None,
                    roles,
                });
            }
        }
        rules
    }

    pub fn format_services_properties(&self) -> String {
        let mut out = String::from("# GeoServer compatible service security rules\n# service[.method]=ROLE1,ROLE2\n");
        for r in &self.services {
            out.push_str(&format!("{}={}\n", r.key(), r.roles.join(",")));
        }
        out
    }

    pub fn parse_rest_properties(content: &str) -> Vec<RestRule> {
        let mut rules = Vec::new();
        for raw in content.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else { continue };
            let (path, methods_str) = k.trim().split_once(';').unwrap_or((k.trim(), "GET,POST,PUT,DELETE"));
            let methods: Vec<String> = methods_str
                .split(',')
                .map(|m| m.trim().to_uppercase())
                .filter(|m| !m.is_empty())
                .collect();
            let roles: Vec<String> = v
                .split(',')
                .map(|r| r.trim().to_string())
                .filter(|r| !r.is_empty())
                .collect();
            rules.push(RestRule {
                path: path.trim().to_string(),
                methods,
                roles,
            });
        }
        rules
    }

    pub fn format_rest_properties(&self) -> String {
        let mut out = String::from("# GeoServer compatible REST security rules\n# /path;METHOD1,METHOD2=ROLE1,ROLE2\n");
        for r in &self.rest {
            out.push_str(&format!("{}={}\n", r.key(), r.roles.join(",")));
        }
        out
    }

    pub fn can_access_layer(&self, workspace: &str, layer: &str, op: &str, roles: &BTreeSet<String>) -> bool {
        if roles.contains("ADMIN") || roles.contains("ROLE_ADMINISTRATOR") {
            return true;
        }
        let op_l = op.to_lowercase();
        let best = self
            .layers
            .iter()
            .filter(|r| {
                (r.workspace == "*" || r.workspace.eq_ignore_ascii_case(workspace))
                    && (r.layer == "*" || r.layer.eq_ignore_ascii_case(layer))
                    && (r.operation == op_l || r.operation == "a")
            })
            .max_by_key(|r| r.specificity());
        match best {
            Some(rule) => roles_match(&rule.roles, roles),
            None => op_l == "r",
        }
    }

    pub fn can_access_service(&self, service: &str, method: &str, roles: &BTreeSet<String>) -> bool {
        if roles.contains("ADMIN") || roles.contains("ROLE_ADMINISTRATOR") {
            return true;
        }
        let svc_l = service.to_lowercase();
        let m_l = method.to_lowercase();
        // Exact service.method wins over service wildcard
        if let Some(rule) = self.services.iter().find(|r| {
            r.service.eq_ignore_ascii_case(&svc_l)
                && r.method
                    .as_deref()
                    .map(|m| m.eq_ignore_ascii_case(&m_l))
                    .unwrap_or(false)
        }) {
            return roles_match(&rule.roles, roles);
        }
        if let Some(rule) = self.services.iter().find(|r| {
            r.service.eq_ignore_ascii_case(&svc_l) && r.method.is_none()
        }) {
            return roles_match(&rule.roles, roles);
        }
        true
    }

    pub fn can_access_rest(&self, path: &str, method: &str, roles: &BTreeSet<String>) -> bool {
        if roles.contains("ADMIN") || roles.contains("ROLE_ADMINISTRATOR") {
            return true;
        }
        let m_up = method.to_uppercase();
        let norm_path = path.strip_prefix("/geoserver/rest").or_else(|| path.strip_prefix("/rest")).unwrap_or(path);
        let norm_path = if norm_path.is_empty() { "/" } else { norm_path };
        for r in &self.rest {
            if !r.methods.iter().any(|m| m == "*" || m == &m_up) {
                continue;
            }
            if ant_match(&r.path, norm_path) || ant_match(&r.path, path) {
                return roles_match(&r.roles, roles);
            }
        }
        false
    }
}

fn roles_match(allowed: &[String], user_roles: &BTreeSet<String>) -> bool {
    if allowed.iter().any(|r| r == "*" || r == "IS_AUTHENTICATED_ANONYMOUSLY") {
        return true;
    }
    if allowed.iter().any(|r| r == "IS_AUTHENTICATED_FULLY") {
        return !user_roles.is_empty() && !user_roles.contains("ANONYMOUS");
    }
    allowed.iter().any(|r| user_roles.contains(r))
}

fn ant_match(pattern: &str, path: &str) -> bool {
    let mut regex_str = String::from("^");
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '*' && i + 1 < chars.len() && chars[i + 1] == '*' {
            regex_str.push_str(".*");
            i += 2;
        } else if chars[i] == '*' {
            regex_str.push_str("[^/]*");
            i += 1;
        } else if chars[i] == '?' {
            regex_str.push('.');
            i += 1;
        } else {
            regex_str.push_str(&regex::escape(&chars[i].to_string()));
            i += 1;
        }
    }
    regex_str.push('$');
    regex::Regex::new(&regex_str)
        .map(|re| re.is_match(path))
        .unwrap_or(false)
}
