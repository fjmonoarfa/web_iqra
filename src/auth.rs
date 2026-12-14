use crate::models::{GoogleOAuthConfig, SessionData};
use axum::http::HeaderMap;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use rand::RngCore;
use serde::Deserialize;
use sha2::Sha256;
use std::fs;
use std::path::Path;

type HmacSha256 = Hmac<Sha256>;

pub const SESSION_COOKIE_NAME: &str = "iqra_session";
pub const GUEST_COOKIE_NAME: &str = "iqra_profile";

pub fn load_or_create_secret_key(base_dir: &Path) -> Vec<u8> {
    if let Ok(k) = std::env::var("FLASK_SECRET_KEY") {
        if !k.trim().is_empty() {
            return k.into_bytes();
        }
    }
    let key_file = base_dir.join(".session_secret");
    if let Ok(existing) = fs::read_to_string(&key_file) {
        let trimmed = existing.trim();
        if !trimmed.is_empty() {
            return trimmed.as_bytes().to_vec();
        }
    }
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    let hex_key: String = buf.iter().map(|b| format!("{:02x}", b)).collect();
    let _ = fs::write(&key_file, &hex_key);
    hex_key.into_bytes()
}

pub fn encode_session(secret: &[u8], data: &SessionData) -> String {
    let json = serde_json::to_vec(data).unwrap_or_default();
    let payload = URL_SAFE_NO_PAD.encode(json);
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC key");
    mac.update(payload.as_bytes());
    let sig = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    format!("{}.{}", payload, sig)
}

pub fn decode_session(secret: &[u8], cookie_val: &str) -> SessionData {
    let Some((payload, sig)) = cookie_val.split_once('.') else {
        return SessionData::default();
    };
    let Ok(sig_bytes) = URL_SAFE_NO_PAD.decode(sig) else {
        return SessionData::default();
    };
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC key");
    mac.update(payload.as_bytes());
    if mac.verify_slice(&sig_bytes).is_err() {
        return SessionData::default();
    }
    let Ok(raw) = URL_SAFE_NO_PAD.decode(payload) else {
        return SessionData::default();
    };
    serde_json::from_slice(&raw).unwrap_or_default()
}

pub fn parse_cookies(headers: &HeaderMap) -> std::collections::HashMap<String, String> {
    let mut map = std::collections::HashMap::new();
    for hv in headers.get_all(axum::http::header::COOKIE) {
        if let Ok(raw) = hv.to_str() {
            for part in raw.split(';') {
                if let Some((k, v)) = part.trim().split_once('=') {
                    map.insert(k.trim().to_string(), v.trim().to_string());
                }
            }
        }
    }
    map
}

#[derive(Deserialize)]
struct RawOAuthInner {
    client_id: Option<String>,
    client_secret: Option<String>,
    auth_uri: Option<String>,
    token_uri: Option<String>,
    redirect_uris: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct RawOAuthFile {
    web: Option<RawOAuthInner>,
    installed: Option<RawOAuthInner>,
}

pub fn load_google_oauth_config(base_dir: &Path) -> Option<GoogleOAuthConfig> {
    if let (Ok(id), Ok(secret)) = (
        std::env::var("GOOGLE_CLIENT_ID"),
        std::env::var("GOOGLE_CLIENT_SECRET"),
    ) {
        if !id.is_empty() && !secret.is_empty() {
            let redirect_uris = std::env::var("GOOGLE_REDIRECT_URI")
                .ok()
                .filter(|s| !s.is_empty())
                .into_iter()
                .collect();
            return Some(GoogleOAuthConfig {
                client_id: id,
                client_secret: secret,
                auth_uri: "https://accounts.google.com/o/oauth2/auth".to_string(),
                token_uri: "https://oauth2.googleapis.com/token".to_string(),
                redirect_uris,
            });
        }
    }

    let explicit_file = std::env::var("GOOGLE_CLIENT_SECRETS_FILE").ok();
    let candidate = if let Some(p) = explicit_file {
        Some(Path::new(&p).to_path_buf())
    } else {
        fs::read_dir(base_dir).ok().and_then(|rd| {
            let mut matches: Vec<_> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.starts_with("client_secret_") && n.ends_with(".json"))
                        .unwrap_or(false)
                })
                .collect();
            matches.sort();
            matches.into_iter().next()
        })
    };

    let path = candidate?;
    let raw_str = fs::read_to_string(path).ok()?;
    let parsed: RawOAuthFile = serde_json::from_str(&raw_str).ok()?;
    let inner = parsed.web.or(parsed.installed)?;
    let client_id = inner.client_id?;
    let client_secret = inner.client_secret?;

    Some(GoogleOAuthConfig {
        client_id,
        client_secret,
        auth_uri: inner
            .auth_uri
            .unwrap_or_else(|| "https://accounts.google.com/o/oauth2/auth".to_string()),
        token_uri: inner
            .token_uri
            .unwrap_or_else(|| "https://oauth2.googleapis.com/token".to_string()),
        redirect_uris: inner.redirect_uris.unwrap_or_default(),
    })
}

pub fn resolve_google_redirect_uri(cfg: Option<&GoogleOAuthConfig>, headers: &HeaderMap) -> (String, bool) {
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("http")
        .split(',')
        .next()
        .unwrap_or("http")
        .trim();

    let host = headers
        .get("x-forwarded-host")
        .or_else(|| headers.get(axum::http::header::HOST))
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost:9090")
        .split(',')
        .next()
        .unwrap_or("localhost:9090")
        .trim();

    let root_uri = format!("{}://{}", proto, host);
    let callback_uri = format!("{}/auth/google/callback", root_uri);

    let Some(c) = cfg else {
        return (callback_uri, true);
    };
    if c.redirect_uris.is_empty() {
        return (callback_uri, true);
    }

    let registered: Vec<String> = c
        .redirect_uris
        .iter()
        .map(|u| u.trim_end_matches('/').to_string())
        .collect();

    if registered.contains(&callback_uri) {
        return (callback_uri, true);
    }
    if registered.contains(&root_uri) {
        return (root_uri, true);
    }
    (callback_uri, false)
}
