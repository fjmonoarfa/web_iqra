"""Flask + Full HTMX Web Application for Iqra Digital (Jilid 1-6)."""

import glob
import json
import os
import secrets
import urllib.parse
import urllib.request
from functools import lru_cache
from typing import Any

from flask import (
    Flask,
    Response,
    abort,
    make_response,
    redirect,
    render_template,
    request,
    send_file,
    send_from_directory,
    session,
    url_for,
)
from werkzeug.middleware.proxy_fix import ProxyFix

import audio_engine
import db

BASE_DIR = os.path.dirname(os.path.abspath(__file__))
DATA_DIR = os.path.join(BASE_DIR, "data")
REF_PDF_PATH = os.path.join(BASE_DIR, "reference", "Buku_Iqro_1-6_KH_Asad_Humam.pdf")

app = Flask(__name__)
app.wsgi_app = ProxyFix(app.wsgi_app, x_for=1, x_proto=1, x_host=1)


def _load_secret_key() -> str:
    env_key = os.environ.get("FLASK_SECRET_KEY")
    if env_key:
        return env_key
    key_file = os.path.join(BASE_DIR, ".flask_secret")
    if os.path.exists(key_file):
        with open(key_file, "r", encoding="utf-8") as f:
            return f.read().strip()
    new_key = secrets.token_hex(32)
    with open(key_file, "w", encoding="utf-8") as f:
        f.write(new_key)
    return new_key


app.secret_key = _load_secret_key()


@lru_cache(maxsize=1)
def load_google_oauth_config() -> dict[str, Any] | None:
    """Load Google OAuth config from env vars or client_secret_*.json."""
    env_id = os.environ.get("GOOGLE_CLIENT_ID")
    env_secret = os.environ.get("GOOGLE_CLIENT_SECRET")
    if env_id and env_secret:
        return {
            "client_id": env_id,
            "client_secret": env_secret,
            "auth_uri": "https://accounts.google.com/o/oauth2/auth",
            "token_uri": "https://oauth2.googleapis.com/token",
            "redirect_uris": [os.environ["GOOGLE_REDIRECT_URI"]] if os.environ.get("GOOGLE_REDIRECT_URI") else [],
        }

    secret_path = os.environ.get("GOOGLE_CLIENT_SECRETS_FILE")
    if not secret_path:
        matches = sorted(glob.glob(os.path.join(BASE_DIR, "client_secret_*.json")))
        secret_path = matches[0] if matches else ""

    if secret_path and os.path.exists(secret_path):
        with open(secret_path, "r", encoding="utf-8") as f:
            raw = json.load(f)
        cfg = raw.get("web") or raw.get("installed") or {}
        if cfg.get("client_id") and cfg.get("client_secret"):
            return {
                "client_id": cfg["client_id"],
                "client_secret": cfg["client_secret"],
                "auth_uri": cfg.get("auth_uri", "https://accounts.google.com/o/oauth2/auth"),
                "token_uri": cfg.get("token_uri", "https://oauth2.googleapis.com/token"),
                "redirect_uris": cfg.get("redirect_uris") or [],
            }
    return None


def google_oauth_enabled() -> bool:
    return load_google_oauth_config() is not None


def _resolve_google_redirect_uri() -> tuple[str, bool]:
    """Return (redirect_uri, is_registered_in_json) matching the active host."""
    cfg = load_google_oauth_config()
    callback_uri = url_for("auth_google_callback", _external=True)
    root_uri = request.url_root.rstrip("/")
    if not cfg or not cfg.get("redirect_uris"):
        return callback_uri, True

    registered = [u.rstrip("/") for u in cfg["redirect_uris"]]
    if callback_uri.rstrip("/") in registered:
        return callback_uri, True
    if root_uri in registered:
        return root_uri, True
    return callback_uri, False


@app.context_processor
def inject_auth_context():
    cfg = load_google_oauth_config()
    _, is_registered = _resolve_google_redirect_uri() if cfg and request else ("", False)
    return {
        "current_user": session.get("user"),
        "google_oauth_enabled": cfg is not None,
        "google_redirect_registered": is_registered,
        "google_registered_uris": (cfg or {}).get("redirect_uris", []),
    }


@lru_cache(maxsize=8)
def load_jilid_data(jilid: int) -> dict[str, Any]:
    path = os.path.join(DATA_DIR, f"jilid-{jilid}.json")
    if not os.path.exists(path):
        abort(404)
    with open(path, "r", encoding="utf-8") as f:
        return json.load(f)


@lru_cache(maxsize=1)
def load_makhraj_data() -> list[dict[str, Any]]:
    path = os.path.join(DATA_DIR, "makhraj.json")
    with open(path, "r", encoding="utf-8") as f:
        return json.load(f)


def get_all_jilid_metas() -> list[dict[str, Any]]:
    return [load_jilid_data(j)["meta"] for j in range(1, 7)]


def get_page_data(jilid: int, halaman: int) -> tuple[dict[str, Any], dict[str, Any]]:
    if jilid < 1 or jilid > 6:
        abort(404)
    data = load_jilid_data(jilid)
    pages = data["halaman"]
    if halaman < 1 or halaman > len(pages):
        abort(404)
    return data["meta"], pages[halaman - 1]


def is_htmx() -> bool:
    return request.headers.get("HX-Request") == "true"


def get_guest_profile_id() -> str:
    return request.cookies.get("iqra_profile", "default") or "default"


def get_profile_id() -> str:
    user = session.get("user")
    if user and user.get("sub"):
        return f"google:{user['sub']}"
    return get_guest_profile_id()


def hx_response(html: str, triggers: dict[str, Any] | None = None, push_url: str | None = None) -> Response:
    resp = make_response(html)
    if triggers:
        resp.headers["HX-Trigger"] = json.dumps(triggers)
    if push_url:
        resp.headers["HX-Push-Url"] = push_url
    return resp


def _enrich_history(history: dict[str, Any]) -> dict[str, Any]:
    enriched = []
    for ev in history["events"]:
        meta, page = get_page_data(ev["jilid"], ev["halaman"])
        enriched.append(
            {
                **ev,
                "warna": meta["warna"],
                "judul_materi": page["judul_materi"],
                "action_label": ACTION_LABELS.get(ev["action"], ev["action"]),
            }
        )
    history["events"] = enriched
    return history


def _home_context(profile_id: str) -> dict[str, Any]:
    settings = db.get_settings(profile_id)
    summary = db.get_all_summary(profile_id)
    recent_history = _enrich_history(db.get_learning_history(profile_id, limit=5))
    metas = get_all_jilid_metas()
    cards = []
    total_pages = 0
    for meta in metas:
        j = meta["jilid"]
        tot = meta["total_halaman"]
        total_pages += tot
        lulus = summary["lulus_per_jilid"].get(j, 0)
        pct = round((lulus / tot) * 100) if tot else 0
        cards.append(
            {
                **meta,
                "lulus_count": lulus,
                "progress_pct": pct,
            }
        )
    return {
        "settings": settings,
        "cards": cards,
        "total_lulus": summary["total_lulus"],
        "total_pages": total_pages,
        "repeat_count": len(summary["repeat_pages"]),
        "recent_history": recent_history,
        "has_pdf": os.path.exists(REF_PDF_PATH),
    }


def _reader_context(jilid: int, halaman: int, profile_id: str) -> dict[str, Any]:
    meta, page = get_page_data(jilid, halaman)
    settings = db.get_settings(profile_id)
    progress = db.get_page_progress(jilid, halaman, profile_id)
    flagged = db.get_flagged_blocks(jilid, halaman, profile_id)
    jilid_map = db.get_jilid_progress_map(jilid, profile_id)
    lulus_count = sum(1 for v in jilid_map.values() if v["status"] == "lulus")
    total_hal = meta["total_halaman"]
    progress_pct = round((lulus_count / total_hal) * 100) if total_hal else 0

    prev_link = None
    if halaman > 1:
        prev_link = (jilid, halaman - 1)
    elif jilid > 1:
        prev_meta = load_jilid_data(jilid - 1)["meta"]
        prev_link = (jilid - 1, prev_meta["total_halaman"])

    next_link = None
    if halaman < total_hal:
        next_link = (jilid, halaman + 1)
    elif jilid < 6:
        next_link = (jilid + 1, 1)

    return {
        "meta": meta,
        "page": page,
        "settings": settings,
        "page_status": progress["status"],
        "page_note": progress["note"],
        "flagged_blocks": flagged,
        "lulus_count": lulus_count,
        "progress_pct": progress_pct,
        "prev_link": prev_link,
        "next_link": next_link,
        "current_jilid": jilid,
        "current_halaman": halaman,
    }


# ---------------------------------------------------------------------------
# Primary Pages (Full page or HTMX #app-main swap)
# ---------------------------------------------------------------------------


@app.route("/")
def home():
    # Support Google OAuth callback at root '/' when redirect_uri is the domain root
    if request.args.get("code") and request.args.get("state") and google_oauth_enabled():
        return _complete_google_oauth()
    profile_id = get_profile_id()
    ctx = _home_context(profile_id)
    if is_htmx() and request.headers.get("HX-Target") == "app-main":
        return render_template("partials/home_content.html", **ctx)
    return render_template("home.html", **ctx)


@app.route("/belajar/<int:jilid>/<int:halaman>")
def reader(jilid: int, halaman: int):
    profile_id = get_profile_id()
    get_page_data(jilid, halaman)
    db.touch_page_read(jilid, halaman, profile_id)
    ctx = _reader_context(jilid, halaman, profile_id)
    if is_htmx() and request.headers.get("HX-Target") == "app-main":
        return render_template("partials/reader_content.html", **ctx)
    return render_template("reader.html", **ctx)


@app.route("/makhraj")
def makhraj_page():
    profile_id = get_profile_id()
    settings = db.get_settings(profile_id)
    letters = load_makhraj_data()
    ctx = {"settings": settings, "letters": letters}
    if is_htmx() and request.headers.get("HX-Target") == "app-main":
        return render_template("partials/makhraj_content.html", **ctx)
    return render_template("makhraj.html", **ctx)


@app.route("/ulang")
def repeat_list_page():
    profile_id = get_profile_id()
    settings = db.get_settings(profile_id)
    summary = db.get_all_summary(profile_id)
    items = []
    for row in summary["repeat_pages"]:
        meta, page = get_page_data(row["jilid"], row["halaman"])
        items.append(
            {
                "jilid": row["jilid"],
                "halaman": row["halaman"],
                "warna": meta["warna"],
                "judul_jilid": meta["judul"],
                "judul_materi": page["judul_materi"],
                "note": row["note"],
            }
        )
    ctx = {"settings": settings, "items": items}
    if is_htmx() and request.headers.get("HX-Target") == "app-main":
        return render_template("partials/ulang_content.html", **ctx)
    return render_template("ulang.html", **ctx)


ACTION_LABELS = {
    "read": "Membaca Halaman",
    "lulus": "Ditandai Lulus ✓",
    "repeat": "Perlu Latihan Ulang ↻",
    "learning": "Sedang Dipelajari",
    "note": "Catatan Evaluasi",
}


def _histori_context(profile_id: str) -> dict[str, Any]:
    settings = db.get_settings(profile_id)
    summary = db.get_all_summary(profile_id)
    history = _enrich_history(db.get_learning_history(profile_id))
    return {"settings": settings, "summary": summary, "history": history}


@app.route("/histori")
def histori_page():
    profile_id = get_profile_id()
    ctx = _histori_context(profile_id)
    if is_htmx() and request.headers.get("HX-Target") == "app-main":
        return render_template("partials/histori_content.html", **ctx)
    return render_template("histori.html", **ctx)


@app.route("/hx/account")
def hx_account():
    redirect_uri, is_registered = _resolve_google_redirect_uri()
    return render_template(
        "partials/account_modal.html",
        redirect_uri=redirect_uri,
        is_registered=is_registered,
    )


@app.route("/auth/google")
def auth_google():
    cfg = load_google_oauth_config()
    if not cfg:
        return redirect(url_for("histori_page"))
    redirect_uri, _ = _resolve_google_redirect_uri()
    state = secrets.token_urlsafe(24)
    session["oauth_state"] = state
    session["oauth_redirect_uri"] = redirect_uri
    params = urllib.parse.urlencode(
        {
            "client_id": cfg["client_id"],
            "redirect_uri": redirect_uri,
            "response_type": "code",
            "scope": "openid email profile",
            "state": state,
            "prompt": "select_account",
        }
    )
    return redirect(f"{cfg['auth_uri']}?{params}")


def _complete_google_oauth():
    cfg = load_google_oauth_config()
    if not cfg:
        abort(404)
    state = request.args.get("state")
    code = request.args.get("code")
    if not code or not state or state != session.pop("oauth_state", None):
        abort(400)

    redirect_uri = session.pop("oauth_redirect_uri", None)
    if not redirect_uri:
        redirect_uri, _ = _resolve_google_redirect_uri()

    token_req = urllib.request.Request(
        cfg["token_uri"],
        data=urllib.parse.urlencode(
            {
                "code": code,
                "client_id": cfg["client_id"],
                "client_secret": cfg["client_secret"],
                "redirect_uri": redirect_uri,
                "grant_type": "authorization_code",
            }
        ).encode("utf-8"),
        headers={"Content-Type": "application/x-www-form-urlencoded"},
        method="POST",
    )
    with urllib.request.urlopen(token_req, timeout=15) as resp:
        token_data = json.loads(resp.read().decode("utf-8"))

    access_token = token_data.get("access_token")
    if not access_token:
        abort(401)

    userinfo_req = urllib.request.Request(
        "https://openidconnect.googleapis.com/v1/userinfo",
        headers={"Authorization": f"Bearer {access_token}"},
    )
    with urllib.request.urlopen(userinfo_req, timeout=15) as resp:
        info = json.loads(resp.read().decode("utf-8"))

    sub = info.get("sub")
    email = info.get("email", "")
    name = info.get("name") or email
    picture = info.get("picture", "")
    if not sub or not email:
        abort(401)

    guest_id = get_guest_profile_id()
    user_profile_id = db.upsert_google_user(sub, email, name, picture)
    db.merge_guest_profile(guest_id, user_profile_id)
    session["user"] = {"sub": sub, "email": email, "name": name, "picture": picture}
    return redirect(url_for("histori_page"))


@app.route("/auth/google/callback")
def auth_google_callback():
    return _complete_google_oauth()


@app.route("/auth/logout", methods=["POST"])
def auth_logout():
    session.pop("user", None)
    return redirect(url_for("home"))


@app.route("/referensi-pdf")
def reference_pdf():
    if not os.path.exists(REF_PDF_PATH):
        abort(404)
    return send_file(REF_PDF_PATH, mimetype="application/pdf")


# ---------------------------------------------------------------------------
# HTMX Partial & Mutation Endpoints
# ---------------------------------------------------------------------------


@app.route("/hx/close-modal")
def hx_close_modal():
    return ""


@app.route("/hx/tribute")
def hx_tribute():
    return render_template("partials/tribute_modal.html")


@app.route("/hx/tribute/ack", methods=["POST"])
def hx_tribute_ack():
    profile_id = get_profile_id()
    db.update_settings({"seen_tribute": "1"}, profile_id)
    return ""


@app.route("/hx/drawer/<int:jilid>")
def hx_drawer(jilid: int):
    if jilid < 1 or jilid > 6:
        abort(404)
    profile_id = get_profile_id()
    data = load_jilid_data(jilid)
    meta = data["meta"]
    progress_map = db.get_jilid_progress_map(jilid, profile_id)
    current_hal = request.args.get("current", type=int, default=0)
    tiles = []
    for p in data["halaman"]:
        h = p["halaman"]
        st = progress_map.get(h, {}).get("status", "unread")
        tiles.append(
            {
                "halaman": h,
                "judul": p["judul_materi"],
                "status": st,
                "is_current": h == current_hal,
            }
        )
    return render_template(
        "partials/drawer.html",
        meta=meta,
        tiles=tiles,
        all_metas=get_all_jilid_metas(),
        current_hal=current_hal,
    )


@app.route("/hx/settings", methods=["GET", "POST"])
def hx_settings():
    profile_id = get_profile_id()
    current_jilid = request.values.get("current_jilid", type=int)
    current_halaman = request.values.get("current_halaman", type=int)
    current_view = request.values.get("current_view", "home")

    if request.method == "GET":
        settings = db.get_settings(profile_id)
        return render_template(
            "partials/settings_modal.html",
            settings=settings,
            current_jilid=current_jilid,
            current_halaman=current_halaman,
            current_view=current_view,
        )

    updates = {
        "theme": request.form.get("theme", "cream"),
        "font_scale": request.form.get("font_scale", "2"),
        "interaction_mode": request.form.get("interaction_mode", "audio"),
        "audio_speed": request.form.get("audio_speed", "1.0"),
        "audio_style": audio_engine.normalize_style(request.form.get("audio_style", "id_male")),
        "show_latin": "1" if request.form.get("show_latin") == "1" else "0",
    }
    settings = db.update_settings(updates, profile_id)
    triggers = {
        "iqraSettingsUpdated": {
            "theme": settings["theme"],
            "font_scale": settings["font_scale"],
            "audio_speed": settings["audio_speed"],
            "audio_style": settings["audio_style"],
            "interaction_mode": settings["interaction_mode"],
        },
        "iqraToast": "Pengaturan disimpan",
    }

    if current_jilid and current_halaman:
        ctx = _reader_context(current_jilid, current_halaman, profile_id)
        html = render_template("partials/reader_content.html", **ctx)
    elif current_view == "makhraj":
        html = render_template(
            "partials/makhraj_content.html",
            settings=settings,
            letters=load_makhraj_data(),
        )
    elif current_view == "histori":
        ctx = _histori_context(profile_id)
        html = render_template("partials/histori_content.html", **ctx)
    elif current_view == "ulang":
        summary = db.get_all_summary(profile_id)
        items = []
        for row in summary["repeat_pages"]:
            meta, page = get_page_data(row["jilid"], row["halaman"])
            items.append(
                {
                    "jilid": row["jilid"],
                    "halaman": row["halaman"],
                    "warna": meta["warna"],
                    "judul_jilid": meta["judul"],
                    "judul_materi": page["judul_materi"],
                    "note": row["note"],
                }
            )
        html = render_template("partials/ulang_content.html", settings=settings, items=items)
    else:
        ctx = _home_context(profile_id)
        html = render_template("partials/home_content.html", **ctx)

    # Clear modal via OOB swap while refreshing #app-main
    html += '<div id="modal-root" hx-swap-oob="innerHTML"></div>'
    return hx_response(html, triggers=triggers)


@app.route("/hx/toggle-theme", methods=["POST"])
def hx_toggle_theme():
    profile_id = get_profile_id()
    current = db.get_settings(profile_id)
    next_theme = "dark" if current["theme"] == "cream" else "cream"
    settings = db.update_settings({"theme": next_theme}, profile_id)
    html = render_template("partials/theme_button.html", settings=settings)
    return hx_response(
        html,
        triggers={
            "iqraSettingsUpdated": {"theme": next_theme},
            "iqraToast": "Mode Gelap aktif" if next_theme == "dark" else "Mode Kertas Cream aktif",
        },
    )


@app.route("/hx/font-scale", methods=["POST"])
def hx_font_scale():
    profile_id = get_profile_id()
    current = db.get_settings(profile_id)
    delta = request.form.get("delta", type=int, default=0)
    new_scale = max(1, min(4, current["font_scale"] + delta))
    settings = db.update_settings({"font_scale": new_scale}, profile_id)
    html = render_template("partials/font_controls.html", settings=settings)
    return hx_response(
        html,
        triggers={
            "iqraSettingsUpdated": {"font_scale": new_scale},
            "iqraToast": f"Ukuran huruf Arab: Level {new_scale}/4",
        },
    )


@app.route("/hx/page-status/<int:jilid>/<int:halaman>", methods=["POST"])
def hx_page_status(jilid: int, halaman: int):
    profile_id = get_profile_id()
    get_page_data(jilid, halaman)
    new_status = request.form.get("status", "lulus")
    current_prog = db.get_page_progress(jilid, halaman, profile_id)
    # Toggle off to learning if clicking the active status again
    if current_prog["status"] == new_status and new_status in ("lulus", "repeat"):
        new_status = "learning"

    db.set_page_status(jilid, halaman, new_status, profile_id)
    ctx = _reader_context(jilid, halaman, profile_id)
    toast_map = {
        "lulus": f"Halaman {halaman} ditandai Lulus",
        "repeat": f"Halaman {halaman} ditandai Perlu Latihan Ulang",
        "learning": f"Status Halaman {halaman} dikembalikan ke Sedang Dipelajari",
    }
    html = render_template("partials/reader_content.html", **ctx)
    return hx_response(html, triggers={"iqraToast": toast_map.get(new_status, "Progres diperbarui")})


@app.route("/hx/page-note/<int:jilid>/<int:halaman>", methods=["POST"])
def hx_page_note(jilid: int, halaman: int):
    profile_id = get_profile_id()
    get_page_data(jilid, halaman)
    note = request.form.get("note", "")
    db.set_page_note(jilid, halaman, note, profile_id)
    ctx = _reader_context(jilid, halaman, profile_id)
    html = render_template("partials/eval_box.html", **ctx)
    return hx_response(html, triggers={"iqraToast": "Catatan evaluasi disimpan"})


@app.route("/hx/block-tap/<int:jilid>/<int:halaman>/<block_id>", methods=["POST"])
def hx_block_tap(jilid: int, halaman: int, block_id: str):
    profile_id = get_profile_id()
    _, page = get_page_data(jilid, halaman)
    settings = db.get_settings(profile_id)

    target_block = None
    for row in page["baris"]:
        for blk in row:
            if blk["id"] == block_id:
                target_block = blk
                break
        if target_block:
            break
    if not target_block:
        abort(404)

    if settings["interaction_mode"] == "pointer":
        now_flagged = db.toggle_flagged_block(jilid, halaman, block_id, profile_id)
        html = render_template(
            "partials/block.html",
            block=target_block,
            jilid=jilid,
            halaman=halaman,
            settings=settings,
            is_repeat=now_flagged,
            is_active=True,
        )
        msg = "Blok ditandai perlu diulang" if now_flagged else "Tanda ulang dihapus"
        return hx_response(html, triggers={"iqraToast": msg})

    # Mode Santri (Audio): keep repeat state if any, return active block and play audio
    flagged = db.get_flagged_blocks(jilid, halaman, profile_id)
    html = render_template(
        "partials/block.html",
        block=target_block,
        jilid=jilid,
        halaman=halaman,
        settings=settings,
        is_repeat=block_id in flagged,
        is_active=True,
    )
    style = settings["audio_style"]
    tts_id = audio_engine.to_indonesian_phonetic(target_block.get("latin", ""))
    return hx_response(
        html,
        triggers={
            "iqraPlayAudio": {
                "url": f"{target_block['audio']}?style={style}",
                "blockId": block_id,
                "tts": tts_id if style != "ar_qari" else target_block["tts"],
                "style": style,
                "speed": float(settings["audio_speed"]),
            }
        },
    )


# ---------------------------------------------------------------------------
# Audio & PWA Routes
# ---------------------------------------------------------------------------


@app.route("/api/audio/<int:jilid>/<int:halaman>/<block_id>.mp3")
def serve_block_audio(jilid: int, halaman: int, block_id: str):
    profile_id = get_profile_id()
    style = request.args.get("style") or db.get_settings(profile_id)["audio_style"]
    style = audio_engine.normalize_style(style)

    _, page = get_page_data(jilid, halaman)
    ar_text = ""
    latin_text = ""
    if block_id == "intro":
        ar_text = page["instruksi"].get("tts") or page["instruksi"].get("teks_arab") or ""
        latin_text = page["instruksi"].get("latin") or ""
        if not latin_text and page["baris"]:
            latin_text = page["baris"][0][0].get("latin", "")
    else:
        for row in page["baris"]:
            for blk in row:
                if blk["id"] == block_id:
                    ar_text = blk.get("tts") or blk.get("ar") or ""
                    latin_text = blk.get("latin") or ""
                    break
            if ar_text or latin_text:
                break

    if style == "ar_qari":
        tts_text = ar_text
    else:
        tts_text = audio_engine.to_indonesian_phonetic(latin_text) or ar_text

    if not tts_text:
        abort(404)

    cache_path = audio_engine.audio_cache_path(jilid, halaman, block_id, style=style)
    ok = audio_engine.ensure_audio_file(tts_text, cache_path, style=style)
    if not ok:
        abort(503)

    resp = send_file(cache_path, mimetype="audio/mpeg")
    resp.headers["Cache-Control"] = "public, max-age=31536000"
    return resp


@app.route("/api/audio/makhraj/<int:idx>.mp3")
def serve_makhraj_audio(idx: int):
    profile_id = get_profile_id()
    style = request.args.get("style") or db.get_settings(profile_id)["audio_style"]
    style = audio_engine.normalize_style(style)

    letters = load_makhraj_data()
    if idx < 0 or idx >= len(letters):
        abort(404)
    item = letters[idx]
    if style == "ar_qari":
        tts_text = item["contoh"].replace("-", "، ")
    else:
        base = item["bunyi"].lower().replace("'", "")
        if base == "a":
            tts_text = "alif, a, i, u"
        else:
            stem = base[:-1] if base.endswith(("a", "o")) else base
            tts_text = f"{item['nama'].replace(chr(39), '')}, {base}, {stem}i, {stem}u"

    cache_path = audio_engine.makhraj_cache_path(idx, style=style)
    ok = audio_engine.ensure_audio_file(tts_text, cache_path, style=style)
    if not ok:
        abort(503)
    resp = send_file(cache_path, mimetype="audio/mpeg")
    resp.headers["Cache-Control"] = "public, max-age=31536000"
    return resp


@app.route("/manifest.json")
def manifest():
    return send_from_directory(os.path.join(BASE_DIR, "static"), "manifest.json", mimetype="application/manifest+json")


@app.route("/sw.js")
def service_worker():
    resp = send_from_directory(os.path.join(BASE_DIR, "static"), "sw.js", mimetype="application/javascript")
    resp.headers["Service-Worker-Allowed"] = "/"
    return resp


# Initialize database on startup
db.init_db()

if __name__ == "__main__":
    app.run(host="0.0.0.0", port=int(os.environ.get("PORT", 5000)), debug=True)
