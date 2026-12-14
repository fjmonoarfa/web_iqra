use std::path::{Path, PathBuf};
use tokio::fs;

pub const DEFAULT_STYLE: &str = "id_male";

pub fn normalize_style(style: Option<&str>) -> String {
    match style {
        Some("id_male") => "id_male".to_string(),
        Some("id_female") => "id_female".to_string(),
        Some("ar_qari") => "ar_qari".to_string(),
        _ => DEFAULT_STYLE.to_string(),
    }
}

fn expand_long_vowel(token: &str, ch: char) -> String {
    let mut out = String::with_capacity(token.len() + 4);
    let mut chars = token.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ch && chars.peek() == Some(&ch) {
            while chars.peek() == Some(&ch) {
                chars.next();
            }
            out.push(ch);
            out.push(ch);
            out.push(ch);
        } else {
            out.push(c);
        }
    }
    out
}

pub fn to_indonesian_phonetic(latin: &str) -> String {
    let trimmed = latin.trim().to_lowercase();
    if trimmed.is_empty() {
        return String::new();
    }

    let mut text = if trimmed.contains('=') {
        let parts: Vec<&str> = trimmed
            .split('=')
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() == 2 && parts[0] == parts[1] {
            parts[0].to_string()
        } else {
            parts.join(", ")
        }
    } else {
        trimmed
    };

    text = text
        .replace('○', "")
        .replace('۝', "")
        .replace("....", ", ")
        .replace("...", ", ")
        .replace("..", ", ")
        .replace('-', ", ")
        .replace(['(', ')'], " ")
        .replace('\'', "");

    for v in ['a', 'i', 'u', 'o'] {
        text = expand_long_vowel(&text, v);
    }

    let tokens: Vec<String> = text
        .split_whitespace()
        .map(|t| t.trim_matches(',').to_string())
        .filter(|t| !t.is_empty())
        .collect();

    tokens.join(", ")
}

pub fn audio_cache_path(base_dir: &Path, jilid: i32, halaman: i32, block_id: &str, style: &str) -> PathBuf {
    let safe_style = normalize_style(Some(style));
    let safe_block: String = block_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    base_dir
        .join("static")
        .join("audio")
        .join(format!("j{}", jilid))
        .join(format!("h{:02}_{}_{}.mp3", halaman, safe_block, safe_style))
}

pub fn makhraj_cache_path(base_dir: &Path, idx: usize, style: &str) -> PathBuf {
    let safe_style = normalize_style(Some(style));
    base_dir
        .join("static")
        .join("audio")
        .join("makhraj")
        .join(format!("letter_{:02}_{}.mp3", idx, safe_style))
}

pub async fn ensure_audio_file(
    client: &reqwest::Client,
    text: &str,
    target_path: &Path,
    style: &str,
) -> Option<Vec<u8>> {
    if let Ok(bytes) = fs::read(target_path).await {
        if bytes.len() > 200 {
            return Some(bytes);
        }
    }

    let clean_text = text.trim();
    if clean_text.is_empty() {
        return None;
    }

    if let Some(parent) = target_path.parent() {
        let _ = fs::create_dir_all(parent).await;
    }

    let tl = if normalize_style(Some(style)) == "ar_qari" {
        "ar"
    } else {
        "id"
    };

    let mut url = url::Url::parse("https://translate.google.com/translate_tts").ok()?;
    url.query_pairs_mut()
        .append_pair("ie", "UTF-8")
        .append_pair("client", "tw-ob")
        .append_pair("tl", tl)
        .append_pair("q", clean_text);

    let resp = client
        .get(url)
        .header("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36")
        .send()
        .await
        .ok()?;

    if !resp.status().is_success() {
        return None;
    }

    let bytes = resp.bytes().await.ok()?.to_vec();
    if bytes.len() < 200 {
        return None;
    }

    let tmp_path = target_path.with_extension("mp3.tmp");
    if fs::write(&tmp_path, &bytes).await.is_ok() {
        let _ = fs::rename(&tmp_path, target_path).await;
    }
    Some(bytes)
}
