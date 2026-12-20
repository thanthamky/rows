use crate::password::{encode_password, verify_password, PasswordScheme};
use crate::rules::{AccessRules, CatalogMode, LayerRule, RestRule, ServiceRule};
use crate::session::{parse_basic_auth, parse_cookie, AuthContext, AuthMethod, SessionManager, REMEMBER_ME_COOKIE_NAME, SESSION_COOKIE_NAME};
use crate::{SecurityError, SecurityResult};
use parking_lot::RwLock;
use rgs_core::catalog::atomic_write;
use rgs_core::xml_util::{xml_escape, XmlNode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserRecord {
    pub username: String,
    #[serde(skip_serializing)]
    pub password_hash: String,
    pub enabled: bool,
    #[serde(default)]
    pub properties: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupRecord {
    pub name: String,
    pub enabled: bool,
    pub members: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleRecord {
    pub id: String,
    #[serde(default)]
    pub parent_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecurityConfig {
    pub role_service_name: String,
    pub password_scheme: PasswordScheme,
    pub remember_me_key: String,
    pub session_ttl_hours: i64,
    pub anonymous_enabled: bool,
    pub basic_auth_enabled: bool,
    pub form_auth_enabled: bool,
    pub authkey_enabled: bool,
    pub csrf_protection_enabled: bool,
    pub auth_keys: BTreeMap<String, String>, // token -> username
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            role_service_name: "default".to_string(),
            password_scheme: PasswordScheme::Digest1,
            remember_me_key: "rustgeoserver-remember-me-change-me".to_string(),
            session_ttl_hours: 24,
            anonymous_enabled: true,
            basic_auth_enabled: true,
            form_auth_enabled: true,
            authkey_enabled: true,
            csrf_protection_enabled: true,
            auth_keys: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct SecurityData {
    config: SecurityConfig,
    users: BTreeMap<String, UserRecord>,
    groups: BTreeMap<String, GroupRecord>,
    roles: BTreeMap<String, RoleRecord>,
    user_roles: BTreeMap<String, BTreeSet<String>>,
    group_roles: BTreeMap<String, BTreeSet<String>>,
    rules: AccessRules,
}

pub struct SecurityManager {
    data_dir: PathBuf,
    inner: RwLock<SecurityData>,
    cluster_token: RwLock<String>,
    pub sessions: SessionManager,
}

fn load_or_create_shared_secret(security_dir: &Path) -> String {
    if let Ok(env_secret) = std::env::var("RGS_SESSION_SECRET") {
        let trimmed = env_secret.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let secret_path = security_dir.join(".session_secret");
    if let Ok(existing) = fs::read_to_string(&secret_path) {
        let trimmed = existing.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let generated = uuid::Uuid::new_v4().simple().to_string() + &uuid::Uuid::new_v4().simple().to_string();
    // Atomic create_new ensures racing replicas never overwrite each other's shared secret.
    match fs::OpenOptions::new().write(true).create_new(true).open(&secret_path) {
        Ok(mut f) => {
            use std::io::Write;
            let _ = f.write_all(generated.as_bytes());
            generated
        }
        Err(_) => fs::read_to_string(&secret_path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(generated),
    }
}

impl SecurityManager {
    pub fn load_or_init(
        data_dir: impl AsRef<Path>,
        admin_user: &str,
        admin_password: &str,
    ) -> SecurityResult<Self> {
        let dir = data_dir.as_ref().join("security");
        fs::create_dir_all(dir.join("usergroup/default"))?;
        fs::create_dir_all(dir.join("role/default"))?;

        let shared_secret = load_or_create_shared_secret(&dir);
        let sessions = SessionManager::new(&shared_secret, 24);
        sessions.enable_shared_dir(dir.join(".sessions"));

        let mgr = Self {
            data_dir: dir,
            inner: RwLock::new(SecurityData::default()),
            cluster_token: RwLock::new(String::new()),
            sessions,
        };
        mgr.reload()?;

        // Bootstrap default admin user if registry is empty
        let empty = mgr.inner.read().users.is_empty();
        if empty {
            mgr.create_user(admin_user, admin_password, true)?;
            mgr.ensure_role("ADMIN", None)?;
            mgr.ensure_role("GROUP_ADMIN", None)?;
            mgr.ensure_role("ROLE_AUTHENTICATED", None)?;
            mgr.assign_role_to_user(admin_user, "ADMIN")?;
            mgr.save_rules(&AccessRules::default())?;
        }
        Ok(mgr)
    }

    pub fn cluster_rev_path(&self) -> PathBuf {
        self.data_dir.join(".rgs_security_rev")
    }

    pub fn disk_cluster_token(&self) -> Option<String> {
        fs::read_to_string(self.cluster_rev_path())
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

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

    pub fn sync_if_changed(&self) -> SecurityResult<bool> {
        if let Some(disk_tok) = self.disk_cluster_token() {
            if disk_tok != *self.cluster_token.read() {
                self.reload()?;
                self.sessions.clear_cache();
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn reload(&self) -> SecurityResult<()> {
        let seen_token = self.disk_cluster_token().unwrap_or_default();
        let mut data = SecurityData::default();

        // config.xml
        if let Ok(xml) = fs::read_to_string(self.data_dir.join("config.xml")) {
            if let Ok(node) = XmlNode::parse(&xml) {
                if let Some(rm) = node.child("rememberMeService") {
                    if let Some(k) = rm.child_text("key") {
                        data.config.remember_me_key = k.to_string();
                    }
                }
                if let Some(enc) = node.child_text("configPasswordEncrypterName") {
                    if enc.to_lowercase().contains("argon2") {
                        data.config.password_scheme = PasswordScheme::Argon2;
                    }
                }
            }
        }

        // users.xml
        let users_xml_path = self.data_dir.join("usergroup/default/users.xml");
        if let Ok(xml) = fs::read_to_string(&users_xml_path) {
            if let Ok(node) = XmlNode::parse(&xml) {
                if let Some(users_el) = node.child("users") {
                    for u in users_el.children_named("user") {
                        let name = u.attr("name").unwrap_or("").to_string();
                        if name.is_empty() { continue; }
                        let enabled = u.attr("enabled").map(|v| v != "false").unwrap_or(true);
                        let password_hash = u.attr("password").unwrap_or("").to_string();
                        let mut props = BTreeMap::new();
                        for p in u.children_named("property") {
                            if let Some(k) = p.attr("name") {
                                props.insert(k.to_string(), p.text.clone());
                            }
                        }
                        data.users.insert(name.clone(), UserRecord { username: name, password_hash, enabled, properties: props });
                    }
                }
                if let Some(groups_el) = node.child("groups") {
                    for g in groups_el.children_named("group") {
                        let name = g.attr("name").unwrap_or("").to_string();
                        if name.is_empty() { continue; }
                        let enabled = g.attr("enabled").map(|v| v != "false").unwrap_or(true);
                        let mut members = BTreeSet::new();
                        for m in g.children_named("member") {
                            if let Some(u) = m.attr("username") {
                                members.insert(u.to_string());
                            }
                        }
                        data.groups.insert(name.clone(), GroupRecord { name, enabled, members });
                    }
                }
            }
        }

        // roles.xml
        let roles_xml_path = self.data_dir.join("role/default/roles.xml");
        if let Ok(xml) = fs::read_to_string(&roles_xml_path) {
            if let Ok(node) = XmlNode::parse(&xml) {
                if let Some(rl) = node.child("roleList") {
                    for r in rl.children_named("role") {
                        if let Some(id) = r.attr("id") {
                            data.roles.insert(id.to_string(), RoleRecord {
                                id: id.to_string(),
                                parent_id: r.attr("parentID").map(|s| s.to_string()),
                            });
                        }
                    }
                }
                if let Some(ul) = node.child("userList") {
                    for ur in ul.children_named("userRoles") {
                        if let Some(uname) = ur.attr("username") {
                            let set = data.user_roles.entry(uname.to_string()).or_default();
                            for rr in ur.children_named("roleRef") {
                                if let Some(rid) = rr.attr("roleID") {
                                    set.insert(rid.to_string());
                                }
                            }
                        }
                    }
                }
                if let Some(gl) = node.child("groupList") {
                    for gr in gl.children_named("groupRoles") {
                        if let Some(gname) = gr.attr("groupname") {
                            let set = data.group_roles.entry(gname.to_string()).or_default();
                            for rr in gr.children_named("roleRef") {
                                if let Some(rid) = rr.attr("roleID") {
                                    set.insert(rid.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }

        // layers.properties / services.properties / rest.properties
        if let Ok(content) = fs::read_to_string(self.data_dir.join("layers.properties")) {
            let (mode, layers) = AccessRules::parse_layers_properties(&content);
            data.rules.mode = mode;
            if !layers.is_empty() {
                data.rules.layers = layers;
            }
        }
        if let Ok(content) = fs::read_to_string(self.data_dir.join("services.properties")) {
            data.rules.services = AccessRules::parse_services_properties(&content);
        }
        if let Ok(content) = fs::read_to_string(self.data_dir.join("rest.properties")) {
            let rest = AccessRules::parse_rest_properties(&content);
            if !rest.is_empty() {
                data.rules.rest = rest;
            }
        }

        // authkey.properties (optional)
        if let Ok(content) = fs::read_to_string(self.data_dir.join("authkey.properties")) {
            for line in content.lines() {
                let l = line.trim();
                if l.is_empty() || l.starts_with('#') { continue; }
                if let Some((k, u)) = l.split_once('=') {
                    data.config.auth_keys.insert(k.trim().to_string(), u.trim().to_string());
                }
            }
        }

        *self.inner.write() = data;
        *self.cluster_token.write() = seen_token;
        Ok(())
    }

    pub fn authenticate_credentials(&self, username: &str, password: &str) -> Option<AuthContext> {
        let guard = self.inner.read();
        let user = guard.users.get(username)?;
        if !user.enabled {
            return None;
        }
        if !verify_password(password, &user.password_hash) {
            return None;
        }
        let roles = resolve_roles_locked(&guard, username);
        Some(AuthContext {
            username: username.to_string(),
            roles,
            authenticated: true,
            method: AuthMethod::Basic,
            csrf_token: None,
        })
    }

    pub fn authenticate_request(
        &self,
        headers: &http::HeaderMap,
        authkey: Option<&str>,
    ) -> AuthContext {
        // 1. Session cookie
        if let Some(sid) = parse_cookie(headers, SESSION_COOKIE_NAME) {
            if let Some(sess) = self.sessions.get_session(&sid) {
                return AuthContext {
                    username: sess.username,
                    roles: sess.roles,
                    authenticated: true,
                    method: AuthMethod::Session,
                    csrf_token: Some(sess.csrf_token),
                };
            }
        }
        // 2. HTTP Basic Auth
        if let Some((user, pass)) = parse_basic_auth(headers) {
            if let Some(ctx) = self.authenticate_credentials(&user, &pass) {
                return ctx;
            }
        }
        // 3. AuthKey query param
        if let Some(key) = authkey {
            let guard = self.inner.read();
            if guard.config.authkey_enabled {
                if let Some(uname) = guard.config.auth_keys.get(key) {
                    if let Some(u) = guard.users.get(uname) {
                        if u.enabled {
                            return AuthContext {
                                username: uname.clone(),
                                roles: resolve_roles_locked(&guard, uname),
                                authenticated: true,
                                method: AuthMethod::AuthKey,
                                csrf_token: None,
                            };
                        }
                    }
                }
            }
        }
        // 4. Remember-Me cookie
        if let Some(tok) = parse_cookie(headers, REMEMBER_ME_COOKIE_NAME) {
            if let Some(uname) = self.sessions.verify_remember_me(&tok) {
                let guard = self.inner.read();
                if let Some(u) = guard.users.get(&uname) {
                    if u.enabled {
                        return AuthContext {
                            username: uname.clone(),
                            roles: resolve_roles_locked(&guard, &uname),
                            authenticated: true,
                            method: AuthMethod::RememberMe,
                            csrf_token: None,
                        };
                    }
                }
            }
        }
        AuthContext::anonymous()
    }

    pub fn roles_for_user(&self, username: &str) -> BTreeSet<String> {
        resolve_roles_locked(&self.inner.read(), username)
    }

    pub fn can_access_layer(&self, auth: &AuthContext, workspace: &str, layer: &str, op: &str) -> bool {
        self.inner.read().rules.can_access_layer(workspace, layer, op, &auth.roles)
    }

    pub fn can_access_service(&self, auth: &AuthContext, service: &str, method: &str) -> bool {
        self.inner.read().rules.can_access_service(service, method, &auth.roles)
    }

    pub fn can_access_rest(&self, auth: &AuthContext, path: &str, method: &str) -> bool {
        self.inner.read().rules.can_access_rest(path, method, &auth.roles)
    }

    pub fn catalog_mode(&self) -> CatalogMode {
        self.inner.read().rules.mode
    }

    // --- Admin Read/Write Operations ---

    pub fn list_users(&self) -> Vec<(UserRecord, BTreeSet<String>)> {
        let g = self.inner.read();
        g.users
            .values()
            .map(|u| (u.clone(), resolve_roles_locked(&g, &u.username)))
            .collect()
    }

    pub fn list_groups(&self) -> Vec<(GroupRecord, BTreeSet<String>)> {
        let g = self.inner.read();
        g.groups
            .values()
            .map(|gr| (gr.clone(), g.group_roles.get(&gr.name).cloned().unwrap_or_default()))
            .collect()
    }

    pub fn list_roles(&self) -> Vec<RoleRecord> {
        self.inner.read().roles.values().cloned().collect()
    }

    pub fn rules(&self) -> AccessRules {
        self.inner.read().rules.clone()
    }

    pub fn config(&self) -> SecurityConfig {
        self.inner.read().config.clone()
    }

    pub fn create_user(&self, username: &str, raw_password: &str, enabled: bool) -> SecurityResult<()> {
        if username.trim().is_empty() {
            return Err(SecurityError::InvalidInput("Username cannot be empty".into()));
        }
        let scheme = self.inner.read().config.password_scheme;
        let hash = encode_password(raw_password, scheme);
        {
            let mut g = self.inner.write();
            if g.users.contains_key(username) {
                return Err(SecurityError::AlreadyExists(format!("User '{username}'")));
            }
            g.users.insert(username.to_string(), UserRecord {
                username: username.to_string(),
                password_hash: hash,
                enabled,
                properties: BTreeMap::new(),
            });
        }
        self.persist_users_xml()
    }

    pub fn update_user(&self, username: &str, new_password: Option<&str>, enabled: bool) -> SecurityResult<()> {
        let scheme = self.inner.read().config.password_scheme;
        {
            let mut g = self.inner.write();
            let u = g
                .users
                .get_mut(username)
                .ok_or_else(|| SecurityError::NotFound(format!("User '{username}'")))?;
            u.enabled = enabled;
            if let Some(pw) = new_password {
                if !pw.is_empty() {
                    u.password_hash = encode_password(pw, scheme);
                }
            }
        }
        self.persist_users_xml()
    }

    pub fn delete_user(&self, username: &str) -> SecurityResult<()> {
        {
            let mut g = self.inner.write();
            if g.users.remove(username).is_none() {
                return Err(SecurityError::NotFound(format!("User '{username}'")));
            }
            g.user_roles.remove(username);
            for gr in g.groups.values_mut() {
                gr.members.remove(username);
            }
        }
        self.persist_users_xml()?;
        self.persist_roles_xml()
    }

    pub fn upsert_group(&self, name: &str, enabled: bool, members: BTreeSet<String>) -> SecurityResult<()> {
        {
            let mut g = self.inner.write();
            g.groups.insert(name.to_string(), GroupRecord {
                name: name.to_string(),
                enabled,
                members,
            });
        }
        self.persist_users_xml()
    }

    pub fn delete_group(&self, name: &str) -> SecurityResult<()> {
        {
            let mut g = self.inner.write();
            g.groups.remove(name);
            g.group_roles.remove(name);
        }
        self.persist_users_xml()?;
        self.persist_roles_xml()
    }

    pub fn ensure_role(&self, id: &str, parent_id: Option<String>) -> SecurityResult<()> {
        {
            let mut g = self.inner.write();
            g.roles.insert(id.to_string(), RoleRecord {
                id: id.to_string(),
                parent_id,
            });
        }
        self.persist_roles_xml()
    }

    pub fn delete_role(&self, id: &str) -> SecurityResult<()> {
        {
            let mut g = self.inner.write();
            g.roles.remove(id);
            for set in g.user_roles.values_mut() { set.remove(id); }
            for set in g.group_roles.values_mut() { set.remove(id); }
        }
        self.persist_roles_xml()
    }

    pub fn assign_role_to_user(&self, username: &str, role_id: &str) -> SecurityResult<()> {
        {
            let mut g = self.inner.write();
            if !g.roles.contains_key(role_id) {
                g.roles.insert(role_id.to_string(), RoleRecord { id: role_id.to_string(), parent_id: None });
            }
            g.user_roles.entry(username.to_string()).or_default().insert(role_id.to_string());
        }
        self.persist_roles_xml()
    }

    pub fn revoke_role_from_user(&self, username: &str, role_id: &str) -> SecurityResult<()> {
        {
            let mut g = self.inner.write();
            if let Some(set) = g.user_roles.get_mut(username) {
                set.remove(role_id);
            }
        }
        self.persist_roles_xml()
    }

    pub fn assign_role_to_group(&self, group: &str, role_id: &str) -> SecurityResult<()> {
        {
            let mut g = self.inner.write();
            g.group_roles.entry(group.to_string()).or_default().insert(role_id.to_string());
        }
        self.persist_roles_xml()
    }

    pub fn save_rules(&self, rules: &AccessRules) -> SecurityResult<()> {
        atomic_write(&self.data_dir.join("layers.properties"), rules.format_layers_properties().as_bytes())?;
        atomic_write(&self.data_dir.join("services.properties"), rules.format_services_properties().as_bytes())?;
        atomic_write(&self.data_dir.join("rest.properties"), rules.format_rest_properties().as_bytes())?;
        self.inner.write().rules = rules.clone();
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn upsert_layer_rule(&self, rule: LayerRule) -> SecurityResult<()> {
        let mut r = self.rules();
        r.layers.retain(|x| !(x.workspace == rule.workspace && x.layer == rule.layer && x.operation == rule.operation));
        r.layers.push(rule);
        self.save_rules(&r)
    }

    pub fn delete_layer_rule(&self, key: &str) -> SecurityResult<()> {
        let mut r = self.rules();
        r.layers.retain(|x| x.key() != key);
        self.save_rules(&r)
    }

    pub fn upsert_service_rule(&self, rule: ServiceRule) -> SecurityResult<()> {
        let mut r = self.rules();
        r.services.retain(|x| x.key() != rule.key());
        r.services.push(rule);
        self.save_rules(&r)
    }

    pub fn delete_service_rule(&self, key: &str) -> SecurityResult<()> {
        let mut r = self.rules();
        r.services.retain(|x| x.key() != key);
        self.save_rules(&r)
    }

    pub fn upsert_rest_rule(&self, rule: RestRule) -> SecurityResult<()> {
        let mut r = self.rules();
        r.rest.retain(|x| x.key() != rule.key());
        r.rest.push(rule);
        self.save_rules(&r)
    }

    pub fn delete_rest_rule(&self, key: &str) -> SecurityResult<()> {
        let mut r = self.rules();
        r.rest.retain(|x| x.key() != key);
        self.save_rules(&r)
    }

    pub fn add_auth_key(&self, username: &str, token: &str) -> SecurityResult<()> {
        let content = {
            let mut g = self.inner.write();
            g.config.auth_keys.insert(token.to_string(), username.to_string());
            g.config
                .auth_keys
                .iter()
                .map(|(k, u)| format!("{k}={u}\n"))
                .collect::<String>()
        };
        atomic_write(&self.data_dir.join("authkey.properties"), content.as_bytes())?;
        self.mark_cluster_dirty();
        Ok(())
    }

    pub fn save_config(&self, cfg: SecurityConfig) -> SecurityResult<()> {
        self.inner.write().config = cfg;
        Ok(())
    }

    fn persist_users_xml(&self) -> SecurityResult<()> {
        let g = self.inner.read();
        let mut out = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<userRegistry version=\"1.0\" xmlns=\"http://www.geoserver.org/security/users\">\n  <users>\n",
        );
        for u in g.users.values() {
            out.push_str(&format!(
                "    <user enabled=\"{}\" name=\"{}\" password=\"{}\"",
                u.enabled,
                xml_escape(&u.username),
                xml_escape(&u.password_hash)
            ));
            if u.properties.is_empty() {
                out.push_str("/>\n");
            } else {
                out.push_str(">\n");
                for (k, v) in &u.properties {
                    out.push_str(&format!("      <property name=\"{}\">{}</property>\n", xml_escape(k), xml_escape(v)));
                }
                out.push_str("    </user>\n");
            }
        }
        out.push_str("  </users>\n  <groups>\n");
        for gr in g.groups.values() {
            out.push_str(&format!(
                "    <group enabled=\"{}\" name=\"{}\">\n",
                gr.enabled,
                xml_escape(&gr.name)
            ));
            for m in &gr.members {
                out.push_str(&format!("      <member username=\"{}\"/>\n", xml_escape(m)));
            }
            out.push_str("    </group>\n");
        }
        out.push_str("  </groups>\n</userRegistry>\n");
        atomic_write(&self.data_dir.join("usergroup/default/users.xml"), out.as_bytes())?;
        self.mark_cluster_dirty();
        Ok(())
    }

    fn persist_roles_xml(&self) -> SecurityResult<()> {
        let g = self.inner.read();
        let mut out = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<roleRegistry version=\"1.0\" xmlns=\"http://www.geoserver.org/security/roles\">\n  <roleList>\n",
        );
        for r in g.roles.values() {
            match &r.parent_id {
                Some(p) => out.push_str(&format!(
                    "    <role id=\"{}\" parentID=\"{}\"/>\n",
                    xml_escape(&r.id),
                    xml_escape(p)
                )),
                None => out.push_str(&format!("    <role id=\"{}\"/>\n", xml_escape(&r.id))),
            }
        }
        out.push_str("  </roleList>\n  <userList>\n");
        for (uname, roles) in &g.user_roles {
            if roles.is_empty() { continue; }
            out.push_str(&format!("    <userRoles username=\"{}\">\n", xml_escape(uname)));
            for rid in roles {
                out.push_str(&format!("      <roleRef roleID=\"{}\"/>\n", xml_escape(rid)));
            }
            out.push_str("    </userRoles>\n");
        }
        out.push_str("  </userList>\n  <groupList>\n");
        for (gname, roles) in &g.group_roles {
            if roles.is_empty() { continue; }
            out.push_str(&format!("    <groupRoles groupname=\"{}\">\n", xml_escape(gname)));
            for rid in roles {
                out.push_str(&format!("      <roleRef roleID=\"{}\"/>\n", xml_escape(rid)));
            }
            out.push_str("    </groupRoles>\n");
        }
        out.push_str("  </groupList>\n</roleRegistry>\n");
        atomic_write(&self.data_dir.join("role/default/roles.xml"), out.as_bytes())?;
        self.mark_cluster_dirty();
        Ok(())
    }
}

fn resolve_roles_locked(data: &SecurityData, username: &str) -> BTreeSet<String> {
    let mut roles = BTreeSet::new();
    roles.insert("ROLE_AUTHENTICATED".to_string());
    if let Some(ur) = data.user_roles.get(username) {
        roles.extend(ur.iter().cloned());
    }
    for gr in data.groups.values() {
        if gr.enabled && gr.members.contains(username) {
            if let Some(gr_roles) = data.group_roles.get(&gr.name) {
                roles.extend(gr_roles.iter().cloned());
            }
        }
    }
    // Expand parent role inheritance
    let mut changed = true;
    while changed {
        changed = false;
        let current: Vec<String> = roles.iter().cloned().collect();
        for rid in current {
            if let Some(rec) = data.roles.get(&rid) {
                if let Some(parent) = &rec.parent_id {
                    if roles.insert(parent.clone()) {
                        changed = true;
                    }
                }
            }
        }
    }
    roles
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_security_manager_crud_and_rules() {
        let tmp = tempfile::tempdir().unwrap();
        let mgr = SecurityManager::load_or_init(tmp.path(), "admin", "geoserver").unwrap();
        let ctx = mgr.authenticate_credentials("admin", "geoserver").unwrap();
        assert!(ctx.is_admin());
        assert!(mgr.authenticate_credentials("admin", "bad").is_none());

        mgr.create_user("alice", "secret", true).unwrap();
        mgr.ensure_role("VIEWER", None).unwrap();
        mgr.assign_role_to_user("alice", "VIEWER").unwrap();
        mgr.upsert_layer_rule(LayerRule {
            workspace: "private".into(),
            layer: "*".into(),
            operation: "r".into(),
            roles: vec!["ADMIN".into()],
        })
        .unwrap();

        let alice = mgr.authenticate_credentials("alice", "secret").unwrap();
        assert!(mgr.can_access_layer(&alice, "topp", "states", "r"));
        assert!(!mgr.can_access_layer(&alice, "topp", "states", "w"));
        assert!(!mgr.can_access_layer(&alice, "private", "secret_layer", "r"));
        assert!(mgr.can_access_layer(&ctx, "private", "secret_layer", "r"));
        assert!(mgr.can_access_rest(&ctx, "/geoserver/rest/workspaces", "POST"));
        assert!(!mgr.can_access_rest(&alice, "/geoserver/rest/workspaces", "POST"));
    }

    #[test]
    fn test_loads_real_geoserver_security_dir() {
        let gs = Path::new("/home/geo/rustgeoserver/reference/geoserver/data/release");
        if gs.exists() {
            let mgr = SecurityManager::load_or_init(gs, "admin", "geoserver").unwrap();
            let admin = mgr.authenticate_credentials("admin", "geoserver").unwrap();
            assert!(admin.is_admin());
            assert!(admin.roles.contains("ADMIN"));
        }
    }
}
