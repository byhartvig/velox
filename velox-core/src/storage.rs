use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};

use crate::t3::{ThreadLink, loopback_origin};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub visit_count: i64,
    pub last_visited_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabGroupRecord {
    pub id: String,
    pub name: String,
    pub collapsed: bool,
    pub position: i64,
    /// Hex color (e.g. "#3B82F6"), see [`GROUP_COLORS`].
    #[serde(default = "default_group_color")]
    pub color: String,
    /// Lucide icon name (e.g. "folder", "briefcase").
    #[serde(default = "default_group_icon")]
    pub icon: String,
}

/// Curated, calm group palette (name, hex). Custom hex values are also allowed.
pub const GROUP_COLORS: &[(&str, &str)] = &[
    ("Gray", "#8A8F98"),
    ("Blue", "#3B82F6"),
    ("Purple", "#8B5CF6"),
    ("Pink", "#EC4899"),
    ("Red", "#EF4444"),
    ("Orange", "#F97316"),
    ("Yellow", "#EAB308"),
    ("Green", "#22C55E"),
    ("Teal", "#14B8A6"),
];

pub fn default_group_color() -> String {
    "#3B82F6".to_string()
}

pub fn default_group_icon() -> String {
    "folder".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersistedTab {
    pub id: String,
    pub group_id: Option<String>,
    pub url: String,
    pub title: String,
    pub position: i64,
    pub pinned: bool,
    pub scroll_y: f64,
    /// Unix seconds of last activation (for auto-archive)
    #[serde(default)]
    pub last_active_at: i64,
    #[serde(default = "default_space")]
    pub space_id: String,
}

pub fn default_space() -> String {
    "default".into()
}

/// A page found by content search.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageHit {
    pub url: String,
    pub title: String,
    /// Short text around the match
    pub snippet: String,
    pub updated_at: i64,
}

/// A page saved for later, with its reader text and an optional AI summary.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaterItem {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub host: String,
    pub excerpt: String,
    pub summary: String,
    pub saved_at: i64,
    pub read: bool,
}

#[derive(Debug, Clone)]
pub struct T3Pin {
    pub id: i64,
    pub environment_id: String,
    pub thread_id: String,
    pub url: String,
    /// Thread title when it was pinned (empty for older pins).
    pub title: String,
    /// Lucide icon name for the dock (empty = default for this pin).
    pub icon: String,
    /// Hex color for the dock (empty = default for this pin).
    pub color: String,
}

impl T3Pin {
    pub fn name(&self) -> String {
        fn shorten(text: &str, chars: usize) -> String {
            let mut short: String = text.chars().take(chars).collect();
            if short.len() < text.len() {
                short.push('…');
            }
            short
        }

        if !self.title.trim().is_empty() {
            return shorten(self.title.trim(), 60);
        }
        format!("T3 · {} · {}", shorten(&self.thread_id, 16), shorten(&self.environment_id, 8))
    }
}

pub struct BrowserStorage {
    conn: Connection,
}

impl BrowserStorage {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| e.to_string())?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| e.to_string())?;
        // Keep SQLite cache tiny (~1 MB) for ultra-low RAM
        conn.pragma_update(None, "cache_size", -1024i64)
            .map_err(|e| e.to_string())?;

        let storage = Self { conn };
        storage.init_schema()?;
        Ok(storage)
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory().map_err(|e| e.to_string())?;
        let storage = Self { conn };
        storage.init_schema()?;
        Ok(storage)
    }

    fn init_schema(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS history (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    url TEXT NOT NULL UNIQUE,
                    title TEXT NOT NULL DEFAULT '',
                    visit_count INTEGER NOT NULL DEFAULT 1,
                    last_visited_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_history_last_visited
                    ON history(last_visited_at DESC);

                CREATE TABLE IF NOT EXISTS tab_groups (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    collapsed INTEGER NOT NULL DEFAULT 0,
                    position INTEGER NOT NULL DEFAULT 0,
                    color TEXT NOT NULL DEFAULT '#3B82F6',
                    icon TEXT NOT NULL DEFAULT 'folder'
                );

                CREATE TABLE IF NOT EXISTS favorites (
                    url TEXT PRIMARY KEY,
                    title TEXT NOT NULL DEFAULT '',
                    created_at INTEGER NOT NULL DEFAULT 0
                );

                CREATE TABLE IF NOT EXISTS t3_loopback_origins (
                    origin TEXT PRIMARY KEY NOT NULL
                );

                CREATE TABLE IF NOT EXISTS t3_launcher_preferences (
                    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
                    origin TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS t3_launcher_stores (
                    origin TEXT PRIMARY KEY NOT NULL,
                    identifier TEXT NOT NULL UNIQUE
                );

                CREATE TABLE IF NOT EXISTS t3_thread_pins (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    space_id TEXT NOT NULL,
                    environment_id TEXT NOT NULL,
                    thread_id TEXT NOT NULL,
                    url TEXT NOT NULL,
                    UNIQUE(space_id, environment_id, thread_id)
                );

                CREATE TABLE IF NOT EXISTS t3_agent_bindings (
                    origin TEXT NOT NULL,
                    environment_id TEXT NOT NULL,
                    thread_id TEXT NOT NULL,
                    space_id TEXT NOT NULL,
                    PRIMARY KEY(origin, environment_id, thread_id)
                );

                CREATE TABLE IF NOT EXISTS t3_agent_events (
                    origin TEXT NOT NULL,
                    environment_id TEXT NOT NULL,
                    thread_id TEXT NOT NULL,
                    event_id TEXT NOT NULL,
                    seen INTEGER NOT NULL,
                    PRIMARY KEY(origin, environment_id, thread_id, event_id)
                );

                CREATE TABLE IF NOT EXISTS t3_web_stores (
                    origin TEXT NOT NULL,
                    environment_id TEXT NOT NULL,
                    identifier TEXT NOT NULL UNIQUE,
                    PRIMARY KEY(origin, environment_id)
                );

                CREATE TABLE IF NOT EXISTS session_tabs (
                    id TEXT PRIMARY KEY,
                    group_id TEXT,
                    url TEXT NOT NULL,
                    title TEXT NOT NULL DEFAULT '',
                    position INTEGER NOT NULL DEFAULT 0,
                    pinned INTEGER NOT NULL DEFAULT 0,
                    scroll_y REAL NOT NULL DEFAULT 0.0
                );
                "#,
            )
            .map_err(|e| e.to_string())?;
        // Read later + local content index for "find it by what it said"
        self.conn
            .execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS read_later (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    url TEXT NOT NULL UNIQUE,
                    title TEXT NOT NULL DEFAULT '',
                    host TEXT NOT NULL DEFAULT '',
                    excerpt TEXT NOT NULL DEFAULT '',
                    text TEXT NOT NULL DEFAULT '',
                    summary TEXT NOT NULL DEFAULT '',
                    saved_at INTEGER NOT NULL,
                    read INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE IF NOT EXISTS page_text (
                    url TEXT PRIMARY KEY,
                    title TEXT NOT NULL DEFAULT '',
                    text TEXT NOT NULL DEFAULT '',
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_page_text_updated ON page_text(updated_at DESC);
                "#,
            )
            .map_err(|e| e.to_string())?;
        // Full-text index when SQLite has FTS5 (macOS does); plain LIKE search otherwise
        let _ = self.conn.execute_batch(
            "CREATE VIRTUAL TABLE IF NOT EXISTS page_fts USING fts5(url UNINDEXED, title, text, tokenize = 'unicode61 remove_diacritics 2');",
        );
        // Migrate databases created before group colors/icons existed.
        for col in [
            "ALTER TABLE favorites ADD COLUMN folder TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE tab_groups ADD COLUMN color TEXT NOT NULL DEFAULT '#3B82F6'",
            "ALTER TABLE tab_groups ADD COLUMN icon TEXT NOT NULL DEFAULT 'folder'",
            "ALTER TABLE session_tabs ADD COLUMN last_active_at INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE session_tabs ADD COLUMN space_id TEXT NOT NULL DEFAULT 'default'",
            "ALTER TABLE t3_thread_pins ADD COLUMN title TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE t3_thread_pins ADD COLUMN icon TEXT NOT NULL DEFAULT ''",
            "ALTER TABLE t3_thread_pins ADD COLUMN color TEXT NOT NULL DEFAULT ''",
        ] {
            let _ = self.conn.execute(col, []);
        }
        Ok(())
    }

    pub fn trust_t3_origin(&self, raw: &str) -> Result<(), String> {
        let origin = loopback_origin(raw).ok_or("Enter an exact HTTP or HTTPS loopback origin.")?;
        self.conn
            .execute("INSERT OR IGNORE INTO t3_loopback_origins (origin) VALUES (?1)", [&origin])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    pub fn is_trusted_t3_origin(&self, raw: &str) -> Result<bool, String> {
        let Some(origin) = loopback_origin(raw) else {
            return Ok(false);
        };
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM t3_loopback_origins WHERE origin = ?1)",
                [&origin],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    pub fn t3_launcher_origin(&self) -> Result<String, String> {
        let origin: Option<String> = self.conn.query_row(
            "SELECT COALESCE((SELECT origin FROM t3_launcher_preferences WHERE singleton = 1),
                (SELECT origin FROM t3_loopback_origins ORDER BY rowid DESC LIMIT 1))",
            [],
            |row| row.get(0),
        ).map_err(|e| e.to_string())?;
        Ok(origin
            .filter(|origin| origin == crate::t3::HOSTED_ORIGIN || loopback_origin(origin).is_some())
            .unwrap_or_else(|| "http://127.0.0.1:3773".to_owned()))
    }

    pub fn set_t3_launcher_origin(&self, raw: &str) -> Result<(), String> {
        let origin = if raw == crate::t3::HOSTED_ORIGIN || raw == "https://app.t3.codes/" {
            crate::t3::HOSTED_ORIGIN.to_owned()
        } else {
            loopback_origin(raw).ok_or("Enter the T3 server origin, such as http://localhost:3773.")?
        };
        let transaction = self.conn.unchecked_transaction().map_err(|e| e.to_string())?;
        if origin != crate::t3::HOSTED_ORIGIN {
            self.trust_t3_origin(&origin)?;
        }
        transaction.execute(
            "INSERT INTO t3_launcher_preferences (singleton, origin) VALUES (1, ?1)
             ON CONFLICT(singleton) DO UPDATE SET origin = excluded.origin",
            [&origin],
        ).map_err(|e| e.to_string())?;
        transaction.commit().map_err(|e| e.to_string())
    }

    pub fn t3_launcher_store_identifier(&self, origin: &str, candidate: &str) -> Result<String, String> {
        self.conn.execute(
            "INSERT INTO t3_launcher_stores (origin, identifier) VALUES (?1, ?2)
             ON CONFLICT(origin) DO NOTHING",
            params![origin, candidate],
        ).map_err(|e| e.to_string())?;
        self.conn.query_row(
            "SELECT identifier FROM t3_launcher_stores WHERE origin = ?1",
            [origin],
            |row| row.get(0),
        ).map_err(|e| e.to_string())
    }

    pub fn pin_t3_launcher_thread(&self, space: &str, raw: &str, store_id: &str) -> Result<(), String> {
        let selected_origin = self.t3_launcher_origin()?;
        let link = ThreadLink::parse(raw, std::slice::from_ref(&selected_origin))
            .filter(|link| link.url.origin().ascii_serialization() == selected_origin)
            .ok_or("The thread is outside the configured T3 server.")?;
        let transaction = self.conn.unchecked_transaction().map_err(|e| e.to_string())?;
        if selected_origin != crate::t3::HOSTED_ORIGIN {
            self.trust_t3_origin(&selected_origin)?;
        }
        self.pin_t3_thread(space, raw)?;
        // Existing Space pins keep their original WebKit data store. A newly pinned thread
        // can use the already-paired launcher store for its origin and environment.
        transaction.execute(
            "INSERT OR IGNORE INTO t3_web_stores (origin, environment_id, identifier) VALUES (?1, ?2, ?3)",
            params![link.url.origin().ascii_serialization(), link.environment_id, store_id],
        ).map_err(|e| e.to_string())?;
        transaction.commit().map_err(|e| e.to_string())
    }

    pub fn t3_agent_binding(&self, origin: &str, env: &str, thread: &str) -> Option<String> {
        self.conn.query_row(
            "SELECT space_id FROM t3_agent_bindings WHERE origin=?1 AND environment_id=?2 AND thread_id=?3",
            params![origin, env, thread], |row| row.get(0),
        ).ok()
    }

    pub fn bind_t3_agent(&self, origin: &str, env: &str, thread: &str, space: &str) -> Result<(), String> {
        self.conn.execute(
            "INSERT INTO t3_agent_bindings VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(origin, environment_id, thread_id) DO UPDATE SET space_id=excluded.space_id",
            params![origin, env, thread, space],
        ).map(|_| ()).map_err(|error| error.to_string())
    }

    pub fn t3_agent_event(&self, origin: &str, env: &str, thread: &str, event: &str, seen: bool)
        -> Result<(bool, bool), String>
    {
        let args = params![origin, env, thread, event, seen];
        let inserted = self.conn.execute(
            "INSERT OR IGNORE INTO t3_agent_events VALUES (?1, ?2, ?3, ?4, ?5)", args,
        ).map_err(|error| error.to_string())? > 0;
        let seen: bool = self.conn.query_row(
            "SELECT seen FROM t3_agent_events WHERE origin=?1 AND environment_id=?2 AND thread_id=?3 AND event_id=?4",
            params![origin, env, thread, event], |row| row.get(0),
        ).map_err(|error| error.to_string())?;
        Ok((inserted, !seen))
    }

    pub fn read_t3_agent_event(&self, origin: &str, env: &str, thread: &str, event: &str) {
        let _ = self.conn.execute(
            "UPDATE t3_agent_events SET seen=1 WHERE origin=?1 AND environment_id=?2 AND thread_id=?3 AND event_id=?4",
            params![origin, env, thread, event],
        );
    }

    pub fn t3_link(&self, raw: &str) -> Result<ThreadLink, String> {
        let mut stmt = self.conn.prepare("SELECT origin FROM t3_loopback_origins")
            .map_err(|e| e.to_string())?;
        let origins = stmt.query_map([], |row| row.get::<_, String>(0))
            .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
            .map_err(|e| e.to_string())?;
        ThreadLink::parse(raw, &origins).ok_or_else(||
            "Use a canonical T3 thread link or a configured loopback thread URL without credentials, a query, or a fragment.".into()
        )
    }

    pub fn pin_t3_thread(&self, space: &str, raw: &str) -> Result<(), String> {
        let link = self.t3_link(raw)?;
        self.conn.execute(
            "INSERT INTO t3_thread_pins (space_id, environment_id, thread_id, url)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(space_id, environment_id, thread_id) DO UPDATE SET url = excluded.url",
            params![space, link.environment_id, link.thread_id, link.url.as_str()],
        ).map(|_| ()).map_err(|e| e.to_string())
    }

    pub fn t3_pins(&self, space: &str) -> Result<Vec<T3Pin>, String> {
        let mut stmt = self.conn.prepare(
            "SELECT id, environment_id, thread_id, url, title, icon, color FROM t3_thread_pins WHERE space_id = ?1 ORDER BY id"
        ).map_err(|e| e.to_string())?;
        stmt.query_map([space], |row| Ok(T3Pin {
            id: row.get(0)?,
            environment_id: row.get(1)?,
            thread_id: row.get(2)?,
            url: row.get(3)?,
            title: row.get(4)?,
            icon: row.get(5)?,
            color: row.get(6)?,
        })).and_then(|rows| rows.collect()).map_err(|e| e.to_string())
    }

    /// Remembers a readable name for a pinned thread.
    pub fn set_t3_pin_title(&self, space: &str, raw: &str, title: &str) -> Result<(), String> {
        let link = self.t3_link(raw)?;
        let title: String = title.chars().filter(|c| !c.is_control()).take(200).collect();
        self.conn.execute(
            "UPDATE t3_thread_pins SET title = ?1 WHERE space_id = ?2 AND environment_id = ?3 AND thread_id = ?4",
            params![title.trim(), space, link.environment_id, link.thread_id],
        ).map(|_| ()).map_err(|e| e.to_string())
    }

    pub fn set_t3_pin_style(&self, space: &str, id: i64, icon: Option<&str>, color: Option<&str>) -> Result<(), String> {
        if let Some(icon) = icon {
            self.conn.execute("UPDATE t3_thread_pins SET icon = ?1 WHERE space_id = ?2 AND id = ?3", params![icon, space, id]).map_err(|e| e.to_string())?;
        }
        if let Some(color) = color {
            self.conn.execute("UPDATE t3_thread_pins SET color = ?1 WHERE space_id = ?2 AND id = ?3", params![color, space, id]).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn unpin_t3_thread(&self, space: &str, id: i64) -> Result<bool, String> {
        self.conn.execute(
            "DELETE FROM t3_thread_pins WHERE space_id = ?1 AND id = ?2",
            params![space, id],
        ).map(|count| count != 0).map_err(|e| e.to_string())
    }

    pub fn remove_space_t3_pins(&self, space: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM t3_thread_pins WHERE space_id = ?1", [space])
            .map(|_| ()).map_err(|e| e.to_string())
    }

    pub fn t3_store_identifier(&self, link: &ThreadLink, candidate: &str) -> Result<String, String> {
        let origin = link.url.origin().ascii_serialization();
        self.conn.execute(
            "INSERT INTO t3_web_stores (origin, environment_id, identifier) VALUES (?1, ?2, ?3)
             ON CONFLICT(origin, environment_id) DO NOTHING",
            params![origin, link.environment_id, candidate],
        ).map_err(|e| e.to_string())?;
        self.existing_t3_store_identifier(link)?
            .ok_or_else(|| "Could not open the T3 data store.".into())
    }

    pub fn existing_t3_store_identifier(&self, link: &ThreadLink) -> Result<Option<String>, String> {
        self.conn.query_row(
            "SELECT identifier FROM t3_web_stores WHERE origin = ?1 AND environment_id = ?2",
            params![link.url.origin().ascii_serialization(), link.environment_id],
            |row| row.get(0),
        ).optional().map_err(|e| e.to_string())
    }

    pub fn record_visit(&self, url: &str, title: &str) -> Result<(), String> {
        let trimmed = url.trim();
        if trimmed.is_empty() || trimmed.starts_with("about:") || trimmed.starts_with("data:") {
            return Ok(());
        }
        let now = Utc::now().timestamp();
        let display_title = if title.trim().is_empty() {
            trimmed
        } else {
            title.trim()
        };
        self.conn
            .execute(
                r#"
                INSERT INTO history (url, title, visit_count, last_visited_at)
                VALUES (?1, ?2, 1, ?3)
                ON CONFLICT(url) DO UPDATE SET
                    title = CASE WHEN length(excluded.title) > 0 THEN excluded.title ELSE history.title END,
                    visit_count = history.visit_count + 1,
                    last_visited_at = excluded.last_visited_at
                "#,
                params![trimmed, display_title, now],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn search_history(&self, query: &str, limit: usize) -> Result<Vec<HistoryEntry>, String> {
        let limit = limit.clamp(1, 200) as i64;
        let q = query.trim();
        let mut out = Vec::new();
        if q.is_empty() {
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, url, title, visit_count, last_visited_at
                     FROM history
                     ORDER BY last_visited_at DESC
                     LIMIT ?1",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![limit], row_to_history)
                .map_err(|e| e.to_string())?;
            for r in rows {
                out.push(r.map_err(|e| e.to_string())?);
            }
        } else {
            let pattern = format!("%{}%", q);
            let mut stmt = self
                .conn
                .prepare(
                    "SELECT id, url, title, visit_count, last_visited_at
                     FROM history
                     WHERE url LIKE ?1 COLLATE NOCASE OR title LIKE ?1 COLLATE NOCASE
                     ORDER BY visit_count DESC, last_visited_at DESC
                     LIMIT ?2",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![pattern, limit], row_to_history)
                .map_err(|e| e.to_string())?;
            for r in rows {
                out.push(r.map_err(|e| e.to_string())?);
            }
        }
        Ok(out)
    }

    pub fn clear_history(&self) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM history", [])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_history_url(&self, url: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM history WHERE url = ?1", params![url]).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Deletes visits at or after `since` (same unit as `last_visited_at`).
    pub fn delete_history_since(&self, since: i64) -> Result<(), String> {
        self.conn.execute("DELETE FROM history WHERE last_visited_at >= ?1", params![since]).map_err(|e| e.to_string())?;
        Ok(())
    }

    // ---- Favorites ----------------------------------------------------------------------

    pub fn add_favorite(&self, url: &str, title: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO favorites (url, title, created_at) VALUES (?1, ?2, strftime('%s','now'))
                 ON CONFLICT(url) DO UPDATE SET title = excluded.title",
                params![url, title],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn remove_favorite(&self, url: &str) -> Result<(), String> {
        self.conn.execute("DELETE FROM favorites WHERE url = ?1", params![url]).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn is_favorite(&self, url: &str) -> bool {
        self.conn
            .query_row("SELECT 1 FROM favorites WHERE url = ?1", params![url], |_| Ok(()))
            .is_ok()
    }

    /// (url, title), newest first
    pub fn favorite_folders(&self) -> std::collections::BTreeMap<String,String> {
        let Ok(mut stmt) = self.conn.prepare("SELECT url, folder FROM favorites WHERE folder != ''") else { return Default::default() };
        stmt.query_map([], |r|Ok((r.get(0)?,r.get(1)?))).map(|rows|rows.flatten().collect()).unwrap_or_default()
    }

    pub fn move_favorite(&self, url:&str, folder:&str) -> Result<(),String> {
        let name:String=folder.trim().chars().filter(|c|!c.is_control()).take(64).collect();
        self.conn.execute("UPDATE favorites SET folder=?1 WHERE url=?2",params![name,url]).map_err(|e|e.to_string())?;
        Ok(())
    }

    pub fn list_favorites(&self) -> Vec<(String, String)> {
        let Ok(mut stmt) = self.conn.prepare("SELECT url, title FROM favorites ORDER BY created_at DESC") else {
            return Vec::new();
        };
        stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map(|rows| rows.filter_map(Result::ok).collect())
            .unwrap_or_default()
    }

    // ---- Content index -----------------------------------------------------------------

    fn has_fts(&self) -> bool {
        self.conn.query_row("SELECT 1 FROM sqlite_master WHERE name = 'page_fts'", [], |_| Ok(())).is_ok()
    }

    /// Stores a page's readable text (latest visit wins). Keeps the 4,000 most recent pages.
    pub fn index_page(&self, url: &str, title: &str, text: &str) -> Result<(), String> {
        let url = url.trim();
        if url.is_empty() || !(url.starts_with("http://") || url.starts_with("https://")) {
            return Ok(());
        }
        let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(20_000).collect();
        let now = Utc::now().timestamp();
        self.conn
            .execute(
                "INSERT INTO page_text (url, title, text, updated_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(url) DO UPDATE SET title = excluded.title, text = excluded.text, updated_at = excluded.updated_at",
                params![url, title, text, now],
            )
            .map_err(|e| e.to_string())?;
        if self.has_fts() {
            let _ = self.conn.execute("DELETE FROM page_fts WHERE url = ?1", params![url]);
            let _ = self.conn.execute("INSERT INTO page_fts (url, title, text) VALUES (?1, ?2, ?3)", params![url, title, text]);
        }
        let _ = self.conn.execute(
            "DELETE FROM page_text WHERE url IN (SELECT url FROM page_text ORDER BY updated_at DESC LIMIT -1 OFFSET 4000)",
            [],
        );
        Ok(())
    }

    /// Finds pages whose title or text match all words of `query`, newest first.
    /// `since` limits to pages seen at or after that unix time.
    pub fn search_pages(&self, query: &str, limit: usize, since: Option<i64>) -> Vec<PageHit> {
        let words: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() >= 2)
            .map(|w| w.to_lowercase())
            .collect();
        let limit = limit.clamp(1, 100) as i64;
        let since = since.unwrap_or(0);
        if words.is_empty() {
            return self.recent_pages(limit as usize, since);
        }
        let mut out = Vec::new();
        if self.has_fts() {
            let terms: Vec<String> = words.iter().map(|w| format!("\"{}\"*", w.replace('"', ""))).collect();
            // Every word first; if that finds nothing, any word (best matches first)
            for fts_q in [terms.join(" "), terms.join(" OR ")] {
            if let Ok(mut stmt) = self.conn.prepare(
                "SELECT p.url, p.title, snippet(page_fts, 2, '', '', '…', 14), p.updated_at
                 FROM page_fts JOIN page_text p ON p.url = page_fts.url
                 WHERE page_fts MATCH ?1 AND p.updated_at >= ?2
                 ORDER BY bm25(page_fts, 0.0, 4.0, 1.0) LIMIT ?3",
            ) {
                if let Ok(rows) = stmt.query_map(params![fts_q, since, limit], |r| {
                    Ok(PageHit { url: r.get(0)?, title: r.get(1)?, snippet: r.get(2)?, updated_at: r.get(3)? })
                }) {
                    out.extend(rows.filter_map(Result::ok));
                }
            }
            if !out.is_empty() {
                return out;
            }
            if terms.len() < 2 {
                break;
            }
            }
        }
        // Fallback: every word somewhere in title or text
        let mut sql = String::from("SELECT url, title, substr(text, 1, 160), updated_at FROM page_text WHERE updated_at >= ?1");
        for i in 0..words.len() {
            sql.push_str(&format!(" AND (title LIKE ?{n} COLLATE NOCASE OR text LIKE ?{n} COLLATE NOCASE)", n = i + 2));
        }
        sql.push_str(&format!(" ORDER BY updated_at DESC LIMIT {limit}"));
        let Ok(mut stmt) = self.conn.prepare(&sql) else { return out };
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(since)];
        for w in &words {
            args.push(Box::new(format!("%{w}%")));
        }
        let refs: Vec<&dyn rusqlite::ToSql> = args.iter().map(|b| b.as_ref()).collect();
        if let Ok(rows) = stmt.query_map(refs.as_slice(), |r| {
            Ok(PageHit { url: r.get(0)?, title: r.get(1)?, snippet: r.get(2)?, updated_at: r.get(3)? })
        }) {
            out.extend(rows.filter_map(Result::ok));
        }
        out
    }

    /// The stored readable text of a page, if indexed.
    pub fn page_text_for(&self, url: &str) -> Option<String> {
        self.conn.query_row("SELECT text FROM page_text WHERE url = ?1", params![url], |r| r.get(0)).ok()
    }

    /// Most recently indexed pages (for AI-assisted finding).
    pub fn recent_pages(&self, limit: usize, since: i64) -> Vec<PageHit> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT url, title, substr(text, 1, 240), updated_at FROM page_text WHERE updated_at >= ?1 ORDER BY updated_at DESC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        stmt.query_map(params![since, limit as i64], |r| {
            Ok(PageHit { url: r.get(0)?, title: r.get(1)?, snippet: r.get(2)?, updated_at: r.get(3)? })
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    // ---- Read later ---------------------------------------------------------------------

    pub fn later_add(&self, url: &str, title: &str, host: &str, text: &str) -> Result<i64, String> {
        let clean: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let excerpt: String = clean.chars().take(280).collect();
        let body: String = clean.chars().take(60_000).collect();
        self.conn
            .execute(
                "INSERT INTO read_later (url, title, host, excerpt, text, saved_at, read) VALUES (?1, ?2, ?3, ?4, ?5, strftime('%s','now'), 0)
                 ON CONFLICT(url) DO UPDATE SET title = excluded.title, excerpt = excluded.excerpt, text = excluded.text, saved_at = excluded.saved_at, read = 0",
                params![url, title, host, excerpt, body],
            )
            .map_err(|e| e.to_string())?;
        self.conn
            .query_row("SELECT id FROM read_later WHERE url = ?1", params![url], |r| r.get(0))
            .map_err(|e| e.to_string())
    }

    pub fn later_set_summary(&self, id: i64, summary: &str) {
        let _ = self.conn.execute("UPDATE read_later SET summary = ?2 WHERE id = ?1", params![id, summary]);
    }

    pub fn later_set_read(&self, id: i64, read: bool) {
        let _ = self.conn.execute("UPDATE read_later SET read = ?2 WHERE id = ?1", params![id, read as i64]);
    }

    pub fn later_remove(&self, id: i64) {
        let _ = self.conn.execute("DELETE FROM read_later WHERE id = ?1", params![id]);
    }

    pub fn later_text(&self, id: i64) -> Option<(String, String)> {
        self.conn
            .query_row("SELECT title, text FROM read_later WHERE id = ?1", params![id], |r| Ok((r.get(0)?, r.get(1)?)))
            .ok()
    }

    /// Unread first, newest first.
    pub fn later_list(&self) -> Vec<LaterItem> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, url, title, host, excerpt, summary, saved_at, read FROM read_later ORDER BY read ASC, saved_at DESC LIMIT 300",
        ) else {
            return Vec::new();
        };
        stmt.query_map([], |r| {
            Ok(LaterItem {
                id: r.get(0)?,
                url: r.get(1)?,
                title: r.get(2)?,
                host: r.get(3)?,
                excerpt: r.get(4)?,
                summary: r.get(5)?,
                saved_at: r.get(6)?,
                read: r.get::<_, i64>(7)? != 0,
            })
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }

    pub fn later_unread_count(&self) -> usize {
        self.conn.query_row("SELECT COUNT(*) FROM read_later WHERE read = 0", [], |r| r.get::<_, i64>(0)).unwrap_or(0) as usize
    }

    pub fn history_count(&self) -> usize {
        self.conn
            .query_row("SELECT COUNT(*) FROM history", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0) as usize
    }

    pub fn save_tab_groups(&self, groups: &[TabGroupRecord]) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM tab_groups", [])
            .map_err(|e| e.to_string())?;
        for (idx, g) in groups.iter().enumerate() {
            tx.execute(
                "INSERT INTO tab_groups (id, name, collapsed, position, color, icon) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![g.id, g.name, if g.collapsed { 1i64 } else { 0i64 }, idx as i64, g.color, g.icon],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn load_tab_groups(&self) -> Result<Vec<TabGroupRecord>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, collapsed, position, color, icon FROM tab_groups ORDER BY position ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(TabGroupRecord {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    collapsed: r.get::<_, i64>(2)? != 0,
                    position: r.get(3)?,
                    color: r.get(4)?,
                    icon: r.get(5)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn update_scroll(&self, id: &str, url: &str, y: f64) {
        let _ = self.conn.execute("UPDATE session_tabs SET scroll_y=?1 WHERE id=?2 AND url=?3 AND space_id!='private'", rusqlite::params![y,id,url]);
    }

    pub fn save_session_tabs(&self, tabs: &[PersistedTab]) -> Result<(), String> {
        let tx = self.conn.unchecked_transaction().map_err(|e| e.to_string())?;
        tx.execute("DELETE FROM session_tabs", [])
            .map_err(|e| e.to_string())?;
        for (idx, t) in tabs.iter().enumerate() {
            tx.execute(
                "INSERT INTO session_tabs (id, group_id, url, title, position, pinned, scroll_y, last_active_at, space_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    t.id,
                    t.group_id,
                    t.url,
                    t.title,
                    idx as i64,
                    if t.pinned { 1i64 } else { 0i64 },
                    t.scroll_y,
                    t.last_active_at,
                    t.space_id
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn load_session_tabs(&self) -> Result<Vec<PersistedTab>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, group_id, url, title, position, pinned, scroll_y, last_active_at, space_id
                 FROM session_tabs ORDER BY position ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| {
                Ok(PersistedTab {
                    id: r.get(0)?,
                    group_id: r.get(1)?,
                    url: r.get(2)?,
                    title: r.get(3)?,
                    position: r.get(4)?,
                    pinned: r.get::<_, i64>(5)? != 0,
                    scroll_y: r.get(6)?,
                    last_active_at: r.get(7)?,
                    space_id: r.get(8)?,
                })
            })
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }
}

fn row_to_history(r: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
    Ok(HistoryEntry {
        id: r.get(0)?,
        url: r.get(1)?,
        title: r.get(2)?,
        visit_count: r.get(3)?,
        last_visited_at: r.get(4)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_events_and_bindings_are_scoped_to_the_paired_environment() {
        let store = BrowserStorage::open_in_memory().unwrap();
        let a = "http://127.0.0.1:3773";
        let b = "http://127.0.0.1:3774";
        store.bind_t3_agent(a, "env", "thread", "work").unwrap();
        assert_eq!(store.t3_agent_binding(a, "env", "thread").as_deref(), Some("work"));
        assert_eq!(store.t3_agent_binding(b, "env", "thread"), None);
        assert_eq!(store.t3_agent_binding(a, "new-env", "thread"), None);

        let observe = |origin, event| store.t3_agent_event(origin, "env", "thread", event, false).unwrap();
        assert_eq!(observe(a, "request:1"), (true, true));
        assert_eq!(observe(a, "request:1"), (false, true));
        store.read_t3_agent_event(a, "env", "thread", "request:1");
        assert_eq!(observe(a, "request:1"), (false, false));
        assert_eq!(observe(b, "request:1"), (true, true));
        assert_eq!(observe(a, "run:2"), (true, true));
        assert_eq!(observe(a, "request:1"), (false, false));
    }

    #[test]
    fn t3_launcher_prefers_saved_origin_then_trusted_origin_then_local_default() {
        let store = BrowserStorage::open_in_memory().unwrap();
        assert_eq!(store.t3_launcher_origin().unwrap(), "http://127.0.0.1:3773");

        let previous = "http://127.0.0.1:9292";
        store.trust_t3_origin(previous).unwrap();
        assert_eq!(store.t3_launcher_origin().unwrap(), previous);

        let hosted = crate::t3::HOSTED_ORIGIN;
        store.set_t3_launcher_origin(hosted).unwrap();
        assert_eq!(store.t3_launcher_origin().unwrap(), hosted);

        let custom = "http://localhost:9393";
        store.set_t3_launcher_origin(custom).unwrap();
        store.trust_t3_origin("http://127.0.0.1:9494").unwrap();
        assert_eq!(store.t3_launcher_origin().unwrap(), custom);
    }

    #[test]
    fn t3_origin_lookup_keeps_legacy_trust_separate_from_launcher_preference() {
        let store = BrowserStorage::open_in_memory().unwrap();
        let legacy = "http://127.0.0.1:9292";
        let current = "http://127.0.0.1:9393";
        store.trust_t3_origin(legacy).unwrap();
        store.set_t3_launcher_origin(current).unwrap();

        assert_eq!(store.t3_launcher_origin().unwrap(), current);
        assert!(store.t3_link(&format!("{legacy}/settings/general")).is_err());
        assert!(store.is_trusted_t3_origin(legacy).unwrap());
        assert!(store.is_trusted_t3_origin(current).unwrap());
        assert!(!store.is_trusted_t3_origin("http://127.0.0.1:9494").unwrap());

        store.conn.execute("DROP TABLE t3_loopback_origins", []).unwrap();
        assert!(store.is_trusted_t3_origin(legacy).is_err());
    }

    #[test]
    fn t3_pins_and_data_store_identity_survive_reopening_the_database() {
        let directory = std::env::temp_dir().join(format!(
            "velox-t3-test-{}-{}",
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap()
        ));
        let path = directory.join("test.sqlite");
        let hosted = "https://app.t3.codes/threads/hosted/Thread%2E1";
        let local = "http://127.0.0.1:9292/local/Thread.1";
        let store = BrowserStorage::open(&path).unwrap();
        assert!(store.pin_t3_thread("work", local).is_err());
        store.trust_t3_origin("http://127.0.0.1:9292").unwrap();
        store.pin_t3_thread("work", hosted).unwrap();
        store.pin_t3_thread("work", local).unwrap();
        store.pin_t3_thread("personal", hosted).unwrap();
        let first = store.t3_pins("work").unwrap()[0].id;
        store.pin_t3_thread("work", "https://app.t3.codes/threads/hosted/Thread.1").unwrap();
        assert_eq!(store.t3_pins("work").unwrap()[0].id, first);
        store.pin_t3_thread("work", hosted).unwrap();
        let link = store.t3_link(hosted).unwrap();
        let local_link = store.t3_link(local).unwrap();
        assert_eq!(store.t3_store_identifier(&link, "store-a").unwrap(), "store-a");
        assert_eq!(store.t3_store_identifier(&local_link, "store-b").unwrap(), "store-b");
        let same_host = store.t3_link("https://app.t3.codes/threads/other/Thread.1").unwrap();
        assert_eq!(store.t3_store_identifier(&same_host, "store-c").unwrap(), "store-c");
        assert!(store.pin_t3_thread("work", &format!("{hosted}?token=synthetic")).is_err());
        drop(store);

        let store = BrowserStorage::open(&path).unwrap();
        let pins = store.t3_pins("work").unwrap();
        assert_eq!(pins.len(), 2);
        assert_eq!(pins[0].id, first);
        assert_eq!(pins[0].url, hosted);
        assert_eq!(pins[1].url, local);
        assert_eq!(store.t3_store_identifier(&link, "different").unwrap(), "store-a");
        assert!(store.t3_link(local).is_ok());
        assert!(!store.unpin_t3_thread("personal", first).unwrap());
        assert!(store.unpin_t3_thread("work", first).unwrap());
        assert_eq!(store.t3_pins("work").unwrap().len(), 1);
        assert_eq!(store.t3_pins("personal").unwrap().len(), 1);
        store.remove_space_t3_pins("work").unwrap();
        assert!(store.t3_pins("work").unwrap().is_empty());
        drop(store);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn content_index_and_read_later() {
        let s = BrowserStorage::open_in_memory().unwrap();
        s.index_page("https://github.com/acme/app/pull/42", "Fix auth refresh · PR #42", "This pull request fixes the OAuth token refresh in the login flow").unwrap();
        s.index_page("https://example.com/recipes", "Pasta", "Boil water and add salt").unwrap();
        let hits = s.search_pages("oauth refresh", 10, None);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].url.contains("pull/42"));
        assert!(s.search_pages("pasta", 10, None)[0].url.contains("recipes"));
        assert!(s.search_pages("token", 10, Some(i64::MAX)).is_empty());
        // Not every word matches → fall back to the best partial match
        assert!(s.search_pages("oauth video tutorial", 10, None)[0].url.contains("pull/42"));
        // Re-indexing replaces, not duplicates
        s.index_page("https://example.com/recipes", "Pasta", "Boil water").unwrap();
        assert_eq!(s.search_pages("water", 10, None).len(), 1);

        let id = s.later_add("https://blog.example.com/post", "A long read", "blog.example.com", "Lots of words here").unwrap();
        assert_eq!(s.later_unread_count(), 1);
        s.later_set_summary(id, "It is about words.");
        let l = s.later_list();
        assert_eq!(l[0].summary, "It is about words.");
        s.later_set_read(id, true);
        assert_eq!(s.later_unread_count(), 0);
        s.later_remove(id);
        assert!(s.later_list().is_empty());
    }

    #[test]
    fn favorites_keep_folders_on_title_updates_and_remove_them_on_delete() {
        let s=BrowserStorage::open_in_memory().unwrap();
        let url="https://example.test";
        s.add_favorite(url,"First").unwrap();
        s.move_favorite(url," Work ").unwrap();
        s.add_favorite(url,"Updated").unwrap();
        assert_eq!(s.favorite_folders()[url],"Work");
        s.remove_favorite(url).unwrap();
        assert!(s.favorite_folders().is_empty());
    }

    #[test]
    fn history_and_tab_groups_roundtrip() {
        let store = BrowserStorage::open_in_memory().unwrap();
        store
            .record_visit("https://duckduckgo.com/?q=rust", "Rust at DuckDuckGo")
            .unwrap();
        store
            .record_visit("https://duckduckgo.com/?q=rust", "Rust at DuckDuckGo")
            .unwrap();
        store
            .record_visit("https://www.youtube.com/watch?v=abc", "Rust Concurrency")
            .unwrap();

        let hits = store.search_history("rust", 10).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].visit_count, 2);

        store
            .save_tab_groups(&[TabGroupRecord {
                id: "g1".into(),
                name: "Research".into(),
                collapsed: false,
                position: 0,
                color: "#22C55E".into(),
                icon: "flask-conical".into(),
            }])
            .unwrap();
        let groups = store.load_tab_groups().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Research");
        assert_eq!(groups[0].color, "#22C55E");
        assert_eq!(groups[0].icon, "flask-conical");
        store.add_favorite("https://a.dev/", "A").unwrap();
        assert!(store.is_favorite("https://a.dev/"));
        assert_eq!(store.list_favorites().len(), 1);
        store.remove_favorite("https://a.dev/").unwrap();
        assert!(!store.is_favorite("https://a.dev/"));
    }
}
