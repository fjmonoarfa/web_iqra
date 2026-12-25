mod audio;
mod auth;
mod db;
mod handlers;
mod models;

use axum::extract::Request as AxumRequest;
use axum::http::HeaderValue;
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{get, post};
use axum::Router;
use handlers::{AppState, SharedState};
use models::{JilidFile, MakhrajItem};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tera::Tera;
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;

pub fn load_all_data(base_dir: &Path) -> (HashMap<i32, JilidFile>, Vec<MakhrajItem>) {
    let mut jilids = HashMap::new();
    for j in 1..=6 {
        let p = base_dir.join("data").join(format!("jilid-{}.json", j));
        let raw = fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("Failed to read {}: {}", p.display(), e));
        let parsed: JilidFile = serde_json::from_str(&raw)
            .unwrap_or_else(|e| panic!("Failed to parse {}: {}", p.display(), e));
        jilids.insert(j, parsed);
    }
    let mp = base_dir.join("data").join("makhraj.json");
    let mraw = fs::read_to_string(&mp)
        .unwrap_or_else(|e| panic!("Failed to read {}: {}", mp.display(), e));
    let makhraj: Vec<MakhrajItem> = serde_json::from_str(&mraw)
        .unwrap_or_else(|e| panic!("Failed to parse {}: {}", mp.display(), e));
    (jilids, makhraj)
}

async fn security_headers_middleware(req: AxumRequest, next: Next) -> Response {
    let is_https = req
        .headers()
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.eq_ignore_ascii_case("https"))
        .unwrap_or(false);

    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();

    headers.insert(
        "Content-Security-Policy",
        HeaderValue::from_static(
            "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: https://lh3.googleusercontent.com https://*.googleusercontent.com; font-src 'self'; media-src 'self' blob:; connect-src 'self'; object-src 'none'; base-uri 'self'; form-action 'self' https://accounts.google.com; frame-ancestors 'self';"
        ),
    );
    headers.insert("X-Frame-Options", HeaderValue::from_static("SAMEORIGIN"));
    headers.insert(
        "Referrer-Policy",
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    headers.insert(
        "Permissions-Policy",
        HeaderValue::from_static(
            "camera=(), microphone=(), geolocation=(), payment=(), usb=(), interest-cohort=()"
        ),
    );
    headers.insert("X-Content-Type-Options", HeaderValue::from_static("nosniff"));
    if is_https {
        headers.insert(
            "Strict-Transport-Security",
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }
    resp
}

pub fn build_state(base_dir: PathBuf, db_path: PathBuf, sync_token: Option<String>) -> SharedState {
    let db = db::Database::open(&db_path)
        .unwrap_or_else(|e| panic!("Failed to open SQLite {}: {}", db_path.display(), e));
    let (jilids, makhraj) = load_all_data(&base_dir);
    let tpl_glob = base_dir.join("templates").join("**").join("*.html");
    let tera = Tera::new(tpl_glob.to_string_lossy().as_ref())
        .unwrap_or_else(|e| panic!("Failed to load Tera templates: {}", e));

    Arc::new(AppState {
        base_dir: base_dir.clone(),
        db,
        tera,
        jilids,
        makhraj,
        http_client: reqwest::Client::new(),
        session_secret: auth::load_or_create_secret_key(&base_dir),
        oauth_config: auth::load_google_oauth_config(&base_dir),
        sync_token,
    })
}

pub fn build_router_with_state(state: SharedState) -> Router {
    let static_dir = state.base_dir.join("static");

    Router::new()
        .route("/", get(handlers::home))
        .route("/belajar/:jilid/:halaman", get(handlers::reader))
        .route("/makhraj", get(handlers::makhraj_page))
        .route("/ulang", get(handlers::repeat_list_page))
        .route("/histori", get(handlers::histori_page))
        .route("/hx/close-modal", get(handlers::hx_close_modal))
        .route("/hx/tribute", get(handlers::hx_tribute_view))
        .route("/hx/tribute/ack", post(handlers::hx_tribute_ack))
        .route("/hx/drawer/:jilid", get(handlers::hx_drawer))
        .route("/hx/settings", get(handlers::hx_settings_get).post(handlers::hx_settings_post))
        .route("/hx/toggle-theme", post(handlers::hx_toggle_theme))
        .route("/hx/font-scale", post(handlers::hx_font_scale))
        .route("/hx/page-status/:jilid/:halaman", post(handlers::hx_page_status))
        .route("/hx/page-note/:jilid/:halaman", post(handlers::hx_page_note))
        .route("/hx/block-tap/:jilid/:halaman/:block_id", post(handlers::hx_block_tap))
        .route("/hx/account", get(handlers::hx_account))
        .route("/auth/google", get(handlers::auth_google))
        .route("/auth/google/callback", get(handlers::auth_google_callback))
        .route("/auth/logout", post(handlers::auth_logout))
        .route("/api/audio/:jilid/:halaman/:file", get(handlers::serve_block_audio))
        .route("/api/audio/makhraj/:file", get(handlers::serve_makhraj_audio))
        .route("/api/internal/sync/export", get(handlers::api_sync_export))
        .route("/api/internal/sync/import", post(handlers::api_sync_import))
        .route("/manifest.json", get(handlers::serve_manifest))
        .route("/sw.js", get(handlers::serve_sw))
        .nest_service("/static", ServeDir::new(static_dir))
        .layer(middleware::from_fn(security_headers_middleware))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

pub fn build_router(base_dir: PathBuf, db_path: PathBuf) -> Router {
    let sync_token = std::env::var("IQRA_SYNC_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let state = build_state(base_dir, db_path, sync_token);
    build_router_with_state(state)
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "web_iqra_rust=info,tower_http=info".into()),
        )
        .init();

    let base_dir = std::env::current_dir().expect("cwd");
    let db_path = std::env::var("IQRA_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|_| base_dir.join("iqra_progress.db"));

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(9090);

    let sync_token = std::env::var("IQRA_SYNC_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let sync_peer = std::env::var("IQRA_SYNC_PEER")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let state = build_state(base_dir, db_path, sync_token.clone());

    if let (Some(peer), Some(token)) = (sync_peer, sync_token) {
        let sync_state = state.clone();
        tracing::info!("2-way peer sync enabled against {}", peer);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            loop {
                handlers::run_sync_cycle(&sync_state, &peer, &token).await;
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            }
        });
    }

    let app = build_router_with_state(state);
    let addr = format!("0.0.0.0:{}", port);
    tracing::info!("Iqra Digital Mushaf (Rust) listening on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("Failed to bind TCP port");
    axum::serve(listener, app).await.expect("Server error");
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tempfile::NamedTempFile;
    use tower::ServiceExt;

    fn test_app() -> (Router, NamedTempFile) {
        let tmp = NamedTempFile::new().unwrap();
        let base_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let app = build_router(base_dir, tmp.path().to_path_buf());
        (app, tmp)
    }

    async fn body_str(res: axum::response::Response) -> String {
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn test_all_182_pages_loaded() {
        let base_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let (jilids, makhraj) = load_all_data(&base_dir);
        assert_eq!(makhraj.len(), 28);
        let expected = [(1, 32), (2, 30), (3, 30), (4, 30), (5, 30), (6, 30)];
        for (j, cnt) in expected {
            let jf = jilids.get(&j).unwrap();
            assert_eq!(jf.halaman.len(), cnt);
        }
    }

    #[tokio::test]
    async fn test_home_tribute_and_htmx_flows() {
        let (app, _tmp) = test_app();

        // Mode 1: Direct browser load (!HX-Request) returns Layer 1 (index.html)
        let res_l1 = app
            .clone()
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res_l1.status(), StatusCode::OK);
        assert_eq!(
            res_l1.headers().get("vary").unwrap().to_str().unwrap(),
            "HX-Request, HX-Target"
        );
        let html_l1 = body_str(res_l1).await;
        assert!(html_l1.contains(r#"id="app-shell""#));
        assert!(html_l1.contains(r#"hx-get="/""#));
        assert!(html_l1.contains(r#"id="shell-initial-loader""#));

        // Mode 2: Shell hydration (HX-Request: true, HX-Target: app-shell) includes tribute modal on first open
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header("hx-request", "true")
                    .header("hx-target", "app-shell")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let html = body_str(res).await;
        assert!(html.contains(r#"id="main-content""#));
        assert!(html.contains(r#"id="modal-container""#));
        assert!(html.contains(r#"id="toast-container""#));
        assert!(html.contains("Mengenang Jasa K.H. As'ad Humam"));
        assert!(html.contains("Histori Belajar Terbaru"));
        assert!(!html.contains("Buku PDF Iqra"));

        // Acknowledge tribute modal
        let res_ack = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/hx/tribute/ack")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_ack.status(), StatusCode::OK);

        // Second open does not auto-open modal
        let res2 = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header("hx-request", "true")
                    .header("hx-target", "app-shell")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let html2 = body_str(res2).await;
        assert!(!html2.contains("Mengenang Jasa K.H. As'ad Humam"));

        // Mode 3: In-app navigation (HX-Request: true, HX-Target: main-content) returns only fragment
        let res_r = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/belajar/1/3")
                    .header("hx-request", "true")
                    .header("hx-target", "main-content")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_r.status(), StatusCode::OK);
        let r_html = body_str(res_r).await;
        assert!(!r_html.contains(r#"id="app-shell""#));
        assert!(!r_html.contains(r#"id="main-content""#));

        let res_st = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/hx/page-status/1/3")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from("status=lulus"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_st.status(), StatusCode::OK);

        let res_hist = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/histori")
                    .header("hx-request", "true")
                    .header("hx-target", "main-content")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let h_html = body_str(res_hist).await;
        assert!(h_html.contains("Iqra 1 • Hal. 3"));
        assert!(h_html.contains("Ditandai Lulus"));
    }

    #[tokio::test]
    async fn test_indonesian_phonetic_and_google_oauth() {
        assert_eq!(audio::to_indonesian_phonetic("A = A"), "a");
        assert_eq!(audio::to_indonesian_phonetic("BA TA = BATA"), "ba, ta, bata");
        assert_eq!(audio::to_indonesian_phonetic("SHO 'A ZHO"), "sho, a, zho");
        assert_eq!(audio::to_indonesian_phonetic("BAA"), "baaa");

        let (app, _tmp) = test_app();
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/auth/google")
                    .header("host", "iqra.monoarfa.my.id")
                    .header("x-forwarded-proto", "https")
                    .header("x-forwarded-host", "iqra.monoarfa.my.id")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::SEE_OTHER);
        let loc = res.headers().get("location").unwrap().to_str().unwrap();
        assert!(loc.contains("accounts.google.com/o/oauth2/auth"));
        assert!(loc.contains("redirect_uri=https%3A%2F%2Fiqra.monoarfa.my.id"));
    }

    #[tokio::test]
    async fn test_all_templates_partials_and_modes() {
        let (app, _tmp) = test_app();

        for path in [
            "/makhraj",
            "/ulang",
            "/hx/drawer/1?current=1",
            "/hx/settings?current_view=home",
            "/hx/tribute",
            "/hx/account",
            "/manifest.json",
            "/sw.js",
            "/static/css/app.css",
        ] {
            let res = app
                .clone()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK, "Failed path: {}", path);
        }

        // Toggle theme & font scale
        let res_t = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/hx/toggle-theme")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_t.status(), StatusCode::OK);
        assert!(body_str(res_t).await.contains("☀"));

        // Mode Santri block tap triggers audio
        let res_blk = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/hx/block-tap/1/1/b2-k1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_blk.status(), StatusCode::OK);
        let trig = res_blk
            .headers()
            .get("hx-trigger")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert!(trig.contains("iqraPlayAudio"));

        // Switch to Mode Ustadz via /hx/settings and tap block -> flags pink repeat
        let res_set = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/hx/settings")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(
                        "current_jilid=1&current_halaman=1&theme=dark&font_scale=3&interaction_mode=pointer&audio_speed=0.75&audio_style=id_female&show_latin=1",
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_set.status(), StatusCode::OK);
        assert!(body_str(res_set).await.contains("Mode Ustadz (Simak)"));

        let res_flag = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/hx/block-tap/1/1/b2-k1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res_flag.status(), StatusCode::OK);
        assert!(body_str(res_flag).await.contains("is-repeat"));
    }

    #[tokio::test]
    async fn test_security_headers_present() {
        let (app, _tmp) = test_app();
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header("x-forwarded-proto", "https")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let h = res.headers();
        assert!(h.get("content-security-policy").is_some());
        let csp = h.get("content-security-policy").unwrap().to_str().unwrap();
        assert!(csp.contains("script-src 'self'"));
        assert!(!csp.contains("script-src 'self' 'unsafe-inline'"));
        assert_eq!(h.get("x-frame-options").unwrap(), "SAMEORIGIN");
        assert_eq!(
            h.get("referrer-policy").unwrap(),
            "strict-origin-when-cross-origin"
        );
        assert!(h.get("permissions-policy").is_some());
        assert_eq!(h.get("x-content-type-options").unwrap(), "nosniff");
        assert!(h.get("strict-transport-security").is_some());
    }

    #[tokio::test]
    async fn test_two_way_sync_merge_and_auth() {
        let tmp_a = NamedTempFile::new().unwrap();
        let tmp_b = NamedTempFile::new().unwrap();
        let base_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));

        let state_a = build_state(
            base_dir.clone(),
            tmp_a.path().to_path_buf(),
            Some("secret-sync-token".to_string()),
        );
        let state_b = build_state(
            base_dir,
            tmp_b.path().to_path_buf(),
            Some("secret-sync-token".to_string()),
        );

        // Record progress on A
        state_a.db.set_page_status("default", 1, 5, "lulus");
        state_a.db.update_settings("default", &[("theme", "dark")]);

        let app_a = build_router_with_state(state_a.clone());
        let app_b = build_router_with_state(state_b.clone());

        // Unauthorized request -> 403
        let unauth = app_a
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/internal/sync/export")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::FORBIDDEN);

        // Authorized export from A
        let exp_res = app_a
            .oneshot(
                Request::builder()
                    .uri("/api/internal/sync/export")
                    .header("authorization", "Bearer secret-sync-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(exp_res.status(), StatusCode::OK);
        let json_body = body_str(exp_res).await;

        // Import into B
        let imp_res = app_b
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/internal/sync/import")
                    .header("authorization", "Bearer secret-sync-token")
                    .header("content-type", "application/json")
                    .body(Body::from(json_body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(imp_res.status(), StatusCode::OK);

        // Verify B now has A's progress and settings
        let b_prog = state_b.db.get_page_progress("default", 1, 5);
        assert_eq!(b_prog.status, "lulus");
        let b_set = state_b.db.get_settings("default");
        assert_eq!(b_set.theme, "dark");
    }
}
