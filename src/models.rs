use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JilidMeta {
    pub jilid: i32,
    pub judul: String,
    pub subjudul: String,
    pub warna: String,
    pub warna_soft: String,
    pub deskripsi: String,
    pub total_halaman: i32,
    pub default_catatan_bawah: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Instruction {
    pub teks_arab: String,
    pub latin: String,
    pub catatan_guru: String,
    pub tts: String,
    pub audio_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlockItem {
    pub id: String,
    pub ar: String,
    pub latin: String,
    pub tts: String,
    pub audio: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageData {
    pub id: String,
    pub jilid: i32,
    pub halaman: i32,
    pub judul_materi: String,
    pub instruksi: Instruction,
    pub layout_kolom: i32,
    pub baris: Vec<Vec<BlockItem>>,
    pub catatan_bawah: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JilidFile {
    pub meta: JilidMeta,
    pub halaman: Vec<PageData>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MakhrajItem {
    pub huruf: String,
    pub nama: String,
    pub bunyi: String,
    pub makhraj: String,
    pub catatan: String,
    pub contoh: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserSettings {
    pub theme: String,
    pub font_scale: i32,
    pub interaction_mode: String,
    pub audio_speed: String,
    pub audio_style: String,
    pub show_latin: bool,
    pub last_jilid: i32,
    pub last_halaman: i32,
    pub seen_tribute: bool,
}

impl Default for UserSettings {
    fn default() -> Self {
        Self {
            theme: "cream".to_string(),
            font_scale: 2,
            interaction_mode: "audio".to_string(),
            audio_speed: "1.0".to_string(),
            audio_style: "id_male".to_string(),
            show_latin: false,
            last_jilid: 1,
            last_halaman: 1,
            seen_tribute: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageProgress {
    pub status: String,
    pub note: String,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepeatRow {
    pub jilid: i32,
    pub halaman: i32,
    pub status: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AllSummary {
    pub lulus_per_jilid: HashMap<i32, i32>,
    pub total_lulus: i32,
    pub repeat_pages: Vec<RepeatRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LearningHistoryEvent {
    pub id: i64,
    pub jilid: i32,
    pub halaman: i32,
    pub action: String,
    pub detail: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LearningHistorySummary {
    pub events: Vec<LearningHistoryEvent>,
    pub total_events: i64,
    pub active_days: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnrichedHistoryEvent {
    pub id: i64,
    pub jilid: i32,
    pub halaman: i32,
    pub action: String,
    pub action_label: String,
    pub detail: String,
    pub created_at: String,
    pub warna: String,
    pub judul_materi: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnrichedHistorySummary {
    pub events: Vec<EnrichedHistoryEvent>,
    pub total_events: i64,
    pub active_days: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct JilidCardView {
    pub jilid: i32,
    pub judul: String,
    pub subjudul: String,
    pub warna: String,
    pub deskripsi: String,
    pub total_halaman: i32,
    pub lulus_count: i32,
    pub progress_pct: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageTileView {
    pub halaman: i32,
    pub judul: String,
    pub status: String,
    pub is_current: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepeatItemView {
    pub jilid: i32,
    pub halaman: i32,
    pub warna: String,
    pub judul_jilid: String,
    pub judul_materi: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionUser {
    pub sub: String,
    pub email: String,
    pub name: String,
    pub picture: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SessionData {
    pub user: Option<SessionUser>,
    pub oauth_state: Option<String>,
    pub oauth_redirect_uri: Option<String>,
}

#[derive(Debug, Clone)]
pub struct GoogleOAuthConfig {
    pub client_id: String,
    pub client_secret: String,
    pub auth_uri: String,
    pub token_uri: String,
    pub redirect_uris: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncUserRow {
    pub google_sub: String,
    pub email: String,
    pub name: String,
    pub picture: String,
    pub created_at: String,
    pub last_login_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncSettingRow {
    pub profile_id: String,
    pub key: String,
    pub value: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncProgressRow {
    pub profile_id: String,
    pub jilid: i32,
    pub halaman: i32,
    pub status: String,
    pub note: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncFlagRow {
    pub profile_id: String,
    pub jilid: i32,
    pub halaman: i32,
    pub block_id: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncHistoryRow {
    pub profile_id: String,
    pub jilid: i32,
    pub halaman: i32,
    pub action: String,
    pub detail: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyncPayload {
    pub server_time: String,
    pub users: Vec<SyncUserRow>,
    pub user_settings: Vec<SyncSettingRow>,
    pub page_progress: Vec<SyncProgressRow>,
    pub flagged_blocks: Vec<SyncFlagRow>,
    pub learning_history: Vec<SyncHistoryRow>,
    #[serde(default)]
    pub audio_files: Vec<String>,
}
