use crate::models::{
    AllSummary, LearningHistoryEvent, LearningHistorySummary, PageProgress, RepeatRow,
    SyncFlagRow, SyncHistoryRow, SyncPayload, SyncProgressRow, SyncSettingRow, SyncUserRow,
    UserSettings,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self, rusqlite::Error> {
        let conn = Connection::open(path)?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.init_schema()?;
        Ok(db)
    }

    pub fn init_schema(&self) -> Result<(), rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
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

            CREATE TABLE IF NOT EXISTS sync_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            ",
        )?;
        let _ = conn.execute(
            "ALTER TABLE user_settings ADD COLUMN updated_at TEXT DEFAULT ''",
            [],
        );
        Ok(())
    }

    pub fn get_settings(&self, profile_id: &str) -> UserSettings {
        let mut s = UserSettings::default();
        let conn = self.conn.lock().unwrap();
        let mut stmt = match conn.prepare("SELECT key, value FROM user_settings WHERE profile_id = ?1") {
            Ok(st) => st,
            Err(_) => return s,
        };
        let rows = stmt.query_map(params![profile_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        });
        if let Ok(iter) = rows {
            for item in iter.flatten() {
                match item.0.as_str() {
                    "theme" => s.theme = item.1,
                    "font_scale" => {
                        if let Ok(v) = item.1.parse::<i32>() {
                            s.font_scale = v.clamp(1, 4);
                        }
                    }
                    "interaction_mode" => s.interaction_mode = item.1,
                    "audio_speed" => s.audio_speed = item.1,
                    "audio_style" => s.audio_style = item.1,
                    "show_latin" => s.show_latin = item.1 == "1",
                    "last_jilid" => {
                        if let Ok(v) = item.1.parse::<i32>() {
                            s.last_jilid = v.clamp(1, 6);
                        }
                    }
                    "last_halaman" => {
                        if let Ok(v) = item.1.parse::<i32>() {
                            s.last_halaman = v.max(1);
                        }
                    }
                    "seen_tribute" => s.seen_tribute = item.1 == "1",
                    _ => {}
                }
            }
        }
        s
    }

    pub fn update_settings(&self, profile_id: &str, updates: &[(&str, &str)]) -> UserSettings {
        {
            let conn = self.conn.lock().unwrap();
            for (k, v) in updates {
                let _ = conn.execute(
                    "
                    INSERT INTO user_settings (profile_id, key, value, updated_at)
                    VALUES (?1, ?2, ?3, CURRENT_TIMESTAMP)
                    ON CONFLICT(profile_id, key) DO UPDATE SET
                        value = excluded.value,
                        updated_at = CURRENT_TIMESTAMP
                    ",
                    params![profile_id, k, v],
                );
            }
        }
        self.get_settings(profile_id)
    }

    pub fn record_history(
        &self,
        profile_id: &str,
        jilid: i32,
        halaman: i32,
        action: &str,
        detail: &str,
        dedupe_read: bool,
    ) {
        let conn = self.conn.lock().unwrap();
        if dedupe_read && action == "read" {
            let last: Option<(i32, i32, String)> = conn
                .query_row(
                    "SELECT jilid, halaman, action FROM learning_history WHERE profile_id = ?1 ORDER BY id DESC LIMIT 1",
                    params![profile_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .unwrap_or(None);
            if let Some((lj, lh, la)) = last {
                if lj == jilid && lh == halaman && la == "read" {
                    return;
                }
            }
        }
        let _ = conn.execute(
            "INSERT INTO learning_history (profile_id, jilid, halaman, action, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![profile_id, jilid, halaman, action, detail],
        );
    }

    pub fn touch_page_read(&self, profile_id: &str, jilid: i32, halaman: i32) {
        let j_str = jilid.to_string();
        let h_str = halaman.to_string();
        self.update_settings(profile_id, &[("last_jilid", &j_str), ("last_halaman", &h_str)]);
        {
            let conn = self.conn.lock().unwrap();
            let _ = conn.execute(
                "
                INSERT INTO page_progress (profile_id, jilid, halaman, status)
                VALUES (?1, ?2, ?3, 'learning')
                ON CONFLICT(profile_id, jilid, halaman) DO UPDATE
                SET updated_at = CURRENT_TIMESTAMP
                ",
                params![profile_id, jilid, halaman],
            );
        }
        self.record_history(profile_id, jilid, halaman, "read", "", true);
    }

    pub fn set_page_status(&self, profile_id: &str, jilid: i32, halaman: i32, status: &str) {
        if !matches!(status, "unread" | "learning" | "lulus" | "repeat") {
            return;
        }
        {
            let conn = self.conn.lock().unwrap();
            let _ = conn.execute(
                "
                INSERT INTO page_progress (profile_id, jilid, halaman, status)
                VALUES (?1, ?2, ?3, ?4)
                ON CONFLICT(profile_id, jilid, halaman) DO UPDATE
                SET status = excluded.status, updated_at = CURRENT_TIMESTAMP
                ",
                params![profile_id, jilid, halaman, status],
            );
        }
        self.record_history(profile_id, jilid, halaman, status, "", false);
    }

    pub fn set_page_note(&self, profile_id: &str, jilid: i32, halaman: i32, note: &str) {
        let clean = note.trim();
        {
            let conn = self.conn.lock().unwrap();
            let _ = conn.execute(
                "
                INSERT INTO page_progress (profile_id, jilid, halaman, status, note)
                VALUES (?1, ?2, ?3, 'learning', ?4)
                ON CONFLICT(profile_id, jilid, halaman) DO UPDATE
                SET note = excluded.note, updated_at = CURRENT_TIMESTAMP
                ",
                params![profile_id, jilid, halaman, clean],
            );
        }
        if !clean.is_empty() {
            self.record_history(profile_id, jilid, halaman, "note", clean, false);
        }
    }

    pub fn get_page_progress(&self, profile_id: &str, jilid: i32, halaman: i32) -> PageProgress {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT status, note, updated_at FROM page_progress WHERE profile_id = ?1 AND jilid = ?2 AND halaman = ?3",
            params![profile_id, jilid, halaman],
            |r| {
                Ok(PageProgress {
                    status: r.get(0)?,
                    note: r.get(1)?,
                    updated_at: r.get(2)?,
                })
            },
        )
        .optional()
        .unwrap_or(None)
        .unwrap_or(PageProgress {
            status: "unread".to_string(),
            note: String::new(),
            updated_at: None,
        })
    }

    pub fn get_jilid_progress_map(&self, profile_id: &str, jilid: i32) -> HashMap<i32, String> {
        let mut map = HashMap::new();
        let conn = self.conn.lock().unwrap();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT halaman, status FROM page_progress WHERE profile_id = ?1 AND jilid = ?2",
        ) {
            if let Ok(rows) = stmt.query_map(params![profile_id, jilid], |r| {
                Ok((r.get::<_, i32>(0)?, r.get::<_, String>(1)?))
            }) {
                for (h, st) in rows.flatten() {
                    map.insert(h, st);
                }
            }
        }
        map
    }

    pub fn get_all_summary(&self, profile_id: &str) -> AllSummary {
        let mut lulus_per_jilid: HashMap<i32, i32> = (1..=6).map(|j| (j, 0)).collect();
        let mut repeat_pages = Vec::new();
        let mut total_lulus = 0;

        let conn = self.conn.lock().unwrap();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT jilid, halaman, status, note FROM page_progress WHERE profile_id = ?1",
        ) {
            if let Ok(rows) = stmt.query_map(params![profile_id], |r| {
                Ok(RepeatRow {
                    jilid: r.get(0)?,
                    halaman: r.get(1)?,
                    status: r.get(2)?,
                    note: r.get(3)?,
                })
            }) {
                for row in rows.flatten() {
                    if row.status == "lulus" {
                        *lulus_per_jilid.entry(row.jilid).or_insert(0) += 1;
                        total_lulus += 1;
                    } else if row.status == "repeat" {
                        repeat_pages.push(row);
                    }
                }
            }
        }

        AllSummary {
            lulus_per_jilid,
            total_lulus,
            repeat_pages,
        }
    }

    pub fn get_learning_history(&self, profile_id: &str, limit: usize) -> LearningHistorySummary {
        let conn = self.conn.lock().unwrap();
        let mut events = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "
            SELECT id, jilid, halaman, action, detail, created_at
            FROM learning_history
            WHERE profile_id = ?1
            ORDER BY id DESC
            LIMIT ?2
            ",
        ) {
            if let Ok(rows) = stmt.query_map(params![profile_id, limit as i64], |r| {
                Ok(LearningHistoryEvent {
                    id: r.get(0)?,
                    jilid: r.get(1)?,
                    halaman: r.get(2)?,
                    action: r.get(3)?,
                    detail: r.get(4)?,
                    created_at: r.get(5)?,
                })
            }) {
                for ev in rows.flatten() {
                    events.push(ev);
                }
            }
        }

        let (total_events, active_days) = conn
            .query_row(
                "SELECT COUNT(*), COUNT(DISTINCT DATE(created_at)) FROM learning_history WHERE profile_id = ?1",
                params![profile_id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .unwrap_or((0, 0));

        LearningHistorySummary {
            events,
            total_events,
            active_days,
        }
    }

    pub fn get_flagged_blocks(&self, profile_id: &str, jilid: i32, halaman: i32) -> HashSet<String> {
        let mut set = HashSet::new();
        let conn = self.conn.lock().unwrap();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT block_id FROM flagged_blocks WHERE profile_id = ?1 AND jilid = ?2 AND halaman = ?3",
        ) {
            if let Ok(rows) = stmt.query_map(params![profile_id, jilid, halaman], |r| r.get::<_, String>(0)) {
                for b in rows.flatten() {
                    set.insert(b);
                }
            }
        }
        set
    }

    pub fn toggle_flagged_block(&self, profile_id: &str, jilid: i32, halaman: i32, block_id: &str) -> bool {
        let conn = self.conn.lock().unwrap();
        let exists: Option<i32> = conn
            .query_row(
                "SELECT 1 FROM flagged_blocks WHERE profile_id = ?1 AND jilid = ?2 AND halaman = ?3 AND block_id = ?4",
                params![profile_id, jilid, halaman, block_id],
                |r| r.get(0),
            )
            .optional()
            .unwrap_or(None);

        if exists.is_some() {
            let _ = conn.execute(
                "DELETE FROM flagged_blocks WHERE profile_id = ?1 AND jilid = ?2 AND halaman = ?3 AND block_id = ?4",
                params![profile_id, jilid, halaman, block_id],
            );
            false
        } else {
            let _ = conn.execute(
                "INSERT INTO flagged_blocks (profile_id, jilid, halaman, block_id) VALUES (?1, ?2, ?3, ?4)",
                params![profile_id, jilid, halaman, block_id],
            );
            true
        }
    }

    pub fn upsert_google_user(&self, google_sub: &str, email: &str, name: &str, picture: &str) -> String {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "
            INSERT INTO users (google_sub, email, name, picture, last_login_at)
            VALUES (?1, ?2, ?3, ?4, CURRENT_TIMESTAMP)
            ON CONFLICT(google_sub) DO UPDATE SET
                email = excluded.email,
                name = excluded.name,
                picture = excluded.picture,
                last_login_at = CURRENT_TIMESTAMP
            ",
            params![google_sub, email, name, picture],
        );
        format!("google:{}", google_sub)
    }

    pub fn merge_guest_profile(&self, guest_profile_id: &str, target_profile_id: &str) {
        if guest_profile_id.is_empty() || guest_profile_id == target_profile_id {
            return;
        }
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "
            INSERT OR IGNORE INTO user_settings (profile_id, key, value)
            SELECT ?1, key, value FROM user_settings WHERE profile_id = ?2
            ",
            params![target_profile_id, guest_profile_id],
        );
        let _ = conn.execute(
            "
            INSERT INTO page_progress (profile_id, jilid, halaman, status, note, updated_at)
            SELECT ?1, jilid, halaman, status, note, updated_at
            FROM page_progress WHERE profile_id = ?2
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
            ",
            params![target_profile_id, guest_profile_id],
        );
        let _ = conn.execute(
            "
            INSERT OR IGNORE INTO flagged_blocks (profile_id, jilid, halaman, block_id, created_at)
            SELECT ?1, jilid, halaman, block_id, created_at
            FROM flagged_blocks WHERE profile_id = ?2
            ",
            params![target_profile_id, guest_profile_id],
        );
        let _ = conn.execute(
            "UPDATE learning_history SET profile_id = ?1 WHERE profile_id = ?2",
            params![target_profile_id, guest_profile_id],
        );
    }

    pub fn get_sync_meta(&self, key: &str) -> Option<String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT value FROM sync_meta WHERE key = ?1",
            params![key],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
    }

    pub fn set_sync_meta(&self, key: &str, value: &str) {
        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO sync_meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        );
    }

    pub fn export_sync_data(&self, since: Option<&str>) -> Result<SyncPayload, rusqlite::Error> {
        let conn = self.conn.lock().unwrap();
        let server_time: String = conn.query_row("SELECT datetime('now')", [], |r| r.get(0))?;
        let since_val = since.unwrap_or("").trim();

        let mut users = Vec::new();
        {
            let mut stmt = if since_val.is_empty() {
                conn.prepare("SELECT google_sub, email, name, picture, COALESCE(created_at, ''), COALESCE(last_login_at, '') FROM users")?
            } else {
                conn.prepare("SELECT google_sub, email, name, picture, COALESCE(created_at, ''), COALESCE(last_login_at, '') FROM users WHERE COALESCE(last_login_at, '') >= ?1")?
            };
            let mapper = |r: &rusqlite::Row| {
                Ok(SyncUserRow {
                    google_sub: r.get(0)?,
                    email: r.get(1)?,
                    name: r.get(2)?,
                    picture: r.get(3)?,
                    created_at: r.get(4)?,
                    last_login_at: r.get(5)?,
                })
            };
            let rows = if since_val.is_empty() {
                stmt.query_map([], mapper)?
            } else {
                stmt.query_map(params![since_val], mapper)?
            };
            for row in rows.flatten() {
                users.push(row);
            }
        }

        let mut user_settings = Vec::new();
        {
            let mut stmt = if since_val.is_empty() {
                conn.prepare("SELECT profile_id, key, value, COALESCE(updated_at, '') FROM user_settings")?
            } else {
                conn.prepare("SELECT profile_id, key, value, COALESCE(updated_at, '') FROM user_settings WHERE COALESCE(updated_at, '') = '' OR updated_at >= ?1")?
            };
            let mapper = |r: &rusqlite::Row| {
                Ok(SyncSettingRow {
                    profile_id: r.get(0)?,
                    key: r.get(1)?,
                    value: r.get(2)?,
                    updated_at: r.get(3)?,
                })
            };
            let rows = if since_val.is_empty() {
                stmt.query_map([], mapper)?
            } else {
                stmt.query_map(params![since_val], mapper)?
            };
            for row in rows.flatten() {
                user_settings.push(row);
            }
        }

        let mut page_progress = Vec::new();
        {
            let mut stmt = if since_val.is_empty() {
                conn.prepare("SELECT profile_id, jilid, halaman, status, note, COALESCE(updated_at, '') FROM page_progress")?
            } else {
                conn.prepare("SELECT profile_id, jilid, halaman, status, note, COALESCE(updated_at, '') FROM page_progress WHERE COALESCE(updated_at, '') >= ?1")?
            };
            let mapper = |r: &rusqlite::Row| {
                Ok(SyncProgressRow {
                    profile_id: r.get(0)?,
                    jilid: r.get(1)?,
                    halaman: r.get(2)?,
                    status: r.get(3)?,
                    note: r.get(4)?,
                    updated_at: r.get(5)?,
                })
            };
            let rows = if since_val.is_empty() {
                stmt.query_map([], mapper)?
            } else {
                stmt.query_map(params![since_val], mapper)?
            };
            for row in rows.flatten() {
                page_progress.push(row);
            }
        }

        let mut flagged_blocks = Vec::new();
        {
            let mut stmt = if since_val.is_empty() {
                conn.prepare("SELECT profile_id, jilid, halaman, block_id, COALESCE(created_at, '') FROM flagged_blocks")?
            } else {
                conn.prepare("SELECT profile_id, jilid, halaman, block_id, COALESCE(created_at, '') FROM flagged_blocks WHERE COALESCE(created_at, '') >= ?1")?
            };
            let mapper = |r: &rusqlite::Row| {
                Ok(SyncFlagRow {
                    profile_id: r.get(0)?,
                    jilid: r.get(1)?,
                    halaman: r.get(2)?,
                    block_id: r.get(3)?,
                    created_at: r.get(4)?,
                })
            };
            let rows = if since_val.is_empty() {
                stmt.query_map([], mapper)?
            } else {
                stmt.query_map(params![since_val], mapper)?
            };
            for row in rows.flatten() {
                flagged_blocks.push(row);
            }
        }

        let mut learning_history = Vec::new();
        {
            let mut stmt = if since_val.is_empty() {
                conn.prepare("SELECT profile_id, jilid, halaman, action, detail, COALESCE(created_at, '') FROM learning_history")?
            } else {
                conn.prepare("SELECT profile_id, jilid, halaman, action, detail, COALESCE(created_at, '') FROM learning_history WHERE COALESCE(created_at, '') >= ?1")?
            };
            let mapper = |r: &rusqlite::Row| {
                Ok(SyncHistoryRow {
                    profile_id: r.get(0)?,
                    jilid: r.get(1)?,
                    halaman: r.get(2)?,
                    action: r.get(3)?,
                    detail: r.get(4)?,
                    created_at: r.get(5)?,
                })
            };
            let rows = if since_val.is_empty() {
                stmt.query_map([], mapper)?
            } else {
                stmt.query_map(params![since_val], mapper)?
            };
            for row in rows.flatten() {
                learning_history.push(row);
            }
        }

        Ok(SyncPayload {
            server_time,
            users,
            user_settings,
            page_progress,
            flagged_blocks,
            learning_history,
            audio_files: Vec::new(),
        })
    }

    pub fn import_sync_data(&self, payload: &SyncPayload) -> Result<usize, rusqlite::Error> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let mut count = 0usize;

        for u in &payload.users {
            count += tx.execute(
                "
                INSERT INTO users (google_sub, email, name, picture, created_at, last_login_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ON CONFLICT(google_sub) DO UPDATE SET
                    email = excluded.email,
                    name = excluded.name,
                    picture = excluded.picture,
                    last_login_at = excluded.last_login_at
                WHERE COALESCE(excluded.last_login_at, '') > COALESCE(users.last_login_at, '')
                ",
                params![u.google_sub, u.email, u.name, u.picture, u.created_at, u.last_login_at],
            )?;
        }

        for s in &payload.user_settings {
            count += tx.execute(
                "
                INSERT INTO user_settings (profile_id, key, value, updated_at)
                VALUES (?1, ?2, ?3, ?4)
                ON CONFLICT(profile_id, key) DO UPDATE SET
                    value = excluded.value,
                    updated_at = excluded.updated_at
                WHERE COALESCE(excluded.updated_at, '') > COALESCE(user_settings.updated_at, '')
                ",
                params![s.profile_id, s.key, s.value, s.updated_at],
            )?;
        }

        for p in &payload.page_progress {
            count += tx.execute(
                "
                INSERT INTO page_progress (profile_id, jilid, halaman, status, note, updated_at)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                ON CONFLICT(profile_id, jilid, halaman) DO UPDATE SET
                    status = excluded.status,
                    note = excluded.note,
                    updated_at = excluded.updated_at
                WHERE COALESCE(excluded.updated_at, '') > COALESCE(page_progress.updated_at, '')
                ",
                params![p.profile_id, p.jilid, p.halaman, p.status, p.note, p.updated_at],
            )?;
        }

        for f in &payload.flagged_blocks {
            count += tx.execute(
                "
                INSERT OR IGNORE INTO flagged_blocks (profile_id, jilid, halaman, block_id, created_at)
                VALUES (?1, ?2, ?3, ?4, ?5)
                ",
                params![f.profile_id, f.jilid, f.halaman, f.block_id, f.created_at],
            )?;
        }

        for h in &payload.learning_history {
            count += tx.execute(
                "
                INSERT INTO learning_history (profile_id, jilid, halaman, action, detail, created_at)
                SELECT ?1, ?2, ?3, ?4, ?5, ?6
                WHERE NOT EXISTS (
                    SELECT 1 FROM learning_history
                    WHERE profile_id = ?1 AND jilid = ?2 AND halaman = ?3
                      AND action = ?4 AND detail = ?5 AND COALESCE(created_at, '') = ?6
                )
                ",
                params![h.profile_id, h.jilid, h.halaman, h.action, h.detail, h.created_at],
            )?;
        }

        tx.commit()?;
        Ok(count)
    }
}
