"""SQLite persistence layer for Iqra Digital Web App (Progress, Settings, History & Users)."""

import os
import sqlite3
from contextlib import contextmanager
from typing import Any

DEFAULT_SETTINGS = {
    "theme": "cream",
    "font_scale": "2",
    "interaction_mode": "audio",  # 'audio' (Santri) or 'pointer' (Ustadz)
    "audio_speed": "1.0",
    "audio_style": "id_male",     # 'id_male', 'id_female', or 'ar_qari'
    "show_latin": "0",
    "last_jilid": "1",
    "last_halaman": "1",
    "seen_tribute": "0",
}


def get_db_path() -> str:
    return os.environ.get("IQRA_DB_PATH", os.path.join(os.path.dirname(__file__), "iqra_progress.db"))


@contextmanager
def get_conn():
    conn = sqlite3.connect(get_db_path())
    conn.row_factory = sqlite3.Row
    try:
        yield conn
        conn.commit()
    finally:
        conn.close()


def init_db() -> None:
    """Create database tables if they do not exist."""
    with get_conn() as conn:
        conn.executescript(
            """
            CREATE TABLE IF NOT EXISTS users (
                google_sub TEXT PRIMARY KEY,
                email TEXT NOT NULL,
                name TEXT NOT NULL,
                picture TEXT NOT NULL DEFAULT '',
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                last_login_at DATETIME DEFAULT CURRENT_TIMESTAMP
            );

            CREATE TABLE IF NOT EXISTS user_settings (
                profile_id TEXT NOT NULL,
                key TEXT NOT NULL,
                value TEXT NOT NULL,
                PRIMARY KEY (profile_id, key)
            );

            CREATE TABLE IF NOT EXISTS page_progress (
                profile_id TEXT NOT NULL,
                jilid INTEGER NOT NULL,
                halaman INTEGER NOT NULL,
                status TEXT NOT NULL DEFAULT 'learning',
                note TEXT NOT NULL DEFAULT '',
                updated_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                PRIMARY KEY (profile_id, jilid, halaman)
            );

            CREATE TABLE IF NOT EXISTS flagged_blocks (
                profile_id TEXT NOT NULL,
                jilid INTEGER NOT NULL,
                halaman INTEGER NOT NULL,
                block_id TEXT NOT NULL,
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
                PRIMARY KEY (profile_id, jilid, halaman, block_id)
            );

            CREATE TABLE IF NOT EXISTS learning_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                profile_id TEXT NOT NULL,
                jilid INTEGER NOT NULL,
                halaman INTEGER NOT NULL,
                action TEXT NOT NULL,
                detail TEXT NOT NULL DEFAULT '',
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP
            );

            CREATE INDEX IF NOT EXISTS idx_history_profile_time
            ON learning_history (profile_id, created_at DESC, id DESC);
            """
        )


def get_settings(profile_id: str = "default") -> dict[str, Any]:
    settings = dict(DEFAULT_SETTINGS)
    with get_conn() as conn:
        rows = conn.execute(
            "SELECT key, value FROM user_settings WHERE profile_id = ?",
            (profile_id,),
        ).fetchall()
        for row in rows:
            settings[row["key"]] = row["value"]
    return {
        "theme": settings["theme"],
        "font_scale": int(settings["font_scale"]),
        "interaction_mode": settings["interaction_mode"],
        "audio_speed": settings["audio_speed"],
        "audio_style": settings["audio_style"],
        "show_latin": settings["show_latin"] == "1",
        "last_jilid": int(settings["last_jilid"]),
        "last_halaman": int(settings["last_halaman"]),
        "seen_tribute": settings["seen_tribute"] == "1",
    }


def update_settings(updates: dict[str, Any], profile_id: str = "default") -> dict[str, Any]:
    with get_conn() as conn:
        for key, value in updates.items():
            if key in DEFAULT_SETTINGS:
                conn.execute(
                    """
                    INSERT INTO user_settings (profile_id, key, value)
                    VALUES (?, ?, ?)
                    ON CONFLICT(profile_id, key) DO UPDATE SET value = excluded.value
                    """,
                    (profile_id, key, str(value)),
                )
    return get_settings(profile_id)


def record_history(
    profile_id: str,
    jilid: int,
    halaman: int,
    action: str,
    detail: str = "",
    dedupe_read: bool = False,
) -> None:
    """Append a learning event to learning_history."""
    with get_conn() as conn:
        if dedupe_read and action == "read":
            last = conn.execute(
                """
                SELECT jilid, halaman, action FROM learning_history
                WHERE profile_id = ?
                ORDER BY id DESC LIMIT 1
                """,
                (profile_id,),
            ).fetchone()
            if last and last["jilid"] == jilid and last["halaman"] == halaman and last["action"] == "read":
                return
        conn.execute(
            """
            INSERT INTO learning_history (profile_id, jilid, halaman, action, detail)
            VALUES (?, ?, ?, ?, ?)
            """,
            (profile_id, jilid, halaman, action, detail),
        )


def touch_page_read(jilid: int, halaman: int, profile_id: str = "default") -> None:
    """Record last read position, mark unread pages as learning, and log reading history."""
    update_settings({"last_jilid": jilid, "last_halaman": halaman}, profile_id)
    with get_conn() as conn:
        conn.execute(
            """
            INSERT INTO page_progress (profile_id, jilid, halaman, status)
            VALUES (?, ?, ?, 'learning')
            ON CONFLICT(profile_id, jilid, halaman) DO UPDATE
            SET updated_at = CURRENT_TIMESTAMP
            """,
            (profile_id, jilid, halaman),
        )
    record_history(profile_id, jilid, halaman, "read", dedupe_read=True)


def set_page_status(jilid: int, halaman: int, status: str, profile_id: str = "default") -> None:
    if status not in ("unread", "learning", "lulus", "repeat"):
        return
    with get_conn() as conn:
        conn.execute(
            """
            INSERT INTO page_progress (profile_id, jilid, halaman, status)
            VALUES (?, ?, ?, ?)
            ON CONFLICT(profile_id, jilid, halaman) DO UPDATE
            SET status = excluded.status, updated_at = CURRENT_TIMESTAMP
            """,
            (profile_id, jilid, halaman, status),
        )
    record_history(profile_id, jilid, halaman, status)


def set_page_note(jilid: int, halaman: int, note: str, profile_id: str = "default") -> None:
    clean = note.strip()
    with get_conn() as conn:
        conn.execute(
            """
            INSERT INTO page_progress (profile_id, jilid, halaman, status, note)
            VALUES (?, ?, ?, 'learning', ?)
            ON CONFLICT(profile_id, jilid, halaman) DO UPDATE
            SET note = excluded.note, updated_at = CURRENT_TIMESTAMP
            """,
            (profile_id, jilid, halaman, clean),
        )
    if clean:
        record_history(profile_id, jilid, halaman, "note", clean)


def get_page_progress(jilid: int, halaman: int, profile_id: str = "default") -> dict[str, Any]:
    with get_conn() as conn:
        row = conn.execute(
            "SELECT status, note, updated_at FROM page_progress WHERE profile_id = ? AND jilid = ? AND halaman = ?",
            (profile_id, jilid, halaman),
        ).fetchone()
        if row:
            return dict(row)
    return {"status": "unread", "note": "", "updated_at": None}


def get_jilid_progress_map(jilid: int, profile_id: str = "default") -> dict[int, dict[str, Any]]:
    with get_conn() as conn:
        rows = conn.execute(
            "SELECT halaman, status, note FROM page_progress WHERE profile_id = ? AND jilid = ?",
            (profile_id, jilid),
        ).fetchall()
        return {row["halaman"]: {"status": row["status"], "note": row["note"]} for row in rows}


def get_all_summary(profile_id: str = "default") -> dict[str, Any]:
    with get_conn() as conn:
        rows = conn.execute(
            "SELECT jilid, halaman, status, note, updated_at FROM page_progress WHERE profile_id = ?",
            (profile_id,),
        ).fetchall()
    lulus_per_jilid = {j: 0 for j in range(1, 7)}
    repeat_pages = []
    total_lulus = 0
    for row in rows:
        j = row["jilid"]
        if row["status"] == "lulus":
            lulus_per_jilid[j] = lulus_per_jilid.get(j, 0) + 1
            total_lulus += 1
        elif row["status"] == "repeat":
            repeat_pages.append(dict(row))
    return {
        "lulus_per_jilid": lulus_per_jilid,
        "total_lulus": total_lulus,
        "repeat_pages": repeat_pages,
    }


def get_learning_history(profile_id: str = "default", limit: int = 80) -> dict[str, Any]:
    with get_conn() as conn:
        rows = conn.execute(
            """
            SELECT id, jilid, halaman, action, detail, created_at
            FROM learning_history
            WHERE profile_id = ?
            ORDER BY id DESC
            LIMIT ?
            """,
            (profile_id, limit),
        ).fetchall()
        stats = conn.execute(
            """
            SELECT
                COUNT(*) AS total_events,
                COUNT(DISTINCT DATE(created_at)) AS active_days
            FROM learning_history
            WHERE profile_id = ?
            """,
            (profile_id,),
        ).fetchone()
    return {
        "events": [dict(r) for r in rows],
        "total_events": stats["total_events"] if stats else 0,
        "active_days": stats["active_days"] if stats else 0,
    }


def get_flagged_blocks(jilid: int, halaman: int, profile_id: str = "default") -> set[str]:
    with get_conn() as conn:
        rows = conn.execute(
            "SELECT block_id FROM flagged_blocks WHERE profile_id = ? AND jilid = ? AND halaman = ?",
            (profile_id, jilid, halaman),
        ).fetchall()
        return {row["block_id"] for row in rows}


def toggle_flagged_block(jilid: int, halaman: int, block_id: str, profile_id: str = "default") -> bool:
    """Toggle repeat flag on a block; returns True if now flagged."""
    with get_conn() as conn:
        exists = conn.execute(
            "SELECT 1 FROM flagged_blocks WHERE profile_id = ? AND jilid = ? AND halaman = ? AND block_id = ?",
            (profile_id, jilid, halaman, block_id),
        ).fetchone()
        if exists:
            conn.execute(
                "DELETE FROM flagged_blocks WHERE profile_id = ? AND jilid = ? AND halaman = ? AND block_id = ?",
                (profile_id, jilid, halaman, block_id),
            )
            return False
        conn.execute(
            "INSERT INTO flagged_blocks (profile_id, jilid, halaman, block_id) VALUES (?, ?, ?, ?)",
            (profile_id, jilid, halaman, block_id),
        )
        return True


def upsert_google_user(google_sub: str, email: str, name: str, picture: str = "") -> str:
    """Create or update a Google user and return its profile_id."""
    with get_conn() as conn:
        conn.execute(
            """
            INSERT INTO users (google_sub, email, name, picture, last_login_at)
            VALUES (?, ?, ?, ?, CURRENT_TIMESTAMP)
            ON CONFLICT(google_sub) DO UPDATE SET
                email = excluded.email,
                name = excluded.name,
                picture = excluded.picture,
                last_login_at = CURRENT_TIMESTAMP
            """,
            (google_sub, email, name, picture),
        )
    return f"google:{google_sub}"


def merge_guest_profile(guest_profile_id: str, target_profile_id: str) -> None:
    """Merge guest progress, settings, flagged blocks, and learning history into an authenticated profile."""
    if not guest_profile_id or guest_profile_id == target_profile_id:
        return
    with get_conn() as conn:
        conn.execute(
            """
            INSERT OR IGNORE INTO user_settings (profile_id, key, value)
            SELECT ?, key, value FROM user_settings WHERE profile_id = ?
            """,
            (target_profile_id, guest_profile_id),
        )
        conn.execute(
            """
            INSERT INTO page_progress (profile_id, jilid, halaman, status, note, updated_at)
            SELECT ?, jilid, halaman, status, note, updated_at
            FROM page_progress WHERE profile_id = ?
            ON CONFLICT(profile_id, jilid, halaman) DO UPDATE SET
                status = CASE
                    WHEN excluded.status = 'lulus' THEN 'lulus'
                    WHEN page_progress.status = 'lulus' THEN 'lulus'
                    ELSE excluded.status
                END,
                note = CASE
                    WHEN page_progress.note = '' THEN excluded.note
                    ELSE page_progress.note
                END
            """,
            (target_profile_id, guest_profile_id),
        )
        conn.execute(
            """
            INSERT OR IGNORE INTO flagged_blocks (profile_id, jilid, halaman, block_id, created_at)
            SELECT ?, jilid, halaman, block_id, created_at
            FROM flagged_blocks WHERE profile_id = ?
            """,
            (target_profile_id, guest_profile_id),
        )
        conn.execute(
            """
            UPDATE learning_history SET profile_id = ? WHERE profile_id = ?
            """,
            (target_profile_id, guest_profile_id),
        )
