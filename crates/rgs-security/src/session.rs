use chrono::{DateTime, Duration, Utc};
use dashmap::DashMap;
use hmac::{Hmac, Mac};
use parking_lot::RwLock;
use rand::RngCore;
use rgs_core::catalog::atomic_write;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

pub const SESSION_COOKIE_NAME: &str = "RGS_SESSION";
pub const REMEMBER_ME_COOKIE_NAME: &str = "RGS_REMEMBER_ME";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthMethod {
    Anonymous,
    Basic,
    Session,
    RememberMe,
    AuthKey,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthContext {
    pub username: String,
    pub roles: BTreeSet<String>,
    pub authenticated: bool,
    pub method: AuthMethod,
    pub csrf_token: Option<String>,
}

impl AuthContext {
    pub fn anonymous() -> Self {
        let mut roles = BTreeSet::new();
        roles.insert("ROLE_ANONYMOUS".to_string());
        Self {
            username: "anonymous".to_string(),
            roles,
            authenticated: false,
            method: AuthMethod::Anonymous,
            csrf_token: None,
        }
    }

    pub fn is_admin(&self) -> bool {
        self.roles.contains("ADMIN") || self.roles.contains("ROLE_ADMINISTRATOR")
    }

    pub fn has_role(&self, role: &str) -> bool {
        self.is_admin() || self.roles.contains(role)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub username: String,
    pub roles: BTreeSet<String>,
    pub csrf_token: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

pub struct SessionManager {
    sessions: DashMap<String, SessionInfo>,
    remember_secret: RwLock<[u8; 32]>,
    shared_dir: RwLock<Option<PathBuf>>,
    ttl_hours: i64,
}

fn is_valid_session_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

impl SessionManager {
    pub fn new(remember_key: &str, ttl_hours: i64) -> Self {
        Self {
            sessions: DashMap::new(),
            remember_secret: RwLock::new(derive_secret(remember_key)),
            shared_dir: RwLock::new(None),
            ttl_hours: ttl_hours.max(1),
        }
    }

    pub fn set_secret(&self, remember_key: &str) {
        *self.remember_secret.write() = derive_secret(remember_key);
    }

    pub fn enable_shared_dir(&self, dir: PathBuf) {
        let _ = fs::create_dir_all(&dir);
        *self.shared_dir.write() = Some(dir);
    }

    pub fn clear_cache(&self) {
        self.sessions.clear();
    }

    fn session_file(&self, id: &str) -> Option<PathBuf> {
        if !is_valid_session_id(id) {
            return None;
        }
        self.shared_dir.read().as_ref().map(|d| d.join(format!("{id}.json")))
    }

    pub fn create_session(&self, username: &str, roles: BTreeSet<String>) -> SessionInfo {
        let mut id_bytes = [0u8; 32];
        let mut csrf_bytes = [0u8; 24];
        rand::thread_rng().fill_bytes(&mut id_bytes);
        rand::thread_rng().fill_bytes(&mut csrf_bytes);
        let now = Utc::now();
        let info = SessionInfo {
            id: hex::encode(id_bytes),
            username: username.to_string(),
            roles,
            csrf_token: hex::encode(csrf_bytes),
            created_at: now,
            expires_at: now + Duration::hours(self.ttl_hours),
        };
        if let Some(path) = self.session_file(&info.id) {
            if let Ok(bytes) = serde_json::to_vec(&info) {
                let _ = atomic_write(&path, &bytes);
            }
        }
        self.sessions.insert(info.id.clone(), info.clone());
        info
    }

    pub fn get_session(&self, id: &str) -> Option<SessionInfo> {
        if !is_valid_session_id(id) {
            return None;
        }
        let shared_path = self.session_file(id);
        if let Some(entry) = self.sessions.get(id) {
            let info = entry.clone();
            drop(entry);
            if info.expires_at < Utc::now() {
                self.destroy_session(id);
                return None;
            }
            // Honor logouts issued on sibling containers immediately.
            if let Some(ref p) = shared_path {
                if !p.exists() {
                    self.sessions.remove(id);
                    return None;
                }
            }
            return Some(info);
        }
        if let Some(ref p) = shared_path {
            if let Ok(bytes) = fs::read(p) {
                if let Ok(info) = serde_json::from_slice::<SessionInfo>(&bytes) {
                    if info.expires_at >= Utc::now() {
                        self.sessions.insert(info.id.clone(), info.clone());
                        return Some(info);
                    }
                    let _ = fs::remove_file(p);
                }
            }
        }
        None
    }

    pub fn destroy_session(&self, id: &str) {
        self.sessions.remove(id);
        if let Some(path) = self.session_file(id) {
            let _ = fs::remove_file(path);
        }
    }

    pub fn active_count(&self) -> usize {
        let now = Utc::now();
        self.sessions.retain(|_, v| v.expires_at >= now);
        if let Some(ref dir) = *self.shared_dir.read() {
            if let Ok(rd) = fs::read_dir(dir) {
                let mut count = 0usize;
                for ent in rd.flatten() {
                    let p = ent.path();
                    if p.extension().and_then(|e| e.to_str()) == Some("json") {
                        if let Ok(raw) = fs::read(&p) {
                            if let Ok(info) = serde_json::from_slice::<SessionInfo>(&raw) {
                                if info.expires_at >= now {
                                    count += 1;
                                } else {
                                    let _ = fs::remove_file(&p);
                                }
                            }
                        }
                    }
                }
                return count;
            }
        }
        self.sessions.len()
    }

    pub fn issue_remember_me(&self, username: &str, days: i64) -> String {
        let exp = (Utc::now() + Duration::days(days)).timestamp();
        let payload = format!("{username}:{exp}");
        let secret = *self.remember_secret.read();
        let mut mac = Hmac::<Sha256>::new_from_slice(&secret).expect("hmac key");
        mac.update(payload.as_bytes());
        let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        format!("{}:{exp}:{sig}", URL_SAFE_NO_PAD.encode(username.as_bytes()))
    }

    pub fn verify_remember_me(&self, token: &str) -> Option<String> {
        let parts: Vec<&str> = token.split(':').collect();
        if parts.len() != 3 {
            return None;
        }
        let username = String::from_utf8(URL_SAFE_NO_PAD.decode(parts[0]).ok()?).ok()?;
        let exp: i64 = parts[1].parse().ok()?;
        if exp < Utc::now().timestamp() {
            return None;
        }
        let payload = format!("{username}:{exp}");
        let secret = *self.remember_secret.read();
        let mut mac = Hmac::<Sha256>::new_from_slice(&secret).ok()?;
        mac.update(payload.as_bytes());
        let expected_sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        use subtle::ConstantTimeEq;
        if bool::from(expected_sig.as_bytes().ct_eq(parts[2].as_bytes())) {
            Some(username)
        } else {
            None
        }
    }
}

fn derive_secret(key: &str) -> [u8; 32] {
    use sha2::Digest;
    let digest = Sha256::digest(key.as_bytes());
    let mut secret = [0u8; 32];
    secret.copy_from_slice(&digest);
    secret
}

pub fn parse_cookie(headers: &http::HeaderMap, name: &str) -> Option<String> {
    for val in headers.get_all(http::header::COOKIE) {
        let Ok(s) = val.to_str() else { continue };
        for part in s.split(';') {
            let Some((k, v)) = part.trim().split_once('=') else { continue };
            if k.trim() == name {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

pub fn parse_basic_auth(headers: &http::HeaderMap) -> Option<(String, String)> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let val = headers.get(http::header::AUTHORIZATION)?.to_str().ok()?;
    let b64 = val
        .strip_prefix("Basic ")
        .or_else(|| val.strip_prefix("basic "))?;
    let decoded = String::from_utf8(STANDARD.decode(b64.trim()).ok()?).ok()?;
    let (user, pass) = decoded.split_once(':')?;
    Some((user.to_string(), pass.to_string()))
}
