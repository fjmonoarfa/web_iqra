use crate::audio;
use crate::auth::{
    decode_session, encode_session, parse_cookies, resolve_google_redirect_uri,
    GUEST_COOKIE_NAME, SESSION_COOKIE_NAME,
};
use crate::db::Database;
use crate::models::{
    EnrichedHistoryEvent, EnrichedHistorySummary, GoogleOAuthConfig, JilidCardView, JilidFile,
    JilidMeta, MakhrajItem, PageData, PageTileView, RepeatItemView, SessionData, SessionUser,
    SyncPayload, UserSettings,
};
use axum::extract::{Form, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Json, Redirect, Response};
use rand::RngCore;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tera::{Context, Tera};

pub struct AppState {
    pub base_dir: PathBuf,
    pub db: Database,
    pub tera: Tera,
    pub jilids: HashMap<i32, JilidFile>,
    pub makhraj: Vec<MakhrajItem>,
    pub http_client: reqwest::Client,
    pub session_secret: Vec<u8>,
    pub oauth_config: Option<GoogleOAuthConfig>,
    pub sync_token: Option<String>,
}

pub type SharedState = Arc<AppState>;

struct HxRequest {
    is_htmx: bool,
    target: String,
}

fn extract_hx(headers: &HeaderMap) -> HxRequest {
    let is_htmx = headers
        .get("hx-request")
        .and_then(|v| v.to_str().ok())
        .map(|s| s == "true")
        .unwrap_or(false);
    let target = headers
        .get("hx-target")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    HxRequest { is_htmx, target }
}

fn with_htmx_headers(mut resp: Response) -> Response {
    let headers = resp.headers_mut();
    headers.insert("Vary", HeaderValue::from_static("HX-Request, HX-Target"));
    headers.insert(
        "Cache-Control",
        HeaderValue::from_static("no-cache, no-store, must-revalidate, max-age=0"),
    );
    resp
}

fn generate_csrf_token() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{:02x}", b)).collect()
}

fn html_escape_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn get_guest_profile_id(headers: &HeaderMap) -> String {
    let cookies = parse_cookies(headers);
    cookies
        .get(GUEST_COOKIE_NAME)
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| "default".to_string())
}

fn get_session(state: &AppState, headers: &HeaderMap) -> SessionData {
    let cookies = parse_cookies(headers);
    cookies
        .get(SESSION_COOKIE_NAME)
        .map(|v| decode_session(&state.session_secret, v))
        .unwrap_or_default()
}

fn get_profile_id(state: &AppState, headers: &HeaderMap) -> (String, SessionData) {
    let sess = get_session(state, headers);
    if let Some(ref u) = sess.user {
        if !u.sub.is_empty() {
            return (format!("google:{}", u.sub), sess);
        }
    }
    (get_guest_profile_id(headers), sess)
}

fn inject_auth_context(ctx: &mut Context, state: &AppState, headers: &HeaderMap, sess: &SessionData) {
    let (_, is_registered) = resolve_google_redirect_uri(state.oauth_config.as_ref(), headers);
    ctx.insert("current_user", &sess.user);
    let first_name = sess
        .user
        .as_ref()
        .and_then(|u| u.name.split_whitespace().next())
        .unwrap_or("")
        .to_string();
    ctx.insert("current_user_first_name", &first_name);
    ctx.insert("google_oauth_enabled", &state.oauth_config.is_some());
    ctx.insert("google_redirect_registered", &is_registered);
    let reg_uris: Vec<String> = state
        .oauth_config
        .as_ref()
        .map(|c| c.redirect_uris.clone())
        .unwrap_or_default();
    ctx.insert("google_registered_uris", &reg_uris);
}

fn render_html(state: &AppState, template: &str, ctx: &Context) -> Response {
    match state.tera.render(template, ctx) {
        Ok(html) => with_htmx_headers(Html(html).into_response()),
        Err(e) => {
            tracing::error!("Template error ({}): {:?}", template, e);
            (StatusCode::INTERNAL_SERVER_ERROR, format!("Template error: {}", e)).into_response()
        }
    }
}

fn render_dual_layer<F>(
    state: &AppState,
    headers: &HeaderMap,
    profile_id: &str,
    shell_url: &str,
    page_title: &str,
    content_template: &str,
    show_initial_tribute: bool,
    build_ctx: F,
) -> Response
where
    F: FnOnce() -> Option<Context>,
{
    let hx = extract_hx(headers);
    if !hx.is_htmx {
        let settings = state.db.get_settings(profile_id);
        let mut ctx = Context::new();
        ctx.insert("settings", &settings);
        ctx.insert("shell_url", shell_url);
        ctx.insert("page_title", page_title);
        ctx.insert("csrf_token", &generate_csrf_token());
        return render_html(state, "index.html", &ctx);
    }

    let Some(ctx) = build_ctx() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let active_content = match state.tera.render(content_template, &ctx) {
        Ok(html) => html,
        Err(e) => {
            tracing::error!("Template error ({}): {:?}", content_template, e);
            return (StatusCode::INTERNAL_SERVER_ERROR, format!("Template error: {}", e))
                .into_response();
        }
    };

    if hx.target == "app-shell" {
        let mut shell_ctx = Context::new();
        shell_ctx.insert("active_content", &active_content);
        shell_ctx.insert("show_initial_tribute", &show_initial_tribute);
        shell_ctx.insert("page_title", page_title);
        render_html(state, "shell.html", &shell_ctx)
    } else {
        let mut body = format!("<title>{}</title>\n", html_escape_text(page_title));
        body.push_str(&active_content);
        with_htmx_headers(Html(body).into_response())
    }
}

fn hx_response(html: String, triggers: Option<serde_json::Value>) -> Response {
    let mut resp = with_htmx_headers(Html(html).into_response());
    if let Some(t) = triggers {
        if let Ok(hv) = HeaderValue::from_str(&t.to_string()) {
            resp.headers_mut().insert("HX-Trigger", hv);
        }
    }
    resp
}

fn action_label(action: &str) -> &'static str {
    match action {
        "read" => "Membaca Halaman",
        "lulus" => "Ditandai Lulus ✓",
        "repeat" => "Perlu Latihan Ulang ↻",
        "learning" => "Sedang Dipelajari",
        "note" => "Catatan Evaluasi",
        _ => "Aktivitas",
    }
}

fn enrich_history(state: &AppState, raw: crate::models::LearningHistorySummary) -> EnrichedHistorySummary {
    let mut events = Vec::with_capacity(raw.events.len());
    for ev in raw.events {
        if let Some(jf) = state.jilids.get(&ev.jilid) {
            if let Some(page) = jf.halaman.get((ev.halaman - 1).max(0) as usize) {
                events.push(EnrichedHistoryEvent {
                    id: ev.id,
                    jilid: ev.jilid,
                    halaman: ev.halaman,
                    action_label: action_label(&ev.action).to_string(),
                    action: ev.action,
                    detail: ev.detail,
                    created_at: ev.created_at,
                    warna: jf.meta.warna.clone(),
                    judul_materi: page.judul_materi.clone(),
                });
            }
        }
    }
    EnrichedHistorySummary {
        events,
        total_events: raw.total_events,
        active_days: raw.active_days,
    }
}

fn build_home_context(state: &AppState, profile_id: &str, headers: &HeaderMap, sess: &SessionData) -> Context {
    let settings = state.db.get_settings(profile_id);
    let summary = state.db.get_all_summary(profile_id);
    let recent_history = enrich_history(state, state.db.get_learning_history(profile_id, 5));

    let mut cards = Vec::new();
    let mut total_pages = 0;
    for j in 1..=6 {
        if let Some(jf) = state.jilids.get(&j) {
            let meta = &jf.meta;
            total_pages += meta.total_halaman;
            let lulus = *summary.lulus_per_jilid.get(&j).unwrap_or(&0);
            let pct = if meta.total_halaman > 0 {
                ((lulus as f64 / meta.total_halaman as f64) * 100.0).round() as i32
            } else {
                0
            };
            cards.push(JilidCardView {
                jilid: meta.jilid,
                judul: meta.judul.clone(),
                subjudul: meta.subjudul.clone(),
                warna: meta.warna.clone(),
                deskripsi: meta.deskripsi.clone(),
                total_halaman: meta.total_halaman,
                lulus_count: lulus,
                progress_pct: pct,
            });
        }
    }

    let mut ctx = Context::new();
    ctx.insert("settings", &settings);
    ctx.insert("cards", &cards);
    ctx.insert("total_lulus", &summary.total_lulus);
    ctx.insert("total_pages", &total_pages);
    ctx.insert("repeat_count", &summary.repeat_pages.len());
    ctx.insert("recent_history", &recent_history);
    inject_auth_context(&mut ctx, state, headers, sess);
    ctx
}

fn get_page_data(state: &AppState, jilid: i32, halaman: i32) -> Option<(&JilidMeta, &PageData)> {
    let jf = state.jilids.get(&jilid)?;
    if halaman < 1 || halaman as usize > jf.halaman.len() {
        return None;
    }
    Some((&jf.meta, &jf.halaman[(halaman - 1) as usize]))
}

fn build_reader_context(
    state: &AppState,
    jilid: i32,
    halaman: i32,
    profile_id: &str,
    headers: &HeaderMap,
    sess: &SessionData,
) -> Option<Context> {
    let (meta, page) = get_page_data(state, jilid, halaman)?;
    let settings = state.db.get_settings(profile_id);
    let progress = state.db.get_page_progress(profile_id, jilid, halaman);
    let flagged = state.db.get_flagged_blocks(profile_id, jilid, halaman);
    let jilid_map = state.db.get_jilid_progress_map(profile_id, jilid);
    let lulus_count = jilid_map.values().filter(|s| s.as_str() == "lulus").count() as i32;
    let progress_pct = if meta.total_halaman > 0 {
        ((lulus_count as f64 / meta.total_halaman as f64) * 100.0).round() as i32
    } else {
        0
    };

    let prev_link: Option<(i32, i32)> = if halaman > 1 {
        Some((jilid, halaman - 1))
    } else if jilid > 1 {
        state.jilids.get(&(jilid - 1)).map(|jf| (jilid - 1, jf.meta.total_halaman))
    } else {
        None
    };

    let next_link: Option<(i32, i32)> = if halaman < meta.total_halaman {
        Some((jilid, halaman + 1))
    } else if jilid < 6 {
        Some((jilid + 1, 1))
    } else {
        None
    };

    let mut ctx = Context::new();
    ctx.insert("meta", meta);
    ctx.insert("page", page);
    ctx.insert("settings", &settings);
    ctx.insert("page_status", &progress.status);
    ctx.insert("page_note", &progress.note);
    ctx.insert("flagged_blocks", &flagged);
    ctx.insert("lulus_count", &lulus_count);
    ctx.insert("progress_pct", &progress_pct);
    ctx.insert("prev_link", &prev_link);
    ctx.insert("next_link", &next_link);
    ctx.insert("current_jilid", &jilid);
    ctx.insert("current_halaman", &halaman);
    inject_auth_context(&mut ctx, state, headers, sess);
    Some(ctx)
}

fn build_histori_context(
    state: &AppState,
    profile_id: &str,
    headers: &HeaderMap,
    sess: &SessionData,
) -> Context {
    let settings = state.db.get_settings(profile_id);
    let summary = state.db.get_all_summary(profile_id);
    let history = enrich_history(state, state.db.get_learning_history(profile_id, 80));

    let mut ctx = Context::new();
    ctx.insert("settings", &settings);
    ctx.insert("summary", &summary);
    ctx.insert("history", &history);
    inject_auth_context(&mut ctx, state, headers, sess);
    ctx
}

fn build_ulang_context(
    state: &AppState,
    profile_id: &str,
    headers: &HeaderMap,
    sess: &SessionData,
) -> Context {
    let settings = state.db.get_settings(profile_id);
    let summary = state.db.get_all_summary(profile_id);
    let mut items = Vec::new();
    for row in summary.repeat_pages {
        if let Some((meta, page)) = get_page_data(state, row.jilid, row.halaman) {
            items.push(RepeatItemView {
                jilid: row.jilid,
                halaman: row.halaman,
                warna: meta.warna.clone(),
                judul_jilid: meta.judul.clone(),
                judul_materi: page.judul_materi.clone(),
                note: row.note,
            });
        }
    }
    let mut ctx = Context::new();
    ctx.insert("settings", &settings);
    ctx.insert("items", &items);
    inject_auth_context(&mut ctx, state, headers, sess);
    ctx
}

// ---------------------------------------------------------------------------
// Primary Pages
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
pub struct OAuthCallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
}

pub async fn home(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(q): Query<OAuthCallbackQuery>,
) -> Response {
    if q.code.is_some() && q.state.is_some() && state.oauth_config.is_some() {
        return complete_google_oauth(&state, &headers, q).await;
    }
    let (profile_id, sess) = get_profile_id(&state, &headers);
    let show_tribute = !state.db.get_settings(&profile_id).seen_tribute;
    render_dual_layer(
        &state,
        &headers,
        &profile_id,
        "/",
        "Iqra Digital Mushaf — Beranda (Jilid 1–6)",
        "partials/home_content.html",
        show_tribute,
        || Some(build_home_context(&state, &profile_id, &headers, &sess)),
    )
}

pub async fn reader(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path((jilid, halaman)): Path<(i32, i32)>,
) -> Response {
    let Some((meta, _)) = get_page_data(&state, jilid, halaman) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (profile_id, sess) = get_profile_id(&state, &headers);
    let shell_url = format!("/belajar/{}/{}", jilid, halaman);
    let page_title = format!("{} • Halaman {} — Iqra Digital", meta.judul, halaman);
    render_dual_layer(
        &state,
        &headers,
        &profile_id,
        &shell_url,
        &page_title,
        "partials/reader_content.html",
        false,
        || {
            state.db.touch_page_read(&profile_id, jilid, halaman);
            build_reader_context(&state, jilid, halaman, &profile_id, &headers, &sess)
        },
    )
}

pub async fn makhraj_page(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    let (profile_id, sess) = get_profile_id(&state, &headers);
    render_dual_layer(
        &state,
        &headers,
        &profile_id,
        "/makhraj",
        "Panduan Makhraj 28 Huruf — Iqra Digital",
        "partials/makhraj_content.html",
        false,
        || {
            let settings = state.db.get_settings(&profile_id);
            let mut ctx = Context::new();
            ctx.insert("settings", &settings);
            ctx.insert("letters", &state.makhraj);
            inject_auth_context(&mut ctx, &state, &headers, &sess);
            Some(ctx)
        },
    )
}

pub async fn repeat_list_page(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    let (profile_id, sess) = get_profile_id(&state, &headers);
    render_dual_layer(
        &state,
        &headers,
        &profile_id,
        "/ulang",
        "Daftar Latihan Ulang — Iqra Digital",
        "partials/ulang_content.html",
        false,
        || Some(build_ulang_context(&state, &profile_id, &headers, &sess)),
    )
}

pub async fn histori_page(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    let (profile_id, sess) = get_profile_id(&state, &headers);
    render_dual_layer(
        &state,
        &headers,
        &profile_id,
        "/histori",
        "Histori Belajar — Iqra Digital",
        "partials/histori_content.html",
        false,
        || Some(build_histori_context(&state, &profile_id, &headers, &sess)),
    )
}

// ---------------------------------------------------------------------------
// Google OAuth 2.0 & Account Modal
// ---------------------------------------------------------------------------

pub async fn hx_account(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    let (_, sess) = get_profile_id(&state, &headers);
    let (redirect_uri, is_registered) = resolve_google_redirect_uri(state.oauth_config.as_ref(), &headers);
    let mut ctx = Context::new();
    ctx.insert("redirect_uri", &redirect_uri);
    ctx.insert("is_registered", &is_registered);
    inject_auth_context(&mut ctx, &state, &headers, &sess);
    render_html(&state, "partials/account_modal.html", &ctx)
}

pub async fn auth_google(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    let Some(ref cfg) = state.oauth_config else {
        return Redirect::to("/histori").into_response();
    };
    let (redirect_uri, _) = resolve_google_redirect_uri(Some(cfg), &headers);

    let mut raw = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut raw);
    let oauth_state: String = raw.iter().map(|b| format!("{:02x}", b)).collect();

    let mut sess = get_session(&state, &headers);
    sess.oauth_state = Some(oauth_state.clone());
    sess.oauth_redirect_uri = Some(redirect_uri.clone());

    let Ok(mut url) = url::Url::parse(&cfg.auth_uri) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    url.query_pairs_mut()
        .append_pair("client_id", &cfg.client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("response_type", "code")
        .append_pair("scope", "openid email profile")
        .append_pair("state", &oauth_state)
        .append_pair("prompt", "select_account");

    let cookie_val = encode_session(&state.session_secret, &sess);
    let mut resp = Redirect::to(url.as_str()).into_response();
    let set_cookie = format!(
        "{}={}; Path=/; HttpOnly; SameSite=Lax",
        SESSION_COOKIE_NAME, cookie_val
    );
    if let Ok(hv) = HeaderValue::from_str(&set_cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, hv);
    }
    resp
}

#[derive(Deserialize)]
struct GoogleTokenResp {
    access_token: Option<String>,
}

#[derive(Deserialize)]
struct GoogleUserInfo {
    sub: Option<String>,
    email: Option<String>,
    name: Option<String>,
    picture: Option<String>,
}

async fn complete_google_oauth(
    state: &AppState,
    headers: &HeaderMap,
    q: OAuthCallbackQuery,
) -> Response {
    let Some(ref cfg) = state.oauth_config else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut sess = get_session(state, headers);
    let (Some(code), Some(got_state), Some(expected_state)) =
        (q.code, q.state, sess.oauth_state.take())
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if got_state != expected_state {
        return StatusCode::BAD_REQUEST.into_response();
    }

    let redirect_uri = sess
        .oauth_redirect_uri
        .take()
        .unwrap_or_else(|| resolve_google_redirect_uri(Some(cfg), headers).0);

    let token_res = state
        .http_client
        .post(&cfg.token_uri)
        .form(&[
            ("code", code.as_str()),
            ("client_id", cfg.client_id.as_str()),
            ("client_secret", cfg.client_secret.as_str()),
            ("redirect_uri", redirect_uri.as_str()),
            ("grant_type", "authorization_code"),
        ])
        .send()
        .await;

    let Ok(token_resp) = token_res else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let Ok(token_data) = token_resp.json::<GoogleTokenResp>().await else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(access_token) = token_data.access_token else {
        return StatusCode::UNAUTHORIZED.into_response();
    };

    let user_res = state
        .http_client
        .get("https://openidconnect.googleapis.com/v1/userinfo")
        .bearer_auth(access_token)
        .send()
        .await;

    let Ok(user_resp) = user_res else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    let Ok(info) = user_resp.json::<GoogleUserInfo>().await else {
        return StatusCode::UNAUTHORIZED.into_response();
    };

    let (Some(sub), Some(email)) = (info.sub, info.email) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let name = info.name.unwrap_or_else(|| email.clone());
    let picture = info.picture.unwrap_or_default();

    let guest_id = get_guest_profile_id(headers);
    let user_profile_id = state.db.upsert_google_user(&sub, &email, &name, &picture);
    state.db.merge_guest_profile(&guest_id, &user_profile_id);

    sess.user = Some(SessionUser {
        sub,
        email,
        name,
        picture,
    });
    let cookie_val = encode_session(&state.session_secret, &sess);
    let mut resp = Redirect::to("/histori").into_response();
    let set_cookie = format!(
        "{}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000",
        SESSION_COOKIE_NAME, cookie_val
    );
    if let Ok(hv) = HeaderValue::from_str(&set_cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, hv);
    }
    resp
}

pub async fn auth_google_callback(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(q): Query<OAuthCallbackQuery>,
) -> Response {
    complete_google_oauth(&state, &headers, q).await
}

pub async fn auth_logout(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    let mut sess = get_session(&state, &headers);
    sess.user = None;
    let cookie_val = encode_session(&state.session_secret, &sess);
    let mut resp = Redirect::to("/").into_response();
    let set_cookie = format!(
        "{}={}; Path=/; HttpOnly; SameSite=Lax",
        SESSION_COOKIE_NAME, cookie_val
    );
    if let Ok(hv) = HeaderValue::from_str(&set_cookie) {
        resp.headers_mut().insert(header::SET_COOKIE, hv);
    }
    resp
}

// ---------------------------------------------------------------------------
// HTMX Partials & Mutations
// ---------------------------------------------------------------------------

pub async fn hx_close_modal() -> &'static str {
    ""
}

pub async fn hx_tribute_view(State(state): State<SharedState>) -> Response {
    render_html(&state, "partials/tribute_modal.html", &Context::new())
}

pub async fn hx_tribute_ack(State(state): State<SharedState>, headers: HeaderMap) -> &'static str {
    let (profile_id, _) = get_profile_id(&state, &headers);
    state.db.update_settings(&profile_id, &[("seen_tribute", "1")]);
    ""
}

#[derive(Deserialize, Default)]
pub struct DrawerQuery {
    pub current: Option<i32>,
}

pub async fn hx_drawer(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(jilid): Path<i32>,
    Query(q): Query<DrawerQuery>,
) -> Response {
    let Some(jf) = state.jilids.get(&jilid) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (profile_id, _) = get_profile_id(&state, &headers);
    let progress_map = state.db.get_jilid_progress_map(&profile_id, jilid);
    let current_hal = q.current.unwrap_or(0);

    let tiles: Vec<PageTileView> = jf
        .halaman
        .iter()
        .map(|p| PageTileView {
            halaman: p.halaman,
            judul: p.judul_materi.clone(),
            status: progress_map
                .get(&p.halaman)
                .cloned()
                .unwrap_or_else(|| "unread".to_string()),
            is_current: p.halaman == current_hal,
        })
        .collect();

    let all_metas: Vec<&JilidMeta> = (1..=6)
        .filter_map(|j| state.jilids.get(&j).map(|f| &f.meta))
        .collect();

    let mut ctx = Context::new();
    ctx.insert("meta", &jf.meta);
    ctx.insert("tiles", &tiles);
    ctx.insert("all_metas", &all_metas);
    ctx.insert("current_hal", &current_hal);
    render_html(&state, "partials/drawer.html", &ctx)
}

#[derive(Deserialize, Default)]
pub struct SettingsQuery {
    pub current_jilid: Option<i32>,
    pub current_halaman: Option<i32>,
    pub current_view: Option<String>,
}

pub async fn hx_settings_get(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(q): Query<SettingsQuery>,
) -> Response {
    let (profile_id, _) = get_profile_id(&state, &headers);
    let settings = state.db.get_settings(&profile_id);
    let mut ctx = Context::new();
    ctx.insert("settings", &settings);
    ctx.insert("current_jilid", &q.current_jilid);
    ctx.insert("current_halaman", &q.current_halaman);
    ctx.insert(
        "current_view",
        &q.current_view.unwrap_or_else(|| "home".to_string()),
    );
    render_html(&state, "partials/settings_modal.html", &ctx)
}

#[derive(Deserialize)]
pub struct SettingsForm {
    pub current_jilid: Option<String>,
    pub current_halaman: Option<String>,
    pub current_view: Option<String>,
    pub theme: Option<String>,
    pub font_scale: Option<String>,
    pub interaction_mode: Option<String>,
    pub audio_speed: Option<String>,
    pub audio_style: Option<String>,
    pub show_latin: Option<String>,
}

pub async fn hx_settings_post(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Form(form): Form<SettingsForm>,
) -> Response {
    let (profile_id, sess) = get_profile_id(&state, &headers);
    let theme = form.theme.unwrap_or_else(|| "cream".to_string());
    let font_scale = form.font_scale.unwrap_or_else(|| "2".to_string());
    let interaction_mode = form.interaction_mode.unwrap_or_else(|| "audio".to_string());
    let audio_speed = form.audio_speed.unwrap_or_else(|| "1.0".to_string());
    let audio_style = audio::normalize_style(form.audio_style.as_deref());
    let show_latin = if form.show_latin.as_deref() == Some("1") {
        "1"
    } else {
        "0"
    };

    let settings: UserSettings = state.db.update_settings(
        &profile_id,
        &[
            ("theme", &theme),
            ("font_scale", &font_scale),
            ("interaction_mode", &interaction_mode),
            ("audio_speed", &audio_speed),
            ("audio_style", &audio_style),
            ("show_latin", show_latin),
        ],
    );

    let triggers = serde_json::json!({
        "iqraSettingsUpdated": {
            "theme": settings.theme,
            "font_scale": settings.font_scale,
            "audio_speed": settings.audio_speed,
            "audio_style": settings.audio_style,
            "interaction_mode": settings.interaction_mode,
        },
        "iqraToast": "Pengaturan disimpan"
    });

    let cj = form.current_jilid.and_then(|s| s.parse::<i32>().ok());
    let ch = form.current_halaman.and_then(|s| s.parse::<i32>().ok());
    let cv = form.current_view.as_deref().unwrap_or("home");

    let mut html = if let (Some(j), Some(h)) = (cj, ch) {
        if let Some(ctx) = build_reader_context(&state, j, h, &profile_id, &headers, &sess) {
            state
                .tera
                .render("partials/reader_content.html", &ctx)
                .unwrap_or_default()
        } else {
            String::new()
        }
    } else if cv == "makhraj" {
        let mut ctx = Context::new();
        ctx.insert("settings", &settings);
        ctx.insert("letters", &state.makhraj);
        inject_auth_context(&mut ctx, &state, &headers, &sess);
        state
            .tera
            .render("partials/makhraj_content.html", &ctx)
            .unwrap_or_default()
    } else if cv == "histori" {
        let ctx = build_histori_context(&state, &profile_id, &headers, &sess);
        state
            .tera
            .render("partials/histori_content.html", &ctx)
            .unwrap_or_default()
    } else if cv == "ulang" {
        let ctx = build_ulang_context(&state, &profile_id, &headers, &sess);
        state
            .tera
            .render("partials/ulang_content.html", &ctx)
            .unwrap_or_default()
    } else {
        let ctx = build_home_context(&state, &profile_id, &headers, &sess);
        state
            .tera
            .render("partials/home_content.html", &ctx)
            .unwrap_or_default()
    };

    html.push_str(r#"<div id="modal-container" hx-swap-oob="innerHTML"></div>"#);
    hx_response(html, Some(triggers))
}

pub async fn hx_toggle_theme(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    let (profile_id, _) = get_profile_id(&state, &headers);
    let current = state.db.get_settings(&profile_id);
    let next_theme = if current.theme == "cream" {
        "dark"
    } else {
        "cream"
    };
    let settings = state.db.update_settings(&profile_id, &[("theme", next_theme)]);
    let mut ctx = Context::new();
    ctx.insert("settings", &settings);
    let html = state
        .tera
        .render("partials/theme_button.html", &ctx)
        .unwrap_or_default();

    let toast = if next_theme == "dark" {
        "Mode Gelap aktif"
    } else {
        "Mode Kertas Cream aktif"
    };
    let triggers = serde_json::json!({
        "iqraSettingsUpdated": { "theme": next_theme },
        "iqraToast": toast
    });
    hx_response(html, Some(triggers))
}

#[derive(Deserialize)]
pub struct FontScaleForm {
    pub delta: Option<i32>,
}

pub async fn hx_font_scale(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Form(form): Form<FontScaleForm>,
) -> Response {
    let (profile_id, _) = get_profile_id(&state, &headers);
    let current = state.db.get_settings(&profile_id);
    let new_scale = (current.font_scale + form.delta.unwrap_or(0)).clamp(1, 4);
    let s_str = new_scale.to_string();
    let settings = state.db.update_settings(&profile_id, &[("font_scale", &s_str)]);
    let mut ctx = Context::new();
    ctx.insert("settings", &settings);
    let html = state
        .tera
        .render("partials/font_controls.html", &ctx)
        .unwrap_or_default();

    let triggers = serde_json::json!({
        "iqraSettingsUpdated": { "font_scale": new_scale },
        "iqraToast": format!("Ukuran huruf Arab: Level {}/4", new_scale)
    });
    hx_response(html, Some(triggers))
}

#[derive(Deserialize)]
pub struct StatusForm {
    pub status: Option<String>,
}

pub async fn hx_page_status(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path((jilid, halaman)): Path<(i32, i32)>,
    Form(form): Form<StatusForm>,
) -> Response {
    if get_page_data(&state, jilid, halaman).is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (profile_id, sess) = get_profile_id(&state, &headers);
    let mut new_status = form.status.unwrap_or_else(|| "lulus".to_string());
    let current_prog = state.db.get_page_progress(&profile_id, jilid, halaman);
    if current_prog.status == new_status && (new_status == "lulus" || new_status == "repeat") {
        new_status = "learning".to_string();
    }
    state.db.set_page_status(&profile_id, jilid, halaman, &new_status);

    let Some(ctx) = build_reader_context(&state, jilid, halaman, &profile_id, &headers, &sess) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let html = state
        .tera
        .render("partials/reader_content.html", &ctx)
        .unwrap_or_default();

    let msg = match new_status.as_str() {
        "lulus" => format!("Halaman {} ditandai Lulus", halaman),
        "repeat" => format!("Halaman {} ditandai Perlu Latihan Ulang", halaman),
        "learning" => format!("Status Halaman {} dikembalikan ke Sedang Dipelajari", halaman),
        _ => "Progres diperbarui".to_string(),
    };
    hx_response(html, Some(serde_json::json!({ "iqraToast": msg })))
}

#[derive(Deserialize)]
pub struct NoteForm {
    pub note: Option<String>,
}

pub async fn hx_page_note(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path((jilid, halaman)): Path<(i32, i32)>,
    Form(form): Form<NoteForm>,
) -> Response {
    if get_page_data(&state, jilid, halaman).is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let (profile_id, sess) = get_profile_id(&state, &headers);
    state
        .db
        .set_page_note(&profile_id, jilid, halaman, form.note.as_deref().unwrap_or(""));

    let Some(ctx) = build_reader_context(&state, jilid, halaman, &profile_id, &headers, &sess) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let html = state
        .tera
        .render("partials/eval_box.html", &ctx)
        .unwrap_or_default();
    hx_response(
        html,
        Some(serde_json::json!({ "iqraToast": "Catatan evaluasi disimpan" })),
    )
}

pub async fn hx_block_tap(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path((jilid, halaman, block_id)): Path<(i32, i32, String)>,
) -> Response {
    let Some((_, page)) = get_page_data(&state, jilid, halaman) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (profile_id, _) = get_profile_id(&state, &headers);
    let settings = state.db.get_settings(&profile_id);

    let target_block = page
        .baris
        .iter()
        .flat_map(|r| r.iter())
        .find(|b| b.id == block_id);
    let Some(block) = target_block else {
        return StatusCode::NOT_FOUND.into_response();
    };

    if settings.interaction_mode == "pointer" {
        let now_flagged = state
            .db
            .toggle_flagged_block(&profile_id, jilid, halaman, &block_id);
        let mut ctx = Context::new();
        ctx.insert("block", block);
        ctx.insert("jilid", &jilid);
        ctx.insert("halaman", &halaman);
        ctx.insert("settings", &settings);
        ctx.insert("is_repeat", &now_flagged);
        ctx.insert("is_active", &true);
        let html = state
            .tera
            .render("partials/block.html", &ctx)
            .unwrap_or_default();
        let msg = if now_flagged {
            "Blok ditandai perlu diulang"
        } else {
            "Tanda ulang dihapus"
        };
        return hx_response(html, Some(serde_json::json!({ "iqraToast": msg })));
    }

    let flagged = state.db.get_flagged_blocks(&profile_id, jilid, halaman);
    let mut ctx = Context::new();
    ctx.insert("block", block);
    ctx.insert("jilid", &jilid);
    ctx.insert("halaman", &halaman);
    ctx.insert("settings", &settings);
    ctx.insert("is_repeat", &flagged.contains(&block_id));
    ctx.insert("is_active", &true);
    let html = state
        .tera
        .render("partials/block.html", &ctx)
        .unwrap_or_default();

    let style = settings.audio_style.clone();
    let tts_text = if style == "ar_qari" {
        block.tts.clone()
    } else {
        audio::to_indonesian_phonetic(&block.latin)
    };
    let speed: f64 = settings.audio_speed.parse().unwrap_or(1.0);
    let triggers = serde_json::json!({
        "iqraPlayAudio": {
            "url": format!("{}?style={}", block.audio, style),
            "blockId": block_id,
            "tts": tts_text,
            "style": style,
            "speed": speed
        }
    });
    hx_response(html, Some(triggers))
}

// ---------------------------------------------------------------------------
// Audio & PWA Endpoints
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
pub struct AudioQuery {
    pub style: Option<String>,
}

pub async fn serve_block_audio(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path((jilid, halaman, file_name)): Path<(i32, i32, String)>,
    Query(q): Query<AudioQuery>,
) -> Response {
    let block_id = file_name.strip_suffix(".mp3").unwrap_or(&file_name);
    let Some((_, page)) = get_page_data(&state, jilid, halaman) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (profile_id, _) = get_profile_id(&state, &headers);
    let style = if q.style.is_some() {
        audio::normalize_style(q.style.as_deref())
    } else {
        audio::normalize_style(Some(state.db.get_settings(&profile_id).audio_style.as_str()))
    };

    let (ar_text, latin_text) = if block_id == "intro" {
        let ar = if !page.instruksi.tts.is_empty() {
            page.instruksi.tts.clone()
        } else {
            page.instruksi.teks_arab.clone()
        };
        let lat = if !page.instruksi.latin.is_empty() {
            page.instruksi.latin.clone()
        } else {
            page.baris
                .first()
                .and_then(|r| r.first())
                .map(|b| b.latin.clone())
                .unwrap_or_default()
        };
        (ar, lat)
    } else {
        match page.baris.iter().flat_map(|r| r.iter()).find(|b| b.id == block_id) {
            Some(blk) => {
                let ar = if !blk.tts.is_empty() {
                    blk.tts.clone()
                } else {
                    blk.ar.clone()
                };
                (ar, blk.latin.clone())
            }
            None => return StatusCode::NOT_FOUND.into_response(),
        }
    };

    let tts_text = if style == "ar_qari" {
        ar_text
    } else {
        let id_ph = audio::to_indonesian_phonetic(&latin_text);
        if id_ph.is_empty() {
            ar_text
        } else {
            id_ph
        }
    };

    if tts_text.is_empty() {
        return StatusCode::NOT_FOUND.into_response();
    }

    let cache_path = audio::audio_cache_path(&state.base_dir, jilid, halaman, block_id, &style);
    let Some(bytes) = audio::ensure_audio_file(&state.http_client, &tts_text, &cache_path, &style).await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };

    let mut resp = bytes.into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/mpeg"));
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000"),
    );
    resp
}

pub async fn serve_makhraj_audio(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Path(file_name): Path<String>,
    Query(q): Query<AudioQuery>,
) -> Response {
    let idx_str = file_name.strip_suffix(".mp3").unwrap_or(&file_name);
    let Ok(idx) = idx_str.parse::<usize>() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(item) = state.makhraj.get(idx) else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let (profile_id, _) = get_profile_id(&state, &headers);
    let style = if q.style.is_some() {
        audio::normalize_style(q.style.as_deref())
    } else {
        audio::normalize_style(Some(state.db.get_settings(&profile_id).audio_style.as_str()))
    };

    let tts_text = if style == "ar_qari" {
        item.contoh.replace('-', "، ")
    } else {
        let base = item.bunyi.to_lowercase().replace('\'', "");
        if base == "a" {
            "alif, a, i, u".to_string()
        } else {
            let stem = base.trim_end_matches(['a', 'o']);
            let clean_name = item.nama.replace('\'', "");
            format!("{}, {}, {}i, {}u", clean_name, base, stem, stem)
        }
    };

    let cache_path = audio::makhraj_cache_path(&state.base_dir, idx, &style);
    let Some(bytes) = audio::ensure_audio_file(&state.http_client, &tts_text, &cache_path, &style).await else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };

    let mut resp = bytes.into_response();
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/mpeg"));
    resp.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=31536000"),
    );
    resp
}

pub async fn serve_manifest(State(state): State<SharedState>) -> Response {
    let path = state.base_dir.join("static").join("manifest.json");
    match tokio::fs::read(path).await {
        Ok(bytes) => {
            let mut resp = bytes.into_response();
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/manifest+json"),
            );
            resp
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

pub async fn serve_sw(State(state): State<SharedState>) -> Response {
    let path = state.base_dir.join("static").join("sw.js");
    match tokio::fs::read(path).await {
        Ok(bytes) => {
            let mut resp = bytes.into_response();
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/javascript"),
            );
            resp.headers_mut()
                .insert("Service-Worker-Allowed", HeaderValue::from_static("/"));
            resp
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

// ---------------------------------------------------------------------------
// Internal 2-Way Sync API (Bearer Token Protected)
// ---------------------------------------------------------------------------

#[derive(Deserialize, Default)]
pub struct SyncExportQuery {
    pub since: Option<String>,
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_sync_authorized(state: &AppState, headers: &HeaderMap) -> bool {
    let Some(ref expected) = state.sync_token else {
        return false;
    };
    if expected.is_empty() {
        return false;
    }
    let Some(auth) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Some(provided) = auth.strip_prefix("Bearer ") else {
        return false;
    };
    constant_time_eq(provided.trim().as_bytes(), expected.as_bytes())
}

fn is_safe_audio_rel(rel: &str) -> bool {
    !rel.is_empty()
        && !rel.starts_with('/')
        && !rel.starts_with('\\')
        && !rel.contains("..")
        && !rel.contains('\\')
        && rel.ends_with(".mp3")
}

fn list_audio_rel_paths(base_dir: &std::path::Path) -> Vec<String> {
    let audio_root = base_dir.join("static").join("audio");
    let mut out = Vec::new();
    let Ok(subdirs) = std::fs::read_dir(&audio_root) else {
        return out;
    };
    for entry in subdirs.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let dir_name = entry.file_name().to_string_lossy().to_string();
            if let Ok(files) = std::fs::read_dir(&p) {
                for f in files.flatten() {
                    let fp = f.path();
                    if fp.is_file() {
                        let fname = f.file_name().to_string_lossy().to_string();
                        let rel = format!("{}/{}", dir_name, fname);
                        if is_safe_audio_rel(&rel) {
                            out.push(rel);
                        }
                    }
                }
            }
        }
    }
    out
}

pub async fn api_sync_export(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(q): Query<SyncExportQuery>,
) -> Response {
    if !is_sync_authorized(&state, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match state.db.export_sync_data(q.since.as_deref()) {
        Ok(mut payload) => {
            payload.audio_files = list_audio_rel_paths(&state.base_dir);
            Json(payload).into_response()
        }
        Err(e) => {
            tracing::error!("Sync export failed: {:?}", e);
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub async fn api_sync_import(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(payload): Json<SyncPayload>,
) -> Response {
    if !is_sync_authorized(&state, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match state.db.import_sync_data(&payload) {
        Ok(merged) => Json(serde_json::json!({ "ok": true, "merged": merged })).into_response(),
        Err(e) => {
            tracing::error!("Sync import failed: {:?}", e);
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

pub async fn run_sync_cycle(state: &AppState, peer_base: &str, token: &str) {
    let peer = peer_base.trim_end_matches('/');
    let last_pull = state.db.get_sync_meta("last_pull_at");
    let mut export_url = format!("{}/api/internal/sync/export", peer);
    if let Some(ref ts) = last_pull {
        if !ts.is_empty() {
            let encoded = url::form_urlencoded::byte_serialize(ts.as_bytes()).collect::<String>();
            export_url.push_str(&format!("?since={}", encoded));
        }
    }

    let pull_res = state
        .http_client
        .get(&export_url)
        .bearer_auth(token)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await;

    match pull_res {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(payload) = resp.json::<SyncPayload>().await {
                let server_time = payload.server_time.clone();
                let audio_files = payload.audio_files.clone();
                if let Err(e) = state.db.import_sync_data(&payload) {
                    tracing::warn!("Sync pull merge error: {:?}", e);
                } else if !server_time.is_empty() {
                    state.db.set_sync_meta("last_pull_at", &server_time);
                }

                for rel in audio_files {
                    if !is_safe_audio_rel(&rel) {
                        continue;
                    }
                    let local_path = state.base_dir.join("static").join("audio").join(&rel);
                    if local_path.exists() {
                        continue;
                    }
                    let audio_url = format!("{}/static/audio/{}", peer, rel);
                    if let Ok(ares) = state
                        .http_client
                        .get(&audio_url)
                        .timeout(std::time::Duration::from_secs(15))
                        .send()
                        .await
                    {
                        if ares.status().is_success() {
                            if let Ok(bytes) = ares.bytes().await {
                                if let Some(parent) = local_path.parent() {
                                    let _ = tokio::fs::create_dir_all(parent).await;
                                }
                                let _ = tokio::fs::write(&local_path, &bytes).await;
                            }
                        }
                    }
                }
            }
        }
        Ok(resp) => {
            tracing::warn!("Sync pull from {} returned HTTP {}", peer, resp.status());
        }
        Err(e) => {
            tracing::warn!("Sync pull from {} failed: {}", peer, e);
        }
    }

    let last_push = state.db.get_sync_meta("last_push_at");
    if let Ok(local_payload) = state.db.export_sync_data(last_push.as_deref()) {
        let has_rows = !local_payload.users.is_empty()
            || !local_payload.user_settings.is_empty()
            || !local_payload.page_progress.is_empty()
            || !local_payload.flagged_blocks.is_empty()
            || !local_payload.learning_history.is_empty();
        if has_rows {
            let push_time = local_payload.server_time.clone();
            let import_url = format!("{}/api/internal/sync/import", peer);
            match state
                .http_client
                .post(&import_url)
                .bearer_auth(token)
                .json(&local_payload)
                .timeout(std::time::Duration::from_secs(15))
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    if !push_time.is_empty() {
                        state.db.set_sync_meta("last_push_at", &push_time);
                    }
                }
                Ok(resp) => {
                    tracing::warn!("Sync push to {} returned HTTP {}", peer, resp.status());
                }
                Err(e) => {
                    tracing::warn!("Sync push to {} failed: {}", peer, e);
                }
            }
        }
    }
}
