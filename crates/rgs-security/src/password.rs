use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use unicode_normalization::UnicodeNormalization;

const DIGEST1_ITERATIONS: usize = 100_000;
const DIGEST1_SALT_LEN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PasswordScheme {
    /// GeoServer-compatible Jasypt SHA-256 iterated salted digest (`digest1:...`).
    #[default]
    Digest1,
    /// Modern memory-hard Argon2id hash (`argon2:...`).
    Argon2,
    /// Plaintext (not recommended; only for compatibility with existing configs).
    Plain,
}

impl PasswordScheme {
    pub fn as_str(&self) -> &'static str {
        match self {
            PasswordScheme::Digest1 => "digest1",
            PasswordScheme::Argon2 => "argon2",
            PasswordScheme::Plain => "plain",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "argon2" | "argon2id" => PasswordScheme::Argon2,
            "plain" => PasswordScheme::Plain,
            _ => PasswordScheme::Digest1,
        }
    }
}

/// Encodes a raw password using the requested scheme.
pub fn encode_password(raw: &str, scheme: PasswordScheme) -> String {
    match scheme {
        PasswordScheme::Digest1 => encode_digest1(raw),
        PasswordScheme::Argon2 => {
            let salt = SaltString::generate(&mut OsRng);
            let hash = Argon2::default()
                .hash_password(raw.as_bytes(), &salt)
                .map(|h| h.to_string())
                .unwrap_or_else(|_| encode_digest1(raw));
            format!("argon2:{hash}")
        }
        PasswordScheme::Plain => format!("plain:{raw}"),
    }
}

/// Exact match for GeoServer's `LegacyPasswordByteDigester` (`digest1:`).
pub fn encode_digest1(raw: &str) -> String {
    let normalized: String = raw.nfc().collect();
    let mut salt = [0u8; DIGEST1_SALT_LEN];
    rand::thread_rng().fill_bytes(&mut salt);
    let hash = compute_digest1(&salt, normalized.as_bytes());
    let mut combined = Vec::with_capacity(DIGEST1_SALT_LEN + hash.len());
    combined.extend_from_slice(&salt);
    combined.extend_from_slice(&hash);
    format!("digest1:{}", B64.encode(combined))
}

fn compute_digest1(salt: &[u8], password: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(salt);
    hasher.update(password);
    let mut res: [u8; 32] = hasher.finalize().into();
    for _ in 1..DIGEST1_ITERATIONS {
        let mut h = Sha256::new();
        h.update(res);
        res = h.finalize().into();
    }
    res
}

/// Verifies a raw password against GeoServer (`digest1:`, `plain:`, `empty:`) or `argon2:` encoded strings.
pub fn verify_password(raw: &str, encoded: &str) -> bool {
    if let Some(rest) = encoded.strip_prefix("digest1:") {
        let Ok(decoded) = B64.decode(rest.trim()) else {
            return false;
        };
        if decoded.len() <= DIGEST1_SALT_LEN {
            return false;
        }
        let (salt, expected) = decoded.split_at(DIGEST1_SALT_LEN);
        let normalized: String = raw.nfc().collect();
        let actual = compute_digest1(salt, normalized.as_bytes());
        return bool::from(expected.ct_eq(&actual));
    }
    if let Some(rest) = encoded.strip_prefix("argon2:") {
        let Ok(parsed) = PasswordHash::new(rest.trim()) else {
            return false;
        };
        return Argon2::default()
            .verify_password(raw.as_bytes(), &parsed)
            .is_ok();
    }
    if let Some(rest) = encoded.strip_prefix("plain:") {
        return bool::from(rest.as_bytes().ct_eq(raw.as_bytes()));
    }
    if let Some(_rest) = encoded.strip_prefix("empty:") {
        return raw.is_empty();
    }
    // Fallback for bare PHC argon2 strings
    if encoded.starts_with("$argon2") {
        if let Ok(parsed) = PasswordHash::new(encoded) {
            return Argon2::default()
                .verify_password(raw.as_bytes(), &parsed)
                .is_ok();
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_digest1_roundtrip_and_geoserver_vector() {
        let enc = encode_password("geoserver", PasswordScheme::Digest1);
        assert!(enc.starts_with("digest1:"));
        assert!(verify_password("geoserver", &enc));
        assert!(!verify_password("wrong", &enc));

        // Actual vector from GeoServer's GeoserverPasswordEncoderTest.java & release users.xml!
        // `reference/geoserver/data/release/security/usergroup/default/users.xml` -> admin:geoserver
        let gs_default_admin =
            "digest1:D9miJH/hVgfxZJscMafEtbtliG0ROxhLfsznyWfG38X2pda2JOSV4POi55PQI4tw";
        assert!(verify_password("geoserver", gs_default_admin));
        assert!(!verify_password("geoserver2", gs_default_admin));
    }

    #[test]
    fn test_argon2_roundtrip() {
        let enc = encode_password("S3cur3!Pass", PasswordScheme::Argon2);
        assert!(enc.starts_with("argon2:"));
        assert!(verify_password("S3cur3!Pass", &enc));
        assert!(!verify_password("wrong", &enc));
    }

    #[test]
    fn test_plain_roundtrip() {
        let enc = encode_password("abc", PasswordScheme::Plain);
        assert!(verify_password("abc", &enc));
        assert!(!verify_password("abcd", &enc));
    }
}
